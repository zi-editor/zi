use zi::buffer::IndentSettings;

use crate::new;

/// Opens a line below `line` with `A<CR>` and checks the new line's indent. The expected lines are
/// what nvim gives with `autoindent` and `smartindent`, `expandtab` for `Spaces` and
/// `noexpandtab` for `Tabs`, and `shiftwidth` the same as the indent width.
async fn check(tab_width: u8, indent: IndentSettings, cases: &[(&'static str, &'static str)]) {
    for &(line, expected) in cases {
        let cx = new(line).await;
        cx.with(move |editor| {
            let settings = editor.buffer(zi::Active).settings();
            settings.tab_width.write(tab_width);
            settings.indent.write(indent);
            editor.input("A<CR>y<ESC>").unwrap();
            assert_eq!(editor.cursor_line(), expected, "{line:?}");
        })
        .await;
        cx.cleanup().await;
    }
}

#[tokio::test]
async fn newline_indent_with_spaces() {
    check(
        4,
        IndentSettings::Spaces(4),
        &[
            ("\tfn f() {", "        y"),
            ("\tx", "    y"),
            ("  \tx", "    y"),
            ("\t  x", "      y"),
            ("  x {", "      y"),
        ],
    )
    .await;

    check(
        8,
        IndentSettings::Spaces(4),
        &[
            ("\tfn f() {", "            y"),
            ("\tx", "        y"),
            ("  \tx", "        y"),
            ("\t  x", "          y"),
            ("  x {", "      y"),
        ],
    )
    .await;
}

#[tokio::test]
async fn newline_indent_with_tabs() {
    check(
        4,
        IndentSettings::Tabs,
        &[
            ("\tfn f() {", "\t\ty"),
            ("\tx", "\ty"),
            ("  \tx", "\ty"),
            ("\t  x", "\t  y"),
            ("  x {", "\t  y"),
        ],
    )
    .await;

    check(
        8,
        IndentSettings::Tabs,
        &[("\tfn f() {", "\t\ty"), ("  x {", "\t  y"), ("      x {", "\t      y")],
    )
    .await;
}
