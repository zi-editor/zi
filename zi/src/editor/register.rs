use std::collections::BTreeMap;
use std::sync::Arc;

use zi_text::{Delta, Deltas, Text};
use zi_textobject::TextObjectKind;

use super::{EditError, Selector, mode, register, set_error, with_clipboard};
use crate::view::SetCursorFlags;
use crate::{Editor, Point, ViewId};

#[derive(Default)]
pub struct Registers {
    registers: BTreeMap<char, Register>,
}

impl Registers {
    pub const UNNAMED: char = '"';

    pub fn get(&self, name: char) -> Option<&Register> {
        self.registers.get(&name)
    }

    pub(crate) fn get_or_insert(&mut self, name: char) -> &mut Register {
        self.registers.entry(name).or_default()
    }
}

#[derive(Default, Clone)]
pub struct Register {
    pub kind: RegisterKind,
    pub content: String,
}

impl Register {
    pub(crate) fn set(&mut self, kind: impl Into<RegisterKind>, content: impl Into<String>) {
        self.kind = kind.into();
        self.content = content.into();
        match self.kind {
            RegisterKind::Charwise => {}
            RegisterKind::Linewise => {
                if !self.content.ends_with('\n') {
                    self.content.push('\n');
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RegisterKind {
    #[default]
    Charwise,
    Linewise,
}

impl From<TextObjectKind> for RegisterKind {
    fn from(kind: TextObjectKind) -> Self {
        match kind {
            TextObjectKind::Charwise => RegisterKind::Charwise,
            TextObjectKind::Linewise => RegisterKind::Linewise,
        }
    }
}

impl Editor {
    pub fn register(&self, name: char) -> Option<&register::Register> {
        self.registers.get(name)
    }

    pub(super) fn set_unnamed_register(&mut self, kind: impl Into<RegisterKind>, content: String) {
        let reg = self.registers.get_or_insert(Registers::UNNAMED);
        reg.set(kind, content);
        let content = reg.content.clone();
        if let Err(err) = with_clipboard!(self, |cb| cb.set_text(content)) {
            set_error!(self, err);
        }
    }

    pub fn paste_after(&mut self, selector: impl Selector<ViewId>) -> Result<(), EditError> {
        // FIXME very naive implementation.
        let Some(reg) = self.registers.get(Registers::UNNAMED).cloned() else {
            return Ok(());
        };

        match reg.kind {
            register::RegisterKind::Charwise => self.insert(selector, &reg.content),
            register::RegisterKind::Linewise => {
                let (view, buf) = self.get(selector);
                let cursor = self[view].cursor();
                let text = self[buf].text();
                let line_start_byte = text.line_to_byte(cursor.line() + 1).min(text.len_bytes());
                let ends_line = line_start_byte
                    .checked_sub(1)
                    .is_some_and(|byte| text.char_at_byte(byte) == Some('\n'));
                let content = if ends_line {
                    reg.content
                } else {
                    format!("\n{}", reg.content.strip_suffix('\n').unwrap_or(&reg.content))
                };
                let deltas = Deltas::new([Delta::insert_at(line_start_byte, content)]);
                self.edit(buf, &deltas)?;
                let (view, buf) = self.db.view_and_buffer_mut(view);
                let size = self.tree.view_size(view.id());
                view.set_cursor_linewise(
                    mode!(self),
                    size,
                    buf,
                    Point::new(cursor.line() + 1, 0),
                    SetCursorFlags::START_OF_LINE,
                );
                Ok(())
            }
        }
    }
}
