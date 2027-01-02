use std::ffi::OsStr;
use std::marker::PhantomData;
use std::mem;
use std::sync::Arc;

use nucleo::Nucleo;
use nucleo::pattern::{CaseMatching, Normalization};
use zi_text::TextMut;

use super::*;
use crate::editor::Action;
use crate::lstypes::TextExt;
use crate::syntax::HighlightName;
use crate::{
    Active, Direction, Mode, OpenFlags, VerticalAlignment, ViewId, filetype, hashmap, lstypes, trie,
};

pub struct PickerBuffer<P: Picker> {
    id: BufferId,
    /// The view that displays the results
    display_view: ViewId,
    text: String,
    nucleo: Nucleo<P::Entry>,
    /// Finds which characters of the shown entries matched.
    matcher: nucleo::Matcher,
    cancel: Cancel,
    keymap: Keymap,
    picker: P,
    url: Url,
    dynamic_handler: Option<DynamicHandler<P::Entry>>,
    settings: Settings,
}

pub type DynamicHandler<T> = Arc<dyn Fn(Injector<T>, &str) + Send + Sync>;

pub trait Picker: Send + Sync + Copy + 'static {
    type Entry: Entry;

    fn new(preview: ViewId) -> Self;

    fn select(self, editor: &mut Editor, entry: Self::Entry);

    fn confirm(self, editor: &mut Editor, entry: Self::Entry);

    /// The path that the entry is displayed as, or that its text starts with.
    fn path(self, entry: &Self::Entry) -> Option<&Path>;

    fn config(self) -> nucleo::Config {
        nucleo::Config::DEFAULT
    }
}

pub trait BufferPickerEntry: Entry {
    /// Return an open buffer id or a path to open
    fn buffer_or_path(&self) -> Result<BufferId, &Path>;

    fn point(&self) -> Option<lstypes::EncodedPoint>;
}

impl<P> BufferPickerEntry for P
where
    P: AsRef<Path> + Entry,
{
    #[inline]
    fn buffer_or_path(&self) -> Result<BufferId, &Path> {
        Err(self.as_ref())
    }

    #[inline]
    fn point(&self) -> Option<lstypes::EncodedPoint> {
        None
    }
}

pub struct BufferPicker<P> {
    preview: ViewId,
    marker: PhantomData<P>,
}

impl<P> Clone for BufferPicker<P> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<P> Copy for BufferPicker<P> {}

