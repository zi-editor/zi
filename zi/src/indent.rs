use zi_text::TextSlice;

use crate::buffer::IndentSettings;

/// The indent of a new line opened below `prev`, as vim's `autoindent` and `smartindent` make it.
/// It is as wide as `prev`'s indent, one level wider if `prev` ends with `{`, and written with
/// tabs or spaces as `indent` says, whatever `prev`'s indent was written with.
pub(crate) fn newline_indent<'a>(
    prev: &impl TextSlice<'a>,
    tab_width: u8,
    indent: IndentSettings,
) -> String {
    let tab_width = usize::from(tab_width.max(1));
    let mut width =
        prev.chars().take_while(|c| c.is_whitespace() && *c != '\n').fold(0, |width, c| match c {
            '\t' => width + tab_width - width % tab_width,
            _ => width + 1,
        });

    if prev.chars().next_back() == Some('{') {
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
