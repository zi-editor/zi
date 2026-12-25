use std::cmp;
use std::fmt::Write as _;
use std::path::MAIN_SEPARATOR;

use stdx::path::PathExt;

use super::*;
use crate::editor::Action;
use crate::syntax::HighlightName;
use crate::{Mode, filetype, hashmap, trie};

pub struct ExplorerBuffer {
    id: BufferId,
    path: PathBuf,
    url: Url,
    listing: Listing,
    keymap: Keymap,
    settings: Settings,
}

/// The entries of a directory, one to a line of `text`.
#[derive(Default)]
pub(crate) struct Listing {
    entries: Box<[PathBuf]>,
    text: String,
}

impl Listing {
    pub(crate) fn read(dir: &Path) -> Self {
        // Cannot use parallel iterator as it doesn't sort.
        let walk = ignore::WalkBuilder::new(dir)
            .max_depth(Some(1))
            .hidden(false)
            .ignore(false)
            .sort_by_file_path(|a, b| {
                if a.is_dir() && !b.is_dir() {
                    cmp::Ordering::Less
                } else if !a.is_dir() && b.is_dir() {
                    cmp::Ordering::Greater
                } else {
                    a.cmp(b)
                }
            })
            .build();

        let entries = std::iter::once(dir.join(".."))
            .chain(walk.filter_map(Result::ok).map(ignore::DirEntry::into_path))
            .collect::<Box<[_]>>();

        let mut text = String::new();
        for entry in &entries {
            writeln!(text, "{}", entry.clone().display_relative_to(dir))
                .expect("writing to a String can't fail");
        }

        Self { entries, text }
    }
}

impl ExplorerBuffer {
    pub(crate) fn new(id: BufferId, path: PathBuf) -> Self {
        let noop: Action = |_| {};
        let confirm: Action = |editor| {
            let (view, buf) = editor.db.view_and_buffer_as::<Self>(editor.tree().active());
            if let Some(entry) = buf.entry(view.cursor().line()).map(Path::to_path_buf) {
                editor.open_explorer_entry(entry);
            }
        };

        Self {
            id,
            path,
            listing: Listing::default(),
            keymap: Keymap::from(hashmap! {
                Mode::Normal => trie! ({
                    // Prevent the user from using insert mode in this buffer
                    "i" => noop,
                    "<CR>" => confirm,
                }),
            }),
            url: Url::parse("buffer://explorer").unwrap(),
            settings: Settings {
                readonly: Setting::new(true),
                fix_eol: Setting::new(false),
                ..Default::default()
            },
        }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.path
    }

    pub(crate) fn set_listing(&mut self, listing: Listing) {
        self.listing = listing;
    }

    pub(crate) fn entry(&self, line: Line) -> Option<&Path> {
        self.listing.entries.get(line).map(PathBuf::as_path)
    }

    pub(crate) fn line_of(&self, entry: &Path) -> Option<Line> {
        self.listing.entries.iter().position(|e| e == entry)
    }
}

impl BufferInternal for ExplorerBuffer {
    fn id(&self) -> BufferId {
        self.id
    }

    fn flushed(&mut self, _: Internal) {
        unreachable!("explorer buffer does not have a backing file")
    }

    fn path(&self) -> Option<PathBuf> {
        Some(self.path.clone())
    }

    fn url(&self) -> &Url {
        &self.url
    }

    fn file_url(&self) -> Option<&Url> {
        None
    }

    fn file_type(&self) -> FileType {
        filetype!(explorer)
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn supports_edits(&self) -> bool {
        false
    }

    fn text(&self) -> &(dyn AnyText + 'static) {
        &self.listing.text
    }

    fn version(&self) -> u32 {
        0
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self, _: Internal) -> &mut dyn Any {
        self
    }

    fn edit_flags(&mut self, _: Internal, _deltas: &Deltas<'_>, _flags: EditFlags) {
        unreachable!("explorer buffer is read-only")
    }

    fn keymap(&mut self, _: Internal) -> Option<&mut Keymap> {
        Some(&mut self.keymap)
    }

    fn overlay_highlights<'a>(
        &'a self,
        editor: &'a Editor,
        _view: &crate::db::View,
        _size: Size,
    ) -> Box<dyn Iterator<Item = Highlight> + 'a> {
        let lines = self.listing.text.lines().enumerate();
        Box::new(lines.filter(|(_i, line)| line.ends_with(MAIN_SEPARATOR)).map(|(i, line)| {
            Highlight {
                range: PointRange::new((i, 0usize), (i, line.len())),
                id: editor.highlight_id_by_name(HighlightName::DIRECTORY),
            }
        }))
    }
}
