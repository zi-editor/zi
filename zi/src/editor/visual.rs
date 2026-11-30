use std::borrow::Cow;
use std::ops::Range;

use zi_core::{Point, PointRange};
use zi_text::grapheme::graphemes_from;
use zi_text::{PointRangeExt, Text, TextBase, TextSlice};

use zi_text::{Delta, Deltas};

use super::register::RegisterKind;
use super::{Selector, mode, set_error, visual};
use crate::buffer::{Buffer, SnapshotFlags};
use crate::view::SetCursorFlags;
use crate::{Editor, Mode, Operator, ViewId};

#[derive(Debug, Clone)]
pub enum Selection {
    Charwise { start: Point, end: Point },
    Line { start_line: usize, end_line: usize },
    Block { lines: Vec<PointRange> },
}

impl Selection {
    pub(crate) fn block(buf: &Buffer, anchor: Point, cursor: Point) -> Self {
        let anchor_span = buf.display_span(anchor);
        let cursor_span = buf.display_span(cursor);
        let cols = anchor_span.start.min(cursor_span.start)..anchor_span.end.max(cursor_span.end);
        let lines = (anchor.line().min(cursor.line())..=anchor.line().max(cursor.line()))
            .map(|line| {
                let bytes = buf.line_byte_range(line, &cols);
                PointRange::new((line, bytes.start), (line, bytes.end))
            })
            .collect();
        Self::Block { lines }
    }

    pub fn content<'a>(&self, text: &'a (impl Text + ?Sized)) -> Cow<'a, str> {
        match self {
            Self::Charwise { start, end } => {
                let start_byte = text.point_to_byte(*start);
                let end_byte = text.point_to_byte(*end) + end_len(text, *end).unwrap_or(0);
                text.byte_slice(start_byte..end_byte).to_cow()
            }
            Self::Line { start_line, end_line } => {
                text.line_slice(*start_line..=*end_line).to_cow()
            }
            Self::Block { lines } => Cow::Owned(
                lines
                    .iter()
                    .map(|range| text.point_slice(*range).to_cow())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        }
    }

    pub fn register_kind(&self) -> RegisterKind {
        match self {
            Self::Charwise { .. } | Self::Block { .. } => RegisterKind::Charwise,
            Self::Line { .. } => RegisterKind::Linewise,
        }
    }

    pub fn byte_ranges(&self, text: &(impl Text + ?Sized)) -> Vec<Range<usize>> {
        match self {
            Self::Charwise { start, end } => {
                let start_byte = text.point_to_byte(*start);
                let end_byte = text.point_to_byte(*end) + end_len(text, *end).unwrap_or(0);
                vec![start_byte..end_byte]
            }
            Self::Line { start_line, end_line } => {
                let start_byte = text.line_to_byte(*start_line);
                let end_byte =
                    text.try_line_to_byte(*end_line + 1).unwrap_or_else(|| text.len_bytes());
                vec![start_byte..end_byte]
            }
            Self::Block { lines } => lines
                .iter()
                .rev()
                .filter(|range| !range.is_empty())
                .map(|range| text.point_range_to_byte_range(*range))
                .collect(),
        }
    }

    pub fn start_point(&self) -> Point {
        match self {
            Self::Charwise { start, .. } => *start,
            Self::Line { start_line, .. } => Point::new(*start_line, 0),
            Self::Block { lines } => lines.first().map_or(Point::new(0, 0), PointRange::start),
        }
    }

    pub fn point_ranges(&self, text: &(impl Text + ?Sized)) -> Vec<PointRange> {
        match self {
            Self::Charwise { start, end } => {
                let end_col = end.byte_col() + end_len(text, *end).unwrap_or(1);
                let range = PointRange::new(*start, Point::new(end.line(), end_col));
                range.explode(text).collect()
            }
            Self::Line { start_line, end_line } => (*start_line..=*end_line)
                .map(|line| {
                    let line_len = text.line(line).map_or(0, |l| l.len_bytes());
                    PointRange::new((line, 0), (line, line_len))
                })
                .collect(),
            Self::Block { lines } => {
                lines.iter().filter(|range| !range.is_empty()).copied().collect()
            }
        }
    }
}

