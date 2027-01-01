use std::io;
use std::path::Path;

use ustr::Ustr;
use zi_core::PointOrByte;
use zi_text::{AnyText, Rope};

use super::db::ViewQueries as _;
use super::{Selector, mode};
use crate::buffer::{self, Buffer, InspectorBuffer, TextBuffer};
use crate::namespace::NamespaceQueries as _;
use crate::syntax::Syntax;
use crate::view::{ViewGroup, ViewGroupQueries as _};
use crate::{
    BufferId, Direction, Editor, FileType, Namespace, NamespaceId, VerticalAlignment, View,
    ViewGroupId, ViewId, event, filetype,
};

impl Editor {
    pub fn set_buffer(&mut self, view: impl Selector<ViewId>, buf: impl Selector<BufferId>) {
        let view = view.select(self);
        let buf = buf.select(self);
        let prev = self.db.views[view].buffer();
        self.db.set_buffer(view, buf);
        self.clamp_view(view);
        self.wipe_if_hidden(prev);
    }

    fn clamp_view(&mut self, view: ViewId) {
        // A view that was never in the tree has no size, but it can't have left the start either.
        if self[view].is_at_start() {
            return;
        }

        let size = self.tree.view_size(view);
        let (view, buf) = self.db.view_and_buffer_mut(view);
        view.clamp_state(mode!(self), size, buf);
    }

    #[inline]
    pub fn view(&self, selector: impl Selector<ViewId>) -> &crate::db::View {
        self.db.views.get(selector.select(self)).expect("bad view id")
    }

    #[inline]
    pub(crate) fn view_mut(&mut self, selector: impl Selector<ViewId>) -> &mut View {
        self.db.view_mut(selector.select(self))
    }

    pub fn text(&self, selector: impl Selector<BufferId>) -> &dyn AnyText {
        self.buffer(selector).text()
    }

    #[inline]
    pub fn buffer(&self, selector: impl Selector<BufferId>) -> &Buffer {
        &self.db.buffers.get(selector.select(self)).expect("bad buffer id").buffer
    }

    #[inline]
    pub fn has_view(&self, view: ViewId) -> bool {
        self.db.views.contains(view)
    }

    #[inline]
    pub fn has_buffer(&self, buf: BufferId) -> bool {
        self.db.buffers.contains(buf)
    }

    #[inline]
    pub(crate) fn buffer_mut(&mut self, selector: impl Selector<BufferId>) -> &mut Buffer {
        self.db.buffer_mut(selector.select(self))
    }

    #[inline]
    pub fn buffers(&self) -> impl Iterator<Item = &Buffer> {
        self.db.buffers.iter().map(|row| &row.row().buffer)
    }

    pub fn set_view_group(&mut self, selector: impl Selector<ViewId>, group: ViewGroupId) {
        let view = selector.select(self);
        self.db.set_group(view, group);
    }

    /// An iterator over all views in the view tree.
    // Note: this is not the same as `self.db.views.values()`
    #[inline]
    pub fn views(&self) -> impl Iterator<Item = &crate::db::View> {
        self.tree.views().map(move |id| self.view(id))
    }

    #[inline]
    pub fn view_only(&mut self, view: ViewId) {
        self.tree.view_only(view);
    }

    pub fn split(
        &mut self,
        selector: impl Selector<ViewId>,
        direction: Direction,
        constraint: tui::Constraint,
    ) -> ViewId {
        let view_id = selector.select(self);
        let row = self.view(view_id);
        let (id, buf, view) = (row.id(), row.buffer(), row.view.clone());
        let split_view = self.db.insert_view(buf, None, |id| View::split_from(id, view));
        self.db.copy_buffer_views(id, split_view);
        self.tree.split(id, split_view, direction, constraint);
        split_view
    }

    pub fn focus(&mut self, selector: impl Selector<ViewId>) {
        let id = selector.select(self);
        self.tree.focus(id);
    }

    pub fn focus_direction(&mut self, direction: Direction) -> ViewId {
        self.tree.focus_direction(direction)
    }

    pub(super) fn get(&self, selector: impl Selector<ViewId>) -> (ViewId, BufferId) {
        let view = selector.select(self);
        let buf = self.view(view).buffer();
        (view, buf)
    }

    fn wipe_if_hidden(&mut self, buf: BufferId) {
        if *self[buf].settings().buf_hidden.read() == buffer::BufHidden::Wipe
            && self.db.views.by_buf(&buf).next().is_none()
        {
            self[buf].on_wipe();
            rel::Database::delete(&mut self.db, buf).expect("no view shows it");
        }
    }

