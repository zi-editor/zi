use std::borrow::Cow;

use zi_input::KeyCode;
use zi_text::{Delta, Deltas};

use super::state::State;
use super::{Active, EditError, SnapshotFlags, visual};
use crate::keymap::{DynKeymap, Keymap};
use crate::{Editor, Mode};

impl Editor {
    pub(super) fn handle_paste(&mut self, text: String) -> Result<(), EditError> {
        let text =
            if text.contains('\r') { text.replace("\r\n", "\n").replace('\r', "\n") } else { text };
        if text.is_empty() {
            return Ok(());
        }

        self.pending_find = None;
        let mode = self.mode();
        let mut empty = Keymap::default();
        let (_, buf) = self.db.view_and_buffer_mut(self.tree.active());
        let pending = self.keymap.pair(buf.keymap().unwrap_or(&mut empty)).take_pending(&mode);
        if matches!(mode, Mode::Insert | Mode::Command) {
            for key in pending {
                if let KeyCode::Char(c) = key.code() {
                    self.handle_insert(c)?;
                }
            }
        }

        match &mut self.state {
            State::Command(state) => {
                state.buffer.push_str(&text.replace('\n', " "));
                self.update_search();
                Ok(())
            }
            State::Insert(state) => {
                state.completion.deactivate();
                self.insert_paste(&text)?;
                let State::Insert(state) = &mut self.state else {
                    unreachable!("not in insert mode")
                };
                state.record_paste(&text);
                self.dot.record_paste(Mode::Insert, text);
                Ok(())
            }
            State::Normal(_)
            | State::Visual(_)
            | State::VisualLine(_)
            | State::VisualBlock(_)
            | State::OperatorPending(_)
            | State::ReplacePending => self.paste_into_buffer(text),
        }
    }

    pub(super) fn insert_paste(&mut self, text: &str) -> Result<(), EditError> {
        let start = self.cursor_byte(Active);
        self.edit(Active, &Deltas::insert_at(start, text))?;
        self.set_cursor_bytewise(Active, start + text.len());
        Ok(())
    }

    fn paste_into_buffer(&mut self, text: String) -> Result<(), EditError> {
        let (view, buf) = self.get(Active);
        if *self[buf].settings().readonly.read() {
            return Err(EditError::Readonly);
        }

        let mode = self.mode();
        let cursor = self.cursor(view);
        let buffer = self[buf].text();
        let mut start = buffer.point_to_byte(cursor);
        let mut replacement = Cow::Borrowed(text.as_str());
        let mut ranges = Vec::new();

        if let Some(selection) = self.visual_selection(view) {
            start = buffer.point_to_byte(selection.start_point());
            ranges = selection.byte_ranges(buffer);
            if matches!(selection, visual::Selection::Line { .. }) && !text.ends_with('\n') {
                replacement = Cow::Owned(format!("{text}\n"));
            }
        } else if let Some(grapheme) = zi_text::grapheme::graphemes_from(buffer, start).next() {
            if grapheme.first != '\n' {
                start += grapheme.len;
            }
        }

        let end = start + replacement.len();
        let start_range = ranges.iter().position(|range| range.start == start);
        let range = start_range.map_or(start..start, |index| ranges.swap_remove(index));
        let deltas = Deltas::new(
            std::iter::once(Delta::new(range, replacement))
                .chain(ranges.into_iter().map(|range| Delta::new(range, ""))),
        );

        self.take_count();
        self.dot.clear_normal_keys();
        self[buf].snapshot_cursor(cursor);
        self.edit(buf, &deltas)?;
        if mode != Mode::Normal {
            self.set_mode(Mode::Normal);
        }
        let first_byte_of_last_grapheme =
            zi_text::grapheme::graphemes_before(self[buf].text(), end)
                .next()
                .map_or(start, |grapheme| end - grapheme.len);
        self.set_cursor_bytewise(view, first_byte_of_last_grapheme);
        self[buf].snapshot(SnapshotFlags::empty());
        if mode == Mode::Normal {
            self.dot.record_paste(mode, text);
        }
        Ok(())
    }
}
