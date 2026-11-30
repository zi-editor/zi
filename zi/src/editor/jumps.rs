use super::{Active, Selector};
use crate::{Editor, Location, VerticalAlignment, ViewId};

impl Editor {
    pub fn jump_to(&mut self, loc: impl Into<Location>) {
        self.jump(self.current_location(), loc.into());
    }

    pub(super) fn jump(&mut self, from: Location, to: Location) {
        let jumps = self.view_mut(Active).jump_list_mut();
        jumps.push(from);
        self.goto(to);
    }

    pub(crate) fn goto(&mut self, Location { buf, point }: Location) {
        self.set_buffer(Active, buf);
        self.set_cursor(Active, point);
        self.align_view(Active, VerticalAlignment::Center);
    }

    pub fn jump_forward(&mut self, selector: impl Selector<ViewId>) -> Option<Location> {
        let view = selector.select(self);
        let loc = loop {
            let loc = *self.view_mut(view).jump_list_mut().next()?;
            if self.has_buffer(loc.buf) {
                break loc;
            }
        };
        self.goto(loc);
        Some(loc)
    }

    pub fn jump_back(&mut self, selector: impl Selector<ViewId>) -> Option<Location> {
        let view = selector.select(self);
        let current = self.current_location();
        let loc = loop {
            let loc = *self.view_mut(view).jump_list_mut().prev(current)?;
            if self.has_buffer(loc.buf) {
                break loc;
            }
        };
        self.goto(loc);
        Some(loc)
    }

    pub fn current_location(&self) -> Location {
        let (view, buf) = self.db.view_and_buffer(self.tree.active());
        Location { buf: buf.id(), point: view.cursor() }
    }
}
