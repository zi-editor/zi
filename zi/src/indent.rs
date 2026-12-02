use zi_text::TextSlice;

use crate::FileType;
use crate::buffer::IndentSettings;

/// Which side of the reference line a new line opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Open {
    /// `<CR>` and `o`: the reference line is the one above the new line.
    Below,
    /// `O`: the reference line is the one below the new line.
    Above,
}

/// The indent of a new line opened next to `line`, as vim's `autoindent` and `smartindent` make it.
/// It is as wide as `line`'s indent, and written with tabs or spaces as `indent` says, whatever
/// `line`'s indent was written with. Where braces open blocks, it is one level wider below a line
/// ending with `{` and above a line starting with `}`.
pub(crate) fn newline_indent<'a>(
    line: &impl TextSlice<'a>,
    open: Open,
    file_type: FileType,
    tab_width: u8,
    indent: IndentSettings,
) -> String {
    let tab_width = usize::from(tab_width.max(1));
    let mut width =
        line.chars().take_while(|c| c.is_whitespace() && *c != '\n').fold(0, |width, c| match c {
            '\t' => width + tab_width - width % tab_width,
            _ => width + 1,
        });

    let adds_level = match open {
        Open::Below => line.chars().next_back() == Some('{'),
        Open::Above => line.chars().find(|c| !c.is_whitespace()) == Some('}'),
    };
    if adds_level && braces_open_blocks(file_type) {
        width += match indent {
            IndentSettings::Spaces(n) => usize::from(n),
            IndentSettings::Tabs => tab_width,
        };
    }

    match indent {
        IndentSettings::Spaces(_) => " ".repeat(width),
        IndentSettings::Tabs => {
            let (tabs, spaces) = (width / tab_width, width % tab_width);
            format!("{}{}", "\t".repeat(tabs), " ".repeat(spaces))
        }
    }
}

/// Whether `{` and `}` open and close indented blocks in `file_type`, for the languages with a
/// bundled grammar. A stopgap until tree-sitter indent queries decide this.
fn braces_open_blocks(file_type: FileType) -> bool {
    let known = FileType::known();
    [
        known.c,
        known.cpp,
        known.c_sharp,
        known.objc,
        known.javascript,
        known.typescript,
        known.tsx,
        known.rust,
        known.go,
        known.swift,
        known.css,
        known.json,
        known.nix,
    ]
    .contains(&file_type)
}
