use zi_core::PointRange;
use zi_text::{Delta, Deltas, Text, TextSlice};
use zi_textobject::motion;

use super::state::{InsertEdit, State};
use super::{Active, EditError, Selector, mode, set_error_if};
use crate::buffer::{IndentSettings, SnapshotFlags};
use crate::completion::Completion;
use crate::view::SetCursorFlags;
use crate::{AnyText, BufferId, Editor, IndentQuery, Mode, Point, ViewId, event};
use tree_sitter::Tree;

impl Editor {
    pub(super) fn insert_to_normal(&mut self) {
        assert_eq!(self.mode(), Mode::Insert);
        set_error_if!(self: self.repeat_insert());
        let (_, buf) = self.get(Active);

        let State::Insert(state) = &mut self.state else { unreachable!("not in insert mode") };
        if let Some((autoindent_buffer, end)) = state.autoindent.take() {
            let range = PointRange::new(end.with_byte_col(0), end);
            let byte_range = self[autoindent_buffer].text().point_range_to_byte_range(range);
            let _ = self.edit(autoindent_buffer, &Deltas::delete(byte_range));
        }

        self[buf].snapshot(SnapshotFlags::empty());
        // Move cursor left when exiting insert mode
        let _ = self.motion(Active, motion::PrevChar);

        // Request diagnostics using the pull model to ensure we have the latest diagnostics
        let fut = self.request_diagnostics(Active);
        self.spawn("pull diagnostics", fut);
    }

    /// Repeat the edits of an insert started with a count (`3ihi<Esc>` inserts `hihihi`)
    fn repeat_insert(&mut self) -> Result<(), EditError> {
        let State::Insert(state) = &mut self.state else { unreachable!("not in insert mode") };
        let Some(count) = state.count.take() else { return Ok(()) };
        let edits = std::mem::take(&mut state.edits);
        for _ in 1..count.get() {
            for edit in &edits {
                match edit {
                    InsertEdit::Char(c) => self.insert_char(Active, *c)?,
                    InsertEdit::Paste(text) => self.insert_paste(text)?,
                    InsertEdit::DeleteChar => self.delete_char(Active)?,
                }
            }
        }
        Ok(())
    }

    pub fn repeat_last_insert(&mut self) -> Result<(), EditError> {
        for event in self.dot.events().to_vec() {
            self.handle_input(event);
        }

        Ok(())
    }

    // Bad API used in tests for now
    #[doc(hidden)]
    pub fn delete_char(&mut self, selector: impl Selector<ViewId>) -> Result<(), EditError> {
        match &mut self.state {
            State::Command(state) => {
                state.buffer.pop();
                if state.buffer.is_empty() {
                    self.set_mode(Mode::Normal);
                }
                self.update_search();
                Ok(())
            }
            State::Normal(_)
            | State::Insert(_)
            | State::Visual(_)
            | State::VisualLine(_)
            | State::VisualBlock(_)
            | State::OperatorPending(_)
            | State::ReplacePending => {
                let view = selector.select(self);
                let (view, buf) = self.db.view_and_buffer_mut(view);
                if buf.is_readonly() {
                    return Err(EditError::Readonly);
                }

                let cursor = view.cursor();
                let text = buf.text();
                let byte_idx = text.point_to_byte(cursor);
                let Some(grapheme) = zi_text::grapheme::graphemes_before(text, byte_idx).next()
                else {
                    return Ok(());
                };
                let start_byte_idx = byte_idx
                    .checked_sub(grapheme.len)
                    .expect("just checked there's a grapheme here");

                buf.edit(&Deltas::delete(start_byte_idx..byte_idx));
                if let State::Insert(state) = &mut self.state {
                    state.invalidate_autoindent(buf.id());
                    state.record_delete(byte_idx - start_byte_idx);
                }

                view.set_cursor_bytewise(
                    mode!(self),
                    self.tree.view_size(view.id()),
                    buf,
                    start_byte_idx,
                    SetCursorFlags::empty(),
                );

                let view = view.id();
                self.dispatch(event::DidDeleteChar { view });

                Ok(())
            }
        }
    }

    pub fn insert_char(
        &mut self,
        selector: impl Selector<ViewId>,
        c: char,
    ) -> Result<(), EditError> {
        let mut cbuf = [0; 4];
        let view = self.view(selector);
        let cursor = view.cursor();

        let cursor_byte = self[view.buffer()].text().point_to_byte(cursor);
        let view_id = view.id();
        self.edit(view_id, &Deltas::insert_at(cursor_byte, &*c.encode_utf8(&mut cbuf)))?;
        if let State::Insert(state) = &mut self.state {
            state.record_insert(c);
        }

        match c {
            '\n' => {
                self.set_cursor_bytewise(view_id, cursor_byte + c.len_utf8());
                self.indent_new_line(view_id, zi_indent::Open::Below)?;
                self.track_autoindent(view_id);
            }
            _ => {
                self.motion(Active, motion::NextChar)?;
            }
        }

        self.dispatch(event::DidInsertChar { view: view_id, char: c });

        Ok(())
    }

