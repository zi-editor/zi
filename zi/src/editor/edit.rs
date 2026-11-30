use zi_text::{Deltas, Text};

use super::state::State;
use super::{EditError, Selector};
use crate::buffer::EditFlags;
use crate::view::SetCursorFlags;
use crate::{BufferId, Editor, ViewId, event};

impl Editor {
    pub fn edit(
        &mut self,
        selector: impl Selector<BufferId>,
        deltas: &Deltas<'_>,
    ) -> Result<(), EditError> {
        self.edit_flags(selector, deltas, EditFlags::empty())
    }

    // This is a very naive implementation of a random delta generator.
    #[doc(hidden)]
    #[cfg(feature = "rand")]
    pub fn apply_random_deltas<R: rand::Rng + Clone>(
        &mut self,
        mut rng: R,
        selector: impl Selector<BufferId>,
    ) -> Deltas<'static> {
        use rand::RngExt as _;
        use zi_text::Delta;

        let buf = selector.select(self);

        // Set the string to something random otherwise only trivial deltas can be generated.
        let deltas = Deltas::insert_at(0, random_string(rng.clone(), 1000));
        self.edit(buf, &deltas).expect("initial random delta was invalid");

        // TODO should include some special characters like newlines and tabs
        fn random_string(mut rng: impl rand::Rng, n: usize) -> String {
            let len = rng.random_range(0..=n);
            let chars = rng.sample_iter(rand::distr::Alphanumeric);
            chars.take(len).map(|u| u as char).collect()
        }

        let len = self[buf].text().len_bytes();

        let n = rng.random_range(0..=10);
        let mut k = 0;
        let deltas = Deltas::new((0..n).map_while(|_| {
            if k > len {
                return None;
            }

            let start = if k == len { k } else { rng.random_range(k..=len) };
            let end = if start == len { start } else { rng.random_range(start..=len) };
            k = end + 1;
            let range = start..end;

            if rng.random_bool(0.1) {
                return None;
            }

            Some(Delta::new(range, random_string(rng.clone(), 100)))
        }));

        self.edit(buf, &deltas).expect("random delta was invalid");
        deltas
    }

    pub(super) fn edit_flags(
        &mut self,
        selector: impl Selector<BufferId>,
        deltas: &Deltas<'_>,
        flags: EditFlags,
    ) -> Result<(), EditError> {
        let buf = selector.select(self);
        // Don't care if we're actually in insert mode, that's more a key binding namespace.

        if *self[buf].settings().readonly.read() {
            return Err(EditError::Readonly);
        }

        if let State::Insert(state) = &mut self.state {
            state.invalidate_autoindent(buf);
        }

        if !flags.contains(EditFlags::NO_RECORD) {
            self.dot.did_edit();
        }

        let fix_eol = *self[buf].settings().fix_eol.read()
            && !flags.contains(EditFlags::NO_ENSURE_TRAILING_NEWLINE)
            && deltas.has_inserts();

        // Ensure the buffer ends with a newline before performing an insert.
        // This edit won't affect the primary delta so we don't need to adjust it.
        if let Some(change) = fix_eol.then(|| self.ensure_trailing_newline(buf)).flatten() {
            self.dispatch(change);
        }

        let old_text = dyn_clone::clone_box(self[buf].text());
        self[buf].edit_flags(deltas, flags);

        let newline_change = fix_eol.then(|| self.ensure_trailing_newline(buf)).flatten();

        // set the cursor again in relevant views as it may be out of bounds after the edit
        for view in self.views_into_buf(buf) {
            let cursor = self[view].cursor();
            self.set_cursor_flags(view, cursor, SetCursorFlags::NO_FORCE_UPDATE_TARGET);
        }

        self.dispatch(event::DidChangeBuffer { buf, old_text, deltas: deltas.to_owned() });
        if let Some(change) = newline_change {
            self.dispatch(change);
        }
        Ok(())
    }

    fn ensure_trailing_newline(&mut self, buf: BufferId) -> Option<event::DidChangeBuffer> {
        if self[buf].text().chars().next_back() == Some('\n') {
            return None;
        }

        let len = self[buf].text().len_bytes();
        let deltas = Deltas::insert_at(len, "\n");
        let old_text = dyn_clone::clone_box(self[buf].text());
        self[buf].edit(&deltas);
        Some(event::DidChangeBuffer { buf, old_text, deltas })
    }

    pub(super) fn views_into_buf(&self, buf: BufferId) -> impl Iterator<Item = ViewId> + 'static {
        self.tree
            .views()
            .filter(move |&view| self.view(view).buffer() == buf)
            // Collect first to avoid borrowing self
            .collect::<Vec<_>>()
            .into_iter()
    }
}