    pub fn close_view(&mut self, selector: impl Selector<ViewId>) {
        let view = selector.select(self);
        if self.tree.close_view(view).is_err() {
            // already closed
            return;
        }

        self.dispatch(event::DidCloseView { view });

        let closed = &self.db.views[view];
        let (buf, group) = (closed.buffer(), closed.group());
        rel::Database::delete(&mut self.db, view).expect("a view in the tree is in the db");
        self.wipe_if_hidden(buf);

        if let Some(group) = group {
            let views = self.db.views.by_group(&Some(group)).map(|v| v.id()).collect::<Vec<_>>();
            // Ungroups the views, so closing them below doesn't come back here.
            rel::Database::delete(&mut self.db, group).expect("the view's group exists");

            // close all views in the same group
            for v in views {
                self.close_view(v);
            }
        }
    }

    pub fn scroll_by(&mut self, selector: impl Selector<ViewId>, direction: Direction, amt: usize) {
        let view = selector.select(self);
        let (view, buf) = self.db.view_and_buffer_mut(view);
        let size = self.tree.view_size(view.id());
        view.scroll(mode!(self), size, buf, direction, amt);
    }

    /// Scroll by the view's `scroll` setting, as vim's `<C-d>` and `<C-u>` do.
    /// A count sets the setting first, capped at the view height.
    pub(crate) fn scroll(
        &mut self,
        selector: impl Selector<ViewId>,
        direction: Direction,
        count: Option<usize>,
    ) {
        let view = selector.select(self);
        let height = usize::from(self.tree.view_area(view).height);
        let scroll = &self.view(view).settings().scroll;
        if let Some(count) = count {
            scroll.write(count.min(height));
        }

        let amt = match *scroll.read() {
            0 => height / 2,
            n => n,
        };
        let start = self[view].cursor().line();
        self.scroll_by(view, direction, amt);
        let moved = start.abs_diff(self[view].cursor().line());

        let (view, buf) = self.db.view_and_buffer_mut(view);
        let size = self.tree.view_size(view.id());
        view.move_cursor(mode!(self), size, buf, direction, amt.saturating_sub(moved));
    }

    // Not sure if this should be public API
    pub(crate) fn reveal(
        &mut self,
        selector: impl Selector<ViewId>,
        point: impl Into<PointOrByte>,

        alignment: VerticalAlignment,
    ) {
        self.set_cursor(&selector, point);
        self.align_view(&selector, alignment);
    }

    pub fn inspect(&mut self, selector: impl Selector<ViewId>) {
        let inspector_view = self.view(selector).id();
        self.split(inspector_view, Direction::Up, tui::Constraint::Percentage(70));
        let buf = self.db.insert_buffer(|id| Buffer::new(InspectorBuffer::new(id)));
        self.set_buffer(inspector_view, buf);
    }

    /// Create a new view group with the given key.
    /// If a view group with the same key already exists, returns `Err(id)`
    pub fn create_view_group(&mut self, key: impl Into<Ustr>) -> Result<ViewGroupId, ViewGroupId> {
        let key = key.into();
        if let Some(group) = self.db.view_groups.by_key(&key) {
            return Err(group.id());
        }

        Ok(rel::Database::insert_with(&mut self.db, |id| ViewGroup::new(id, key))
            .expect("the key was checked above"))
    }

    /// A new text buffer named `name`, holding `text`, that no file backs. Its text supports edits.
    pub fn create_buffer(
        &mut self,
        name: impl AsRef<Path>,
        text: &str,
        settings: buffer::Settings,
    ) -> BufferId {
        self.insert_text_buffer(name, text, settings, filetype!(text), None)
    }

    /// Like [`Editor::create_buffer`], but of file type `ft`, with the syntax the backend has for
    /// it.
    pub fn create_buffer_with_file_type(
        &mut self,
        name: impl AsRef<Path>,
        text: &str,
        settings: buffer::Settings,
        ft: FileType,
    ) -> io::Result<BufferId> {
        let syntax = self.backend.new_syntax(ft)?;
        Ok(self.insert_text_buffer(name, text, settings, ft, syntax))
    }

    fn insert_text_buffer(
        &mut self,
        name: impl AsRef<Path>,
        text: &str,
        settings: buffer::Settings,
        ft: FileType,
        syntax: Option<Box<dyn Syntax>>,
    ) -> BufferId {
        let theme = self.theme();
        let theme = theme.read();
        self.db.insert_buffer(|id| {
            Buffer::new(TextBuffer::new(id, settings, ft, name, Rope::from(text), &theme, syntax))
        })
    }

    pub fn create_view(&mut self, buf: BufferId) -> ViewId {
        self.db.insert_view(buf, None, View::new)
    }

    pub fn create_namespace(&mut self, name: impl Into<Ustr>) -> NamespaceId {
        let name = name.into();
        if let Some(ns) = self.db.namespaces.by_name(&name) {
            return ns.id();
        }

        rel::Database::insert_with(&mut self.db, |id| Namespace::new(id, name))
            .expect("the name was checked above")
    }

    pub fn align_view(&mut self, selector: impl Selector<ViewId>, alignment: VerticalAlignment) {
        let view = selector.select(self);
        let size = self.tree.view_size(view);
        self.db.view_mut(view).align(size, alignment);
    }
}
