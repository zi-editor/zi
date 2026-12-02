use zi_text::{AnyText, TextSlice};

use crate::buffer::IndentSettings;
use crate::syntax::{IndentOptions, Syntax, TreeIndent, get_indent};

/// The width of `line`'s indent, with tabs to the next multiple of `tab_width`.
fn indent_width<'a>(line: &impl TextSlice<'a>, tab_width: u8) -> usize {
    let tab_width = usize::from(tab_width.max(1));
    line.chars().take_while(|c| c.is_whitespace() && *c != '\n').fold(0, |width, c| match c {
        '\t' => width + tab_width - width % tab_width,
        _ => width + 1,
    })
}

/// An indent `width` columns wide, written with tabs or spaces as `indent` says.
fn render_indent(width: usize, tab_width: u8, indent: IndentSettings) -> String {
    let tab_width = usize::from(tab_width.max(1));
    match indent {
        IndentSettings::Spaces(_) => " ".repeat(width),
        IndentSettings::Tabs => {
            let (tabs, spaces) = (width / tab_width, width % tab_width);
            format!("{}{}", "\t".repeat(tabs), " ".repeat(spaces))
        }
    }
}

/// The indent vim's `autoindent` gives a line opened next to `line`: as wide as `line`'s indent,
/// and written with tabs or spaces as `indent` says, whatever `line`'s indent was written with.
pub(crate) fn autoindent<'a>(
    line: &impl TextSlice<'a>,
    tab_width: u8,
    indent: IndentSettings,
) -> String {
    render_indent(indent_width(line, tab_width), tab_width, indent)
}

/// The indent the syntax's indent query gives line `line` (0-based) of `text`, as
/// nvim-treesitter's `indentexpr` does, or `None` without an indent query or where it keeps the
/// line's `autoindent`.
pub(crate) fn syntax_indent(
    syntax: &dyn Syntax,
    text: &dyn AnyText,
    line: usize,
    tab_width: u8,
    indent: IndentSettings,
) -> Option<String> {
    let query = syntax.indents_query()?;
    let tree = syntax.tree()?;
    let shiftwidth = match indent {
        IndentSettings::Spaces(n) => usize::from(n),
        IndentSettings::Tabs => usize::from(tab_width),
    };
    let options = IndentOptions { shiftwidth, tabstop: usize::from(tab_width) };
    let lnum = i64::try_from(line).ok()? + 1;
    match get_indent(tree, query, text, lnum, options) {
        TreeIndent::Columns(width) => Some(render_indent(width, tab_width, indent)),
        TreeIndent::Auto => None,
    }
}
