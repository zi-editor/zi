use zi_core::Size;
use zi_input::{Event, KeyCode, KeyEvent, KeySequence};
use zi_textobject::{FindChar, FindKind, TextObject};

use super::state::State;
use super::{Action, Active, EditError, mode, request_redraw, set_error, set_error_if};
use crate::keymap::{DynKeymap, Keymap, TrieResult};
use crate::{Direction, Editor, Mode};

#[derive(Debug, Clone, Copy)]
pub(super) struct PendingFind {
    kind: FindKind,
    count: usize,
}

impl Editor {
    pub fn input<S>(&mut self, seq: S) -> Result<(), S::Error>
    where
        S: TryInto<KeySequence>,
    {
        for key in seq.try_into()? {
            self.handle_input(Event::Key(key));
        }

        Ok(())
    }

    pub fn handle_input(&mut self, event: impl Into<Event>) {
        match event.into() {
            Event::Key(key) => self.handle_key_event(key),
            Event::Paste(text) => {
                self.status_error = None;
                set_error_if!(self: self.handle_paste(text));
            }
            Event::Resize(width, height) => self.resize(Size::new(width, height)),
        }
    }

    pub(super) fn resize(&mut self, size: Size) {
        assert!(size.height > Self::BOTTOM_BAR_HEIGHT, "height must be at least 3");
        // Subtract 2 from the height to leave room for the status line and command line.
        let size = Size { height: size.height - Self::BOTTOM_BAR_HEIGHT, ..size };
        self.tree.resize(size);
        request_redraw();
    }

    pub(super) fn handle_insert(&mut self, c: char) -> Result<(), EditError> {
        match &mut self.state {
            State::Insert(..) => self.insert_char(Active, c),
            State::Command(state) => {
                state.buffer.push(c);
                self.update_search();
                Ok(())
            }
            State::Normal(_)
            | State::Visual(_)
            | State::VisualLine(_)
            | State::VisualBlock(_)
            | State::OperatorPending(_)
            | State::ReplacePending => unreachable!(),
        }
    }

    #[inline]
    fn handle_key_event(&mut self, key: KeyEvent) {
        self.status_error = None;
        let mode = mode!(self);

        self.dot.record_input(mode, &key);

        if let Some(pending) = self.pending_find.take() {
            self.finish_find(pending, &key);
            return;
        }

        if let Some(digit) = self.count_digit(mode, &key) {
            self.push_count_digit(mode, digit);
            return;
        }

        tracing::trace!(%key, "handling key");
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "every other key goes through the keymap"
        )]
        match key.code() {
            KeyCode::Char(c) if matches!(mode, Mode::ReplacePending) => {
                self.replace_pending_char(c);
            }
            KeyCode::Char(_) if matches!(mode, Mode::Insert | Mode::Command) => {
                self.handle_text_key(mode, key);
            }
            _ => self.handle_command_key(mode, key),
        }
    }

    fn replace_pending_char(&mut self, c: char) {
        self.set_mode(Mode::Insert);
        self.move_cursor(Active, Direction::Right, 1);
        let _ = self.delete_char(Active);
        let _ = self.insert_char(Active, c);
        self.set_mode(Mode::Normal);
    }

    fn resolve_key(&mut self, mode: Mode, key: KeyEvent) -> (TrieResult<Action>, Vec<KeyEvent>) {
        let mut empty = Keymap::default();
        let (_, buf) = self.db.view_and_buffer_mut(self.tree.active());
        self.keymap.pair(buf.keymap().unwrap_or(&mut empty)).on_key(mode, key)
    }

    fn handle_text_key(&mut self, mode: Mode, key: KeyEvent) {
        let (result, buffered) = self.resolve_key(mode, key);
        if let TrieResult::Found(action) = result {
            action(self);
        }

        for event in buffered {
            let KeyCode::Char(c) = event.code() else { unreachable!() };
            if let Err(err) = self.handle_insert(c) {
                set_error!(self, err);
            }
        }
    }

    fn handle_command_key(&mut self, mode: Mode, key: KeyEvent) {
        match self.resolve_key(mode, key).0 {
            TrieResult::Found(action) => self.run_key_action(mode, action),
            TrieResult::Partial => (),
            TrieResult::Nothing => {
                self.count = None;
                if matches!(mode, Mode::OperatorPending(_) | Mode::ReplacePending) {
                    self.set_mode(Mode::Normal);
                }
            }
        }
    }

    fn run_key_action(&mut self, mode: Mode, action: Action) {
        let count = self.count;
        self.dot.start_key();
        action(self);
        if self.count == count && !matches!(mode!(self), Mode::OperatorPending(_)) {
            self.count = None;
        }

        if mode == Mode::Normal && mode!(self) == Mode::Normal {
            self.dot.finalize_normal_mode_change();
            if self.count.is_none() {
                self.dot.clear_normal_keys();
            }
        }
    }

    pub(crate) fn start_find(&mut self, kind: FindKind) {
        let count = self.take_count().unwrap_or(1);
        self.pending_find = Some(PendingFind { kind, count });
    }

    fn finish_find(&mut self, PendingFind { kind, count }: PendingFind, key: &KeyEvent) {
        let KeyCode::Char(target) = key.code() else {
            if let Mode::OperatorPending(_) = self.mode() {
                self.set_mode(Mode::Normal);
            }
            return;
        };

        if let Err(err) = self.motion(Active, FindChar { kind, target }.repeat(count)) {
            set_error!(self, err);
        }
    }
}
