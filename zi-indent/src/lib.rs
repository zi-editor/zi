//! How zi indents a line it opens: vim's `autoindent`, then nvim-treesitter's `indentexpr` where
//! the language has an indent query.
//!
//! An editor opening a line calls [`indent_new_line`] once the new line is in the text and the
//! syntax tree, and makes the edits it asks for through [`IndentTarget`].

mod get_indent;
#[cfg(test)]
mod grammar_tests;
mod query;

use tree_sitter::Tree;
use zi_text::{AnyText, Text, TextSlice};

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

/// How a buffer measures and writes indents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndentStyle {
    /// The width of a tab, vim's `tabstop`.
    pub tab_width: u8,
    pub indent: IndentSettings,
}

impl IndentStyle {
    /// The width of an indent level, vim's `shiftwidth()`.
    fn shiftwidth(self) -> usize {
        match self.indent {
            IndentSettings::Spaces(n) => usize::from(n),
            IndentSettings::Tabs => usize::from(self.tab_width),
        }
    }
}

/// Which side of its reference line a new line was opened on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Open {
    /// `<CR>` and `o`: the reference line is the one above.
    Below,
    /// `O`: the reference line is the one below.
    Above,
}

/// A buffer whose new line [`indent_new_line`] indents.
pub trait IndentTarget {
    type Error;

    fn text(&self) -> &dyn AnyText;

    /// The syntax tree of the text as it is now, and the language's indent query.
    fn syntax(&self) -> Option<(&Tree, &IndentQuery)>;

    /// Replace `line`'s indent with `indent`, and update the syntax tree.
    fn set_indent(&mut self, line: usize, indent: &str) -> Result<(), Self::Error>;
}

/// Indent `line` (0-based), a line just opened `from` its reference line, as vim does with
/// `autoindent` and nvim-treesitter's `indentexpr`, writing the indent as `style` says.
///
/// The line first gets the reference line's indent, as `autoindent` copies it. Then, if the
/// target has an indent query that answers for the line, it gets the query's indent instead.
/// The query runs on the text and tree with the autoindent in place, as in nvim, and can give a
/// different answer without it. For example, in Go indented with tabs (shown as four spaces),
/// `o` on `g()` in
///
/// ```text
/// func f(x int) {
///     switch x {
///     case 0:
///         g()
///     }
/// }
/// ```
///
/// gives one tab, as in nvim, with the line's `\t\t` autoindent in place, and two tabs without
/// it.
pub fn indent_new_line<T: IndentTarget>(
    target: &mut T,
    line: usize,
    from: Open,
    style: IndentStyle,
) -> Result<(), T::Error> {
    let reference = match from {
        Open::Below => line.checked_sub(1),
        Open::Above => line.checked_add(1),
    };
    let autoindent = reference
        .and_then(|reference| target.text().line(reference))
        .map_or_else(String::new, |reference| copy_indent(&reference, style));
    target.set_indent(line, &autoindent)?;

    let indent = target
        .syntax()
        .and_then(|(tree, query)| query_indent(tree, query, target.text(), line, style));
    match indent {
        Some(indent) => target.set_indent(line, &indent),
        None => Ok(()),
    }
}

/// The indent vim's `autoindent` gives a line opened next to `reference`: as wide as
/// `reference`'s indent, and written as `style` says, whatever `reference`'s indent was written
/// with.
fn copy_indent<'a>(reference: &impl TextSlice<'a>, style: IndentStyle) -> String {
    render_indent(indent_width(reference, style.tab_width), style)
}

/// The indent `query` gives line `line` of `text`, or `None` where it keeps the `autoindent`.
fn query_indent(
    tree: &Tree,
    query: &IndentQuery,
    text: &dyn AnyText,
    line: usize,
    style: IndentStyle,
) -> Option<String> {
    let options =
        IndentOptions { shiftwidth: style.shiftwidth(), tabstop: usize::from(style.tab_width) };
    let lnum = i64::try_from(line).ok()? + 1;
    match get_indent(tree, query, text, lnum, options) {
        TreeIndent::Columns(width) => Some(render_indent(width, style)),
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

/// An indent `width` columns wide, written with tabs or spaces as `style` says.
fn render_indent(width: usize, style: IndentStyle) -> String {
    let tab_width = usize::from(style.tab_width.max(1));
    match style.indent {
        IndentSettings::Spaces(_) => " ".repeat(width),
        IndentSettings::Tabs => {
            let (tabs, spaces) = (width / tab_width, width % tab_width);
            format!("{}{}", "\t".repeat(tabs), " ".repeat(spaces))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{IndentSettings, IndentStyle, copy_indent};

    #[test]
    fn copy_indent_measures_tabs_and_renders_the_settings() {
        for (line, tab_width, indent, expected) in [
            ("\tx", 4, IndentSettings::Spaces(4), "    "),
            ("  \tx", 4, IndentSettings::Spaces(4), "    "),
            ("\t  x", 8, IndentSettings::Spaces(4), "          "),
            ("      x", 4, IndentSettings::Tabs, "\t  "),
            ("      x", 8, IndentSettings::Tabs, "      "),
            ("\t\tx", 4, IndentSettings::Tabs, "\t\t"),
            ("x", 4, IndentSettings::Tabs, ""),
        ] {
            let style = IndentStyle { tab_width, indent };
            assert_eq!(copy_indent(&line, style), expected, "{line:?}");
        }
    }
}