impl<P> Picker for BufferPicker<P>
where
    P: BufferPickerEntry,
{
    type Entry = P;

    fn new(preview: ViewId) -> Self {
        Self { preview, marker: PhantomData }
    }

    fn path(self, entry: &Self::Entry) -> Option<&Path> {
        entry.buffer_or_path().err()
    }

    fn config(self) -> nucleo::Config {
        nucleo::Config::DEFAULT.match_paths()
    }

    fn select(self, editor: &mut Editor, entry: Self::Entry) {
        let point = entry.point();

        let preview = move |editor: &mut Editor, buf: BufferId| {
            if !editor.has_view(self.preview) || !editor.has_buffer(buf) {
                return;
            }

            editor.set_buffer(self.preview, buf);
            if let Some(point) = point.and_then(|p| editor.text(buf).decode_point(p)) {
                editor.reveal(self.preview, point, VerticalAlignment::Center);
            }
        };

        let path = match entry.buffer_or_path() {
            Ok(buffer) => return preview(editor, buffer),
            Err(path) => path,
        };

        let fut = match editor.open(path, OpenFlags::READONLY | OpenFlags::BACKGROUND) {
            Ok(fut) => fut,
            Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
                // Probably due to non-utf8 data, show an empty buffer
                editor.set_buffer(self.preview, editor.empty_buffer());
                return;
            }
            Err(err) => {
                editor.set_error(err);
                return;
            }
        };

        editor.callback("open preview", fut, move |editor, buf| {
            preview(editor, buf);
            Ok(())
        });
    }

    fn confirm(self, editor: &mut Editor, entry: Self::Entry) {
        let point = entry.point();

        let path = match entry.buffer_or_path() {
            Ok(buf) => {
                editor.close_view(self.preview);
                editor.set_buffer(Active, buf);
                if let Some(point) = point.and_then(|p| editor.text(buf).decode_point(p)) {
                    editor.reveal(Active, point, VerticalAlignment::Center);
                }
                return;
            }
            Err(path) => path,
        };

        assert!(path.is_file(), "directories should not be in the selection");

        // We can close any of the views, they are all in the same group
        editor.close_view(self.preview);

        let fut = editor.open(path, OpenFlags::LANGUAGE_SERVICES);
        editor.callback("confirm selection", async move { fut?.await }, move |editor, buf| {
            if !editor.has_buffer(buf) {
                return Ok(());
            }

            if let Some(point) = entry.point().and_then(|p| editor.text(buf).decode_point(p)) {
                editor.reveal(Active, point, VerticalAlignment::Center);
            }
            Ok(())
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryHighlight {
    Icon,
    Directory,
    Match,
}

/// Shown before entries with a path. Needs a Nerd Font.
const FILE_ICON: &str = "\u{f0f6}";

/// The length of the directories, with the last separator, in an entry's `text`.
fn directory_len(text: &str, path: &Path) -> usize {
    let name = path.file_name().and_then(OsStr::to_str);
    let (Some(path), Some(name)) = (path.to_str(), name) else { return 0 };
    if text.starts_with(path) { path.len() - name.len() } else { 0 }
}

/// Disjoint ranges of an entry's `text` to highlight, in order.
/// `matches` are the sorted indices of the graphemes that matched the search.
fn entry_highlights(
    text: &str,
    directory_len: usize,
    matches: &[u32],
) -> Vec<(ops::Range<usize>, EntryHighlight)> {
    let mut highlights = Vec::<(ops::Range<usize>, EntryHighlight)>::new();
    for (i, (start, grapheme)) in text.grapheme_indices(true).enumerate() {
        let highlight = if matches.binary_search(&(i as u32)).is_ok() {
            EntryHighlight::Match
        } else if start < directory_len {
            EntryHighlight::Directory
        } else {
            continue;
        };

        let end = start + grapheme.len();
        match highlights.last_mut() {
            Some((range, last)) if range.end == start && *last == highlight => range.end = end,
            Some(_) | None => highlights.push((start..end, highlight)),
        }
    }
    highlights
}

impl<P> PickerBuffer<P>
where
    P: Picker,
{
    pub fn new(
        id: BufferId,
        display_view: ViewId,
        notify: impl Fn() + Send + Sync + 'static,
        picker: P,
    ) -> Self {
        let nucleo = Nucleo::new(picker.config(), Arc::new(notify), None, 1);
        let cancel = Cancel::new();
        Self {
            id,
            display_view,
            cancel,
            nucleo,
            matcher: nucleo::Matcher::new(picker.config()),
            picker,
            dynamic_handler: None,
            url: Url::parse("buffer://picker").unwrap(),
            settings: Settings {
                fix_eol: Setting::new(false),
                buf_hidden: Setting::new(BufHidden::Wipe),
                ..Default::default()
            },
            text: Default::default(),
            keymap: {
                let next: Action = |editor| Self::select(editor, Direction::Down);
                let prev: Action = |editor| Self::select(editor, Direction::Up);
                let confirm: Action = |editor| Self::confirm(editor);
                let close: Action = |editor| editor.close_view(Active);

                Keymap::from(hashmap! {
                    Mode::Insert => trie! ({
                        "<Esc>" | "<C-c>" => close,
                        "<Tab>" | "<C-j>" => next,
                        "<S-Tab>" | "<C-k>" => prev,
                        "<CR>" => confirm,
                    }),
                    Mode::Normal => trie!({
                        "<Esc>" | "<C-c>" | "q" => close,
                        "<Tab>" | "<C-j>" | "j" => next,
                        "<S-Tab>" | "<C-k>" | "k" => prev,
                        "<CR>" => confirm,
                    }),
                })
            },
        }
    }

    pub fn new_with_items(
        id: BufferId,
        display_view: ViewId,
        items: impl IntoIterator<Item = P::Entry>,
        notify: impl Fn() + Send + Sync + 'static,
        picker: P,
    ) -> Self {
        let this = Self::new(id, display_view, notify, picker);
        let inj = this.injector();
        for item in items {
            if inj.push(item).is_err() {
                break;
            }
        }
        this
    }

    pub fn injector(&self) -> Injector<P::Entry> {
        Injector::new(self.nucleo.injector(), self.cancel.clone())
    }

    #[must_use]
    pub fn with_dynamic_handler(mut self, handler: DynamicHandler<P::Entry>) -> Self {
        self.dynamic_handler = Some(handler);
        self
    }
}

impl<P: Picker> PickerBuffer<P> {
    fn item(&self, line: u32) -> Option<P::Entry> {
        self.nucleo.snapshot().get_matched_item(line).map(|item| item.data.clone())
    }

    fn confirm(editor: &mut Editor) {
        let (_, picker_buf) = editor.db.view_and_buffer_as::<Self>(editor.tree().active());
        let display_view = picker_buf.display_view;
        let cursor = editor.view(display_view).cursor();

        let (_, picker_buf) = editor.db.view_and_buffer_as::<Self>(editor.tree().active());
        let picker = picker_buf.picker;
        if let Some(item) = picker_buf.item(cursor.line() as u32) {
            picker.confirm(editor, item);
        }
    }

    fn select_current(buf_id: BufferId, editor: &mut Editor) {
        let Some(picker_buf) = editor.db.buffers.get(buf_id) else { return };
        let picker_buf = picker_buf.as_any().downcast_ref::<Self>().unwrap();
        let display_view = picker_buf.display_view;
        let cursor = editor.cursor(display_view);

        let picker = picker_buf.picker;
        if let Some(item) = picker_buf.item(cursor.line() as u32) {
            picker.select(editor, item);
        }
    }

    fn select(editor: &mut Editor, direction: Direction) {
        assert!(direction.is_vertical());

        let (_, picker_buf) = editor.db.view_and_buffer_as::<Self>(editor.tree().active());
        let display_view = picker_buf.display_view;
        let buf_id = picker_buf.id;
        editor.move_cursor(display_view, direction, 1);

        Self::select_current(buf_id, editor);
    }
}

impl<P: Picker + Send + Sync> BufferInternal for PickerBuffer<P> {
    fn id(&self) -> BufferId {
        self.id
    }

    fn flushed(&mut self, _: Internal) {
        panic!("picker buffer has no backing file")
    }

    fn url(&self) -> &Url {
        &self.url
    }

    fn file_url(&self) -> Option<&Url> {
        None
    }

    fn file_type(&self) -> FileType {
        filetype!(picker)
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn supports_edits(&self) -> bool {
        true
    }

    fn text(&self) -> &(dyn AnyText + 'static) {
        &self.text
    }

    fn version(&self) -> u32 {
        0
    }

    fn edit_flags(&mut self, _: Internal, deltas: &Deltas<'_>, _flags: EditFlags) {
        self.text.edit(deltas);

        tracing::debug!(%self.text, "update picker search pattern");

        if let Some(handler) = &self.dynamic_handler {
            // swap the cancel token with a fresh one and cancel the previous one
            let cancel = mem::take(&mut self.cancel);
            cancel.cancel();
            self.nucleo.restart(false);
            // if there is a dynamic handler, delegate the updated prompt to it
            handler(self.injector(), &self.text);
        } else {
            self.nucleo.pattern.reparse(
                0,
                &self.text,
                CaseMatching::Smart,
                Normalization::Smart,
                false,
            );
        }
    }

    fn pre_render(
        &mut self,
        _: Internal,
        client: &Client,
        _view: &crate::db::View,
        _area: tui::Rect,
    ) {
        if !self.nucleo.tick(10).changed {
            return;
        }

        let snapshot = self.nucleo.snapshot();
        let pattern = snapshot.pattern().column_pattern(0);
        let mut indices = Vec::new();
        let mut text = String::new();
        let mut highlights = Vec::new();
        for item in snapshot.matched_items(..snapshot.matched_item_count().min(100)) {
            let entry = item.data.to_string();
            indices.clear();
            pattern.indices(item.matcher_columns[0].slice(..), &mut self.matcher, &mut indices);
            indices.sort_unstable();

            let path = self.picker.path(item.data);
            if path.is_some() {
                highlights.push((text.len()..text.len() + FILE_ICON.len(), EntryHighlight::Icon));
                text.push_str(FILE_ICON);
                text.push(' ');
            }

            let directory_len = path.map_or(0, |path| directory_len(&entry, path));
            let offset = text.len();
            highlights.extend(
                entry_highlights(&entry, directory_len, &indices)
                    .into_iter()
                    .map(|(range, hl)| (offset + range.start..offset + range.end, hl)),
            );
            text.push_str(&entry);
            text.push('\n');
        }

        let display_view = self.display_view;
        let buf_id = self.id;
        client.send(move |editor| {
            if !editor.has_buffer(buf_id) || !editor.has_view(display_view) {
                return Ok(());
            }

            // call `select` on the current line as the set of items may have changed.
            Self::select_current(buf_id, editor);

            // update the display view with the new items
            let buf = editor.view(display_view).buffer();
            let old_len = editor[buf].text().len_bytes();
            editor.edit(display_view, &Deltas::new([Delta::new(0..old_len, text)]))?;

            let icon = editor.highlight_id_by_name(HighlightName::PICKER_ICON);
            let directory = editor.highlight_id_by_name(HighlightName::PICKER_DIRECTORY);
            let matched = editor.highlight_id_by_name(HighlightName::PICKER_MATCH);
            let marks = highlights.into_iter().map(|(range, highlight)| {
                let hl = match highlight {
                    EntryHighlight::Icon => icon,
                    EntryHighlight::Directory => directory,
                    EntryHighlight::Match => matched,
                };
                Mark::builder(range.start).width(range.len()).hl(hl)
            });
            let ns = editor.create_namespace("picker");
            editor[buf].replace_marks(ns, marks)?;
            Ok(())
        });
    }

    fn keymap(&mut self, _: Internal) -> Option<&mut Keymap> {
        Some(&mut self.keymap)
    }

    fn on_wipe(&mut self, _: Internal) {
        self.cancel.cancel();
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self, _: Internal) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_directories_and_matches() {
        use EntryHighlight::{Directory, Match};

        #[track_caller]
        fn check(text: &str, path: &str, matches: &[u32], expected: &[(&str, EntryHighlight)]) {
            let highlights = entry_highlights(text, directory_len(text, Path::new(path)), matches);
            let actual =
                highlights.into_iter().map(|(range, hl)| (&text[range], hl)).collect::<Vec<_>>();
            assert_eq!(actual, expected);
        }

        check("a.rs", "a.rs", &[], &[]);
        check("src/a.rs", "src/a.rs", &[], &[("src/", Directory)]);
        check(
            "src/a.rs",
            "src/a.rs",
            &[1, 4, 5],
            &[("s", Directory), ("r", Match), ("c/", Directory), ("a.", Match)],
        );
        // A search result has more after its path.
        check("src/a.rs:3 x/y", "src/a.rs", &[], &[("src/", Directory)]);
        check("lsp:1:2", "src/a.rs", &[], &[]);
        // Matches count graphemes.
        check(
            "e\u{301}/b",
            "e\u{301}/b",
            &[0, 2],
            &[("e\u{301}", Match), ("/", Directory), ("b", Match)],
        );
    }
}
