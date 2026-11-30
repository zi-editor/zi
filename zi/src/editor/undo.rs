use zi_core::PointOrByte;

use super::{EditError, Selector, mode};
use crate::buffer::EditFlags;
use crate::view::SetCursorFlags;
use crate::{BufferId, Editor};

impl Editor {
    pub fn redo(&mut self, selector: impl Selector<BufferId>) -> Result<bool, EditError> {
        self.undoredo(selector, false)
    }

    pub fn undo(&mut self, selector: impl Selector<BufferId>) -> Result<bool, EditError> {
        self.undoredo(selector, true)
    }

    fn undoredo(
        &mut self,
        selector: impl Selector<BufferId>,
        undo: bool,
    ) -> Result<bool, EditError> {
        let buf = selector.select(self);
        let Some(entry) = (if undo { self[buf].undo() } else { self[buf].redo() }) else {
            return Ok(false);
        };

        if undo {
            for change in entry.changes.iter().rev() {
                self.edit_flags(
                    buf,
                    &change.inversions,
                    EditFlags::NO_RECORD | EditFlags::NO_ENSURE_TRAILING_NEWLINE,
                )?;
            }
        } else {
            for change in &entry.changes[..] {
                self.edit_flags(
                    buf,
                    &change.deltas,
                    EditFlags::NO_RECORD | EditFlags::NO_ENSURE_TRAILING_NEWLINE,
                )?;
            }
        }

        let earliest_change = entry
            .changes
            .iter()
            .flat_map(|change| change.deltas.iter().map(|delta| delta.range().start))
            .min();
        let cursor = match (entry.cursor, earliest_change) {
            (Some(cursor), _) => cursor.into(),
            (None, Some(start)) => start.into(),
            (None, None) => return Ok(false),
        };

        for view in self.views_into_buf(buf) {
            let size = self.tree.view_size(view);
            let (view, buf) = self.db.view_and_buffer_mut(view);
            match cursor {
                PointOrByte::Point(point) => {
                    view.set_cursor_linewise(mode!(self), size, buf, point, SetCursorFlags::empty())
                }
                PointOrByte::Byte(byte) => {
                    view.set_cursor_bytewise(mode!(self), size, buf, byte, SetCursorFlags::empty())
                }
            };
        }

        Ok(true)
    }

    // Don't think we want this to be a public api, used for tests for now
    #[doc(hidden)]
    pub fn clear_undo(&mut self, selector: impl Selector<BufferId>) {
        self.buffer_mut(selector).clear_undo();
    }
}