fn end_len(text: &(impl Text + ?Sized), end: Point) -> Option<usize> {
    graphemes_from(text, text.point_to_byte(end)).next().map(|grapheme| grapheme.len)
}

impl Editor {
    pub fn visual_anchor(&self) -> Option<Point> {
        self.state.visual_anchor()
    }

    pub fn visual_selection(&self, selector: impl Selector<ViewId>) -> Option<visual::Selection> {
        let anchor = self.state.visual_anchor()?;
        let view = selector.select(self);
        let cursor = self[view].cursor();
        let (start, end) = if anchor <= cursor { (anchor, cursor) } else { (cursor, anchor) };

        match mode!(self) {
            Mode::Visual => Some(visual::Selection::Charwise { start, end }),
            Mode::VisualLine => {
                Some(visual::Selection::Line { start_line: start.line(), end_line: end.line() })
            }
            Mode::VisualBlock => {
                Some(visual::Selection::block(&self[self.view(view).buffer()], anchor, cursor))
            }
            Mode::Normal
            | Mode::Insert
            | Mode::Command
            | Mode::OperatorPending(_)
            | Mode::ReplacePending => None,
        }
    }

    pub fn visual_op(&mut self, operator: Operator, selector: impl Selector<ViewId> + Copy) {
        let Some(sel) = self.visual_selection(selector) else { return };
        let view = selector.select(self);
        let buf = self.view(view).buffer();
        let content = sel.content(self.db.buffers[buf].text());
        let kind = sel.register_kind();
        self.set_unnamed_register(kind, content.into_owned());

        if matches!(operator, Operator::Delete | Operator::Change) {
            let byte_ranges = sel.byte_ranges(self[buf].text());
            let start_point = sel.start_point();

            if operator == Operator::Change {
                self[buf].snapshot_cursor(start_point);
                self[buf].snapshot(SnapshotFlags::empty());
            }

            let is_linewise_change =
                operator == Operator::Change && matches!(sel, visual::Selection::Line { .. });
            for range in &byte_ranges {
                let deltas = if is_linewise_change {
                    Deltas::new([Delta::new(range.clone(), "\n")])
                } else {
                    Deltas::delete(range.clone())
                };
                if let Err(err) = self.edit(view, &deltas) {
                    set_error!(self, err);
                    return;
                }
            }

            let target_mode =
                if operator == Operator::Change { Mode::Insert } else { Mode::Normal };
            let (view, buf) = self.db.view_and_buffer_mut(view);
            if operator == Operator::Delete {
                buf.snapshot_cursor(start_point);
                buf.snapshot(SnapshotFlags::empty());
            }
            let size = self.tree.view_size(view.id());
            view.set_cursor_bytewise(
                target_mode,
                size,
                buf,
                buf.text().point_to_byte(start_point),
                SetCursorFlags::empty(),
            );
            self.set_mode(target_mode);
        } else {
            let start_point = sel.start_point();
            let (view, buf) = self.db.view_and_buffer_mut(view);
            let size = self.tree.view_size(view.id());
            view.set_cursor_bytewise(
                Mode::Normal,
                size,
                buf,
                buf.text().point_to_byte(start_point),
                SetCursorFlags::empty(),
            );
            self.set_mode(Mode::Normal);
        }
    }

    pub fn visual_yank(&mut self, selector: impl Selector<ViewId> + Copy) {
        self.visual_op(Operator::Yank, selector);
    }

    pub fn visual_delete(&mut self, selector: impl Selector<ViewId> + Copy) {
        self.visual_op(Operator::Delete, selector);
    }

    pub fn visual_change(&mut self, selector: impl Selector<ViewId> + Copy) {
        self.visual_op(Operator::Change, selector);
    }
}
