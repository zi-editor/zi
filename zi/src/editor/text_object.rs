use zi_core::PointOrByte;
use zi_text::{Deltas, Text};
use zi_textobject::motion::{Motion, MotionFlags};
use zi_textobject::{TextObject, TextObjectFlags, TextObjectKind};

use super::operator_target::OperatorTarget;
use super::register::Registers;
use super::state::{OperatorPendingState, State};
use super::{EditError, Selector, mode};
use crate::buffer::SnapshotFlags;
use crate::view::SetCursorFlags;
use crate::{Editor, Mode, Operator, Point, ViewId, event};

impl Editor {
    /// Applies the text object to the pending operator if there is one.
    /// Conceptually this function is quite simple, but there are lot of quirks to match neovim.
    /// If there a question about why it is this way, the answer is probably "because neovim does it".
    pub(crate) fn text_object(
        &mut self,
        selector: impl Selector<ViewId>,
        obj: impl TextObject,
    ) -> Result<(), EditError> {
        let n = self.take_count().unwrap_or(1);
        let obj = obj.repeat(n);
        let (view, buf) = self.get(selector);

        // text objects only have meaning in operator pending mode
        let State::OperatorPending(state) = &self.state else { return Ok(()) };

        let &OperatorPendingState { operator, count: _ } = state;

        let text = self.db.buffers[buf].text();
        let cursor = self[view].cursor();
        let target_col = self[view].target_col();
        let Some(OperatorTarget {
            range,
            kind: obj_kind,
            start: start_point,
            start_char,
            end_adjusted,
        }) = OperatorTarget::resolve(&obj, text, cursor, operator)
        else {
            // Set cursor to update target column
            // See 0793bc3910afb0982a85f2243b36dcfb2472b5d6
            if obj.flags().contains(TextObjectFlags::UPDATE_TARGET_COLUMN) {
                self.set_cursor(view, cursor);
            }

            self.set_mode(Mode::Normal);
            return Ok(());
        };

        let buffer_is_empty = text.is_empty();
        let content = text.byte_slice(range.clone()).to_string();
        match operator {
            Operator::Yank => self.set_unnamed_register(obj_kind, content),
            Operator::Delete | Operator::Change => {
                self.registers.get_or_insert(Registers::UNNAMED).set(obj_kind, content);
            }
        }

        let (deltas, new_cursor) = match operator {
            Operator::Delete | Operator::Change => {
                let deltas = Deltas::delete(range.clone());
                let cursor = match obj_kind {
                    // linewise deletions move the line but maintain the column
                    TextObjectKind::Linewise => {
                        PointOrByte::Point(start_point.with_byte_col(cursor.byte_col()))
                    }
                    // charwise deletions moves the cursor to the start of the range
                    TextObjectKind::Charwise => PointOrByte::Byte(range.start),
                };
                (deltas, Some(cursor))
            }
            Operator::Yank => {
                let cursor = match obj_kind {
                    TextObjectKind::Linewise if !end_adjusted => {
                        Some(PointOrByte::Point(start_point.with_byte_col(cursor.byte_col())))
                    }
                    TextObjectKind::Linewise | TextObjectKind::Charwise => None,
                };
                (Deltas::empty(), cursor)
            }
        };

        match operator {
            // NOTE: `c` snapshots the buffer before the edit, and `d` saves it after
            Operator::Change => {
                self[buf].snapshot_cursor(start_point);
                self[buf].snapshot(SnapshotFlags::empty());
            }
            Operator::Delete if buffer_is_empty => {
                self.set_mode(Mode::Normal);
                return Ok(());
            }
            Operator::Yank | Operator::Delete => {}
        }

        self.edit(view, &deltas)?;

        match operator {
            Operator::Change => self.set_mode(Mode::Insert),
            Operator::Delete => {
                match obj_kind {
                    TextObjectKind::Linewise => {
                        let cursor = match start_char {
                            // Special case if the motion started at the newline of the prior line.
                            Some('\n') if !end_adjusted => cursor,
                            _ if end_adjusted => start_point,
                            _ => start_point.with_byte_col(cursor.byte_col()),
                        };
                        self[buf].snapshot_cursor(cursor);
                        self[buf].snapshot(SnapshotFlags::empty());
                    }
                    TextObjectKind::Charwise => self[buf].snapshot(SnapshotFlags::ALLOW_EMPTY),
                }
                self.set_mode(Mode::Normal);
            }
            Operator::Yank => self.set_mode(Mode::Normal),
        }

        if let Some(new_cursor) = new_cursor {
            // some conditions where the cursor column is set to the old value
            // https://github.com/neovim/neovim/blob/efb44e0cad294f51e330d57d7590d38de5cec62c/src/nvim/ops.c#L6348-L6354
            let (new_cursor, flags) = if obj_kind.is_linewise()
                && !end_adjusted
                && matches!(operator, Operator::Delete | Operator::Yank)
            {
                assert!(
                    matches!(new_cursor, PointOrByte::Point(_)),
                    "expected point cursor for linewise motion"
                );
                self[view].set_target_col(target_col);
                (new_cursor, SetCursorFlags::FROM_TARGET_COLUMN)
            } else {
                // another vim quirk, move the cursor to the first non-whitespace character
                (new_cursor, SetCursorFlags::START_OF_LINE)
            };

            let (view, buf) = self.db.view_and_buffer_mut(view);
            let size = self.tree.view_size(view.id());
            match new_cursor {
                PointOrByte::Point(point) => {
                    view.set_cursor_linewise(mode!(self), size, buf, point, flags)
                }
                PointOrByte::Byte(byte) => {
                    view.set_cursor_bytewise(mode!(self), size, buf, byte, SetCursorFlags::empty())
                }
            };
        }

        if operator == Operator::Change && obj_kind.is_linewise() {
            self.track_autoindent(view);
        }

        match operator {
            Operator::Delete | Operator::Change => {}
            Operator::Yank => self.dispatch(event::DidYankText { buf, range }),
        }

        Ok(())
    }

    pub fn motion(
        &mut self,
        selector: impl Selector<ViewId>,
        motion: impl Motion,
    ) -> Result<Point, EditError> {
        let view = selector.select(self);
        let (view, buf) = self.db.view_and_buffer_mut(view);
        let view_id = view.id();
        match mode!(self) {
            Mode::OperatorPending(_) => {
                self.text_object(view_id, motion)?;
                Ok(self[view_id].cursor())
            }
            Mode::Normal
            | Mode::Insert
            | Mode::Command
            | Mode::Visual
            | Mode::VisualLine
            | Mode::VisualBlock
            | Mode::ReplacePending => {
                self.search_state.hlsearch = false;

                let text = buf.text();
                let size = self.tree.view_size(view.id());
                let motion_flags = motion.motion_flags();

                let mut flags = SetCursorFlags::empty();
                if motion_flags.contains(MotionFlags::NO_FORCE_UPDATE_TARGET) {
                    flags |= SetCursorFlags::NO_FORCE_UPDATE_TARGET;
                }

                if motion_flags.contains(MotionFlags::USE_TARGET_COLUMN) {
                    flags |= SetCursorFlags::USE_TARGET_COLUMN;
                }

                let point = match motion.motion(text, view.cursor().into()) {
                    PointOrByte::Point(point) => {
                        view.set_cursor_linewise(mode!(self), size, buf, point, flags)
                    }
                    PointOrByte::Byte(byte) => {
                        view.set_cursor_bytewise(mode!(self), size, buf, byte, flags)
                    }
                };
                Ok(point)
            }
        }
    }
}
