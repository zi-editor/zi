//! How zi indents a line it opens: vim's `autoindent`, then nvim-treesitter's `indentexpr` where
//! the language has an indent query.
//!
//! An editor opening a line first gives it [`autoindent`], then, if the buffer has an indent
//! query, reparses and asks [`query_indent`] for the line's indent. The query sees the line with
//! its autoindent, as nvim-treesitter does, so the two steps can't be one call.

mod get_indent;
#[cfg(test)]
mod grammar_tests;
mod query;

use tree_sitter::Tree;
use zi_text::{AnyText, TextSlice};

use self::get_indent::{IndentOptions, TreeIndent, get_indent};
pub use self::query::{IndentQuery, IndentQueryError};

/// How a buffer writes indents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentSettings {
    /// This many spaces a level.
    Spaces(u8),
    /// A tab a level.
    Tabs,
}

/// The indent vim's `autoindent` gives a line opened next to `reference`: as wide as
/// `reference`'s indent, with tabs to the next multiple of `tab_width`, and written with tabs or
/// spaces as `indent` says, whatever `reference`'s indent was written with.
pub fn autoindent<'a>(
    reference: &impl TextSlice<'a>,
    tab_width: u8,
    indent: IndentSettings,
) -> String {
    render_indent(indent_width(reference, tab_width), tab_width, indent)
}

/// The indent `query` gives line `line` (0-based) of `text`, as nvim-treesitter's `indentexpr`
/// does, where `tree` is `text`'s syntax tree. `None` where the query keeps the line's
/// `autoindent`.
pub fn query_indent(
    tree: &Tree,
    query: &IndentQuery,
    text: &dyn AnyText,
    line: usize,
    tab_width: u8,
    indent: IndentSettings,
) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use super::{IndentSettings, autoindent};

    #[test]
    fn autoindent_measures_tabs_and_renders_the_settings() {
        for (line, tab_width, indent, expected) in [
            ("\tx", 4, IndentSettings::Spaces(4), "    "),
            ("  \tx", 4, IndentSettings::Spaces(4), "    "),
            ("\t  x", 8, IndentSettings::Spaces(4), "          "),
            ("      x", 4, IndentSettings::Tabs, "\t  "),
            ("      x", 8, IndentSettings::Tabs, "      "),
            ("\t\tx", 4, IndentSettings::Tabs, "\t\t"),
            ("x", 4, IndentSettings::Tabs, ""),
        ] {
            assert_eq!(autoindent(&line, tab_width, indent), expected, "{line:?}");
        }
    }
}
