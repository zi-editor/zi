use zi_input::{KeyCode, KeyEvent};

use super::state::State;
use crate::keymap::{DynKeymap, Keymap};
use crate::{Editor, Mode};

/// A count typed before a command. Like vim's, it stops growing at 999999999.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Count(u32);

impl Count {
    const MAX: u32 = 999_999_999;

    /// The count after typing `digit`, appended to `count` if one was typed already
    pub(crate) fn push_digit(count: Option<Self>, digit: u8) -> Self {
        let Self(n) = count.unwrap_or(Self(0));
        Self(n.saturating_mul(10).saturating_add(u32::from(digit)).min(Self::MAX))
    }

    pub(crate) fn saturating_mul(self, Self(other): Self) -> Self {
        let Self(n) = self;
        Self(n.saturating_mul(other).min(Self::MAX))
    }

    pub(crate) fn get(self) -> usize {
        let Self(n) = self;
        n as usize
    }
}

impl Editor {
    /// The digit `key` types into the count. As in vim, a count is read before the keymap sees
    /// the key, and `0` only continues a count.
    pub(super) fn count_digit(&mut self, mode: Mode, key: &KeyEvent) -> Option<u8> {
        match mode {
            Mode::Normal
            | Mode::OperatorPending(_)
            | Mode::Visual
            | Mode::VisualLine
            | Mode::VisualBlock => {}
            Mode::Insert | Mode::Command | Mode::ReplacePending => return None,
        }

        let KeyCode::Char(c @ '0'..='9') = key.code() else { return None };
        if !key.modifiers().is_empty() || (c == '0' && self.count.is_none()) {
            return None;
        }

        let mut empty = Keymap::default();
        let (_, buf) = self.db.view_and_buffer_mut(self.tree.active());
        if self.keymap.pair(buf.keymap().unwrap_or(&mut empty)).is_pending(&mode) {
            return None;
        }

        c.to_digit(10).map(|digit| digit as u8)
    }

    pub(crate) fn take_count(&mut self) -> Option<usize> {
        self.take_pending_count().map(Count::get)
    }

    pub(super) fn take_pending_count(&mut self) -> Option<Count> {
        let count = self.pending_count();
        self.count = None;
        if let State::OperatorPending(state) = &mut self.state {
            state.count = None;
        }
        count
    }

    /// The count typed so far, multiplied by the count typed before a pending operator (`2d3w` is 6)
    fn pending_count(&self) -> Option<Count> {
        let operator_count = match &self.state {
            State::OperatorPending(state) => state.count,
            State::Normal(_)
            | State::Insert(_)
            | State::Command(_)
            | State::Visual(_)
            | State::VisualLine(_)
            | State::VisualBlock(_)
            | State::ReplacePending => None,
        };

        match (operator_count, self.count) {
            (Some(operator_count), Some(count)) => Some(operator_count.saturating_mul(count)),
            (operator_count, count) => operator_count.or(count),
        }
    }

    pub(super) fn push_count_digit(&mut self, mode: Mode, digit: u8) {
        self.count = Some(Count::push_digit(self.count, digit));
        self.dot.save_count(mode, self.pending_count().expect("count is set"));
    }
}

#[cfg(test)]
mod tests {
    use super::Count;

    #[test]
    fn push_digit() {
        let count =
            [1, 2, 3].into_iter().fold(None, |count, digit| Some(Count::push_digit(count, digit)));
        assert_eq!(count.map(Count::get), Some(123));
    }

    #[test]
    fn push_digit_stops_at_max() {
        let count = (0..20).fold(None, |count, _| Some(Count::push_digit(count, 9)));
        assert_eq!(count.map(Count::get), Some(999_999_999));
    }

    #[test]
    fn saturating_mul_stops_at_max() {
        let count = Count::push_digit(None, 9);
        let big = (0..9).fold(None, |count, _| Some(Count::push_digit(count, 9))).unwrap();
        assert_eq!(big.saturating_mul(count).get(), 999_999_999);
        assert_eq!(count.saturating_mul(count).get(), 81);
    }
}