    pub fn tab(&mut self) -> Result<(), EditError> {
        match &mut self.state {
            State::Normal(..) => {
                // TODO
                Ok(())
            }
            State::Insert(state) => {
                if let Completion::Active(state) = &mut state.completion {
                    if let Some(delta) = state.select_next() {
                        self.apply_completion_delta(&delta)?;
                    }
                } else {
                    let (view, buf) = self.get(Active);
                    let indent = *self[buf].settings().indent.read();
                    match indent {
                        // Should probably align to a multiple of `n`
                        IndentSettings::Spaces(n) => self.insert(view, &" ".repeat(n as usize))?,
                        IndentSettings::Tabs => self.insert_char(view, '\t')?,
                    }
                }
                Ok(())
            }
            // TODO
            State::Visual(..)
            | State::VisualLine(..)
            | State::VisualBlock(..)
            | State::Command(..)
            | State::OperatorPending(_)
            | State::ReplacePending => Ok(()),
        }
    }

    pub fn backtab(&mut self) -> Result<(), EditError> {
        match &mut self.state {
            State::Normal(..) => {
                // TODO
                Ok(())
            }
            State::Insert(state) => {
                if let Completion::Active(state) = &mut state.completion {
                    if let Some(delta) = state.select_prev() {
                        self.apply_completion_delta(&delta)?;
                    }
                } else {
                    // TODO
                }
                Ok(())
            }
            // TODO
            State::Visual(..)
            | State::VisualLine(..)
            | State::VisualBlock(..)
            | State::Command(..)
            | State::OperatorPending(_)
            | State::ReplacePending => Ok(()),
        }
    }

    /// If the cursor's line holds only the indent before the cursor, leaving insert mode before
    /// anything else edits the buffer removes that indent, as vim does with `autoindent`.
    pub(super) fn track_autoindent(&mut self, view: ViewId) {
        let (view, buf) = self.get(view);
        let end = self.cursor(view);
        let Some((len, indent)) =
            self[buf].text().line(end.line()).map(|line| (line.len_bytes(), line.indent()))
        else {
            return;
        };
        if end.byte_col() == 0 || end.byte_col() != len || indent != len {
            return;
        }
        if let State::Insert(state) = &mut self.state {
            state.autoindent = Some((buf, end));
        }
    }

    /// Indent the line `<CR>` or `o` opened at the cursor, as vim does with `autoindent` and
    /// nvim-treesitter's `indentexpr`.
    /// Indent the cursor's line, just opened `from` its reference line, as vim does with
    /// `autoindent` and nvim-treesitter's `indentexpr`, and put the cursor after the indent.
    pub(super) fn indent_new_line(
        &mut self,
        view: ViewId,
        from: zi_indent::Open,
    ) -> Result<(), EditError> {
        let (view, buf) = self.get(view);
        let line = self[view].cursor().line();
        let settings = self[buf].settings();
        let style = zi_indent::IndentStyle {
            tab_width: *settings.tab_width.read(),
            indent: *settings.indent.read(),
        };
        zi_indent::indent_new_line(&mut NewLine { editor: self, view, buf }, line, from, style)
    }

    pub fn insert(&mut self, selector: impl Selector<ViewId>, text: &str) -> Result<(), EditError> {
        let view = selector.select(self);
        for c in text.chars() {
            self.insert_char(view, c)?;
        }
        Ok(())
    }
}

/// The view and buffer of a line `<CR>`, `o` or `O` opened, for [`zi_indent::indent_new_line`].
struct NewLine<'a> {
    editor: &'a mut Editor,
    view: ViewId,
    buf: BufferId,
}

impl zi_indent::IndentTarget for NewLine<'_> {
    type Error = EditError;

    fn text(&self) -> &dyn AnyText {
        self.editor[self.buf].text()
    }

    fn syntax(&self) -> Option<(&Tree, &IndentQuery)> {
        let syntax = self.editor[self.buf].syntax()?;
        Some((syntax.tree()?, syntax.indents_query()?))
    }

    /// Also puts the cursor after the indent.
    fn set_indent(&mut self, line: usize, indent: &str) -> Result<(), EditError> {
        let text = self.editor[self.buf].text();
        let leading = text.line(line).map_or(0, |slice| slice.indent());
        let start_byte = text.line_to_byte(line);
        if text.byte_slice(start_byte..start_byte + leading).dyn_to_cow() != indent {
            let delta = Delta::new(start_byte..start_byte + leading, indent.to_owned());
            self.editor.edit(self.buf, &Deltas::new([delta]))?;
        }
        self.editor.set_cursor(self.view, Point::new(line, indent.len()));
        Ok(())
    }
}
