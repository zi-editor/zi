use zi::buffer::IndentSettings;

use crate::new;

/// Opens a file with extension `ext` holding `line`, opens a new line with `keys` (`A<CR>` or `O`)
/// and checks the new line's indent. The expected lines are what nvim gives with `autoindent`,
/// `expandtab` for `Spaces` and `noexpandtab` for `Tabs`, and `shiftwidth` the same as the indent
/// width; with `smartindent` too for filetypes where braces open blocks.
async fn check(
    ext: &str,
    keys: &str,
    tab_width: u8,
    indent: IndentSettings,
    cases: &[(&'static str, &'static str)],
) {
    for &(line, expected) in cases {
        let cx = new("").await;
        let file = tempfile::Builder::new().suffix(&format!(".{ext}")).tempfile().unwrap();
        std::fs::write(file.path(), line).unwrap();
        let buf = cx.open(file.path(), zi::OpenFlags::empty()).await.unwrap();
        let keys = format!("{keys}y<ESC>");
        cx.with(move |editor| {
            let settings = editor.buffer(buf).settings();
            settings.tab_width.write(tab_width);
            settings.indent.write(indent);
            editor.input(keys.as_str()).unwrap();
            assert_eq!(editor.cursor_line(), expected, "{line:?}");
        })
        .await;
        cx.cleanup().await;
    }
}

#[tokio::test]
async fn newline_indent_with_spaces() {
    check(
        "rs",
        "A<CR>",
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
        "rs",
        "A<CR>",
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
        "rs",
        "A<CR>",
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
        "rs",
        "A<CR>",
        8,
        IndentSettings::Tabs,
        &[("\tfn f() {", "\t\ty"), ("  x {", "\t  y"), ("      x {", "\t      y")],
    )
    .await;
}

#[tokio::test]
async fn open_above_indent_with_spaces() {
    check(
        "rs",
        "O",
        4,
        IndentSettings::Spaces(4),
        &[
            ("\tfn f() {", "    y"),
            ("\tx", "    y"),
            ("  \tx", "    y"),
            ("\t  x", "      y"),
            ("  x {", "  y"),
            ("\t}", "        y"),
            ("  }", "      y"),
            ("\t} else {", "        y"),
        ],
    )
    .await;

    check(
        "rs",
        "O",
        8,
        IndentSettings::Spaces(4),
        &[
            ("\tfn f() {", "        y"),
            ("\tx", "        y"),
            ("  \tx", "        y"),
            ("\t  x", "          y"),
            ("  x {", "  y"),
            ("\t}", "            y"),
            ("  }", "      y"),
        ],
    )
    .await;
}

#[tokio::test]
async fn open_above_indent_with_tabs() {
    check(
        "rs",
        "O",
        4,
        IndentSettings::Tabs,
        &[
            ("\tfn f() {", "\ty"),
            ("\tx", "\ty"),
            ("  \tx", "\ty"),
            ("\t  x", "\t  y"),
            ("  x {", "  y"),
            ("      x {", "\t  y"),
            ("\t}", "\t\ty"),
            ("  }", "\t  y"),
        ],
    )
    .await;

    check(
        "rs",
        "O",
        8,
        IndentSettings::Tabs,
        &[
            ("\tfn f() {", "\ty"),
            ("  x {", "  y"),
            ("      x {", "      y"),
            ("\t}", "\t\ty"),
            ("  }", "\t  y"),
        ],
    )
    .await;
}

#[tokio::test]
async fn braces_do_not_indent_outside_brace_languages() {
    for ext in ["md", "py", "txt"] {
        let cases = [("  x {", "  y"), ("  }", "  y"), ("\tx {", "    y")];
        check(ext, "A<CR>", 4, IndentSettings::Spaces(4), &cases).await;
        check(ext, "O", 4, IndentSettings::Spaces(4), &cases).await;
    }
}
