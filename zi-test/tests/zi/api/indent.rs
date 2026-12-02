use zi::buffer::IndentSettings;

use crate::new;

/// Opens a file with extension `ext` holding `text`, with the syntax from the bundled grammars,
/// opens a new line with `keys` (`A<CR>`, `O`, ...) and checks the new line's indent. The
/// expected lines are what nvim gives with `expandtab` for `Spaces` and `noexpandtab` for `Tabs`,
/// `tabstop` the tab width and `shiftwidth` the indent width, and for languages with an indent
/// query, nvim-treesitter's `indentexpr` with the same grammar and query.
async fn check(
    ext: &str,
    keys: &str,
    tab_width: u8,
    indent: IndentSettings,
    cases: &[(&'static str, &'static str)],
) {
    for &(text, expected) in cases {
        let cx = new("").with_syntax().await;
        let file = tempfile::Builder::new().suffix(&format!(".{ext}")).tempfile().unwrap();
        std::fs::write(file.path(), text).unwrap();
        let buf = cx.open(file.path(), zi::OpenFlags::empty()).await.unwrap();
        let keys = format!("{keys}y<ESC>");
        cx.with(move |editor| {
            let settings = editor.buffer(buf).settings();
            settings.tab_width.write(tab_width);
            settings.indent.write(indent);
            editor.input(keys.as_str()).unwrap();
            assert_eq!(editor.cursor_line(), expected, "{text:?}");
        })
        .await;
        cx.cleanup().await;
    }
}

/// Without an indent query, a new line gets its reference line's indent, as with vim's
/// `autoindent`, written with tabs or spaces as the buffer's settings say.
#[tokio::test]
async fn newline_autoindent_with_spaces() {
    check(
        "txt",
        "A<CR>",
        4,
        IndentSettings::Spaces(4),
        &[
            ("\tfn f() {", "    y"),
            ("\tx", "    y"),
            ("  \tx", "    y"),
            ("\t  x", "      y"),
            ("  x {", "  y"),
        ],
    )
    .await;

    check(
        "txt",
        "A<CR>",
        8,
        IndentSettings::Spaces(4),
        &[
            ("\tfn f() {", "        y"),
            ("\tx", "        y"),
            ("  \tx", "        y"),
            ("\t  x", "          y"),
            ("  x {", "  y"),
        ],
    )
    .await;
}

#[tokio::test]
async fn newline_autoindent_with_tabs() {
    check(
        "txt",
        "A<CR>",
        4,
        IndentSettings::Tabs,
        &[
            ("\tfn f() {", "\ty"),
            ("\tx", "\ty"),
            ("  \tx", "\ty"),
            ("\t  x", "\t  y"),
            ("  x {", "  y"),
            ("      x {", "\t  y"),
        ],
    )
    .await;

    check(
        "txt",
        "A<CR>",
        8,
        IndentSettings::Tabs,
        &[("\tfn f() {", "\ty"), ("  x {", "  y"), ("      x {", "      y")],
    )
    .await;
}

#[tokio::test]
async fn open_above_autoindent() {
    check(
        "txt",
        "O",
        4,
        IndentSettings::Spaces(4),
        &[("\tx", "    y"), ("\t  x", "      y"), ("\t}", "    y"), ("  }", "  y")],
    )
    .await;

    check(
        "txt",
        "O",
        4,
        IndentSettings::Tabs,
        &[("\tx", "\ty"), ("\t  x", "\t  y"), ("      x {", "\t  y"), ("  }", "  y")],
    )
    .await;
}

#[tokio::test]
async fn newline_tree_sitter_indent_with_spaces() {
    let cases = [
        ("fn f() {\n}", "    y"),
        ("\tfn f() {\n\t}", "        y"),
        ("  fn f() {\n  }", "      y"),
    ];
    check("rs", "A<CR>", 4, IndentSettings::Spaces(4), &cases).await;

    let cases = [
        ("fn f() {\n}", "    y"),
        ("\tfn f() {\n\t}", "            y"),
        ("  fn f() {\n  }", "      y"),
    ];
    check("rs", "A<CR>", 8, IndentSettings::Spaces(4), &cases).await;
}

#[tokio::test]
async fn newline_tree_sitter_indent_with_tabs() {
    let cases =
        [("fn f() {\n}", "\ty"), ("\tfn f() {\n\t}", "\t\ty"), ("  fn f() {\n  }", "\t  y")];
    check("rs", "A<CR>", 4, IndentSettings::Tabs, &cases).await;
    check("rs", "A<CR>", 8, IndentSettings::Tabs, &cases).await;
}

#[tokio::test]
async fn open_above_tree_sitter_indent() {
    let cases = [
        ("fn f() {\n}", "    y"),
        ("\tfn f() {\n\t}", "        y"),
        ("fn f() {\n    if x {\n    }\n}", "        y"),
    ];
    check("rs", "jO", 4, IndentSettings::Spaces(4), &cases[..2]).await;
    check("rs", "2jO", 4, IndentSettings::Spaces(4), &cases[2..]).await;

    let cases = [
        ("fn f() {\n}", "\ty"),
        ("\tfn f() {\n\t}", "\t\ty"),
        ("fn f() {\n    if x {\n    }\n}", "\t\ty"),
    ];
    check("rs", "jO", 8, IndentSettings::Tabs, &cases[..2]).await;
    check("rs", "2jO", 8, IndentSettings::Tabs, &cases[2..]).await;
}

/// A line opened in a single-line Rust file has no tree-sitter indent: nvim-treesitter keeps the
/// `autoindent` below the line, and gives no indent above it.
#[tokio::test]
async fn tree_sitter_indent_of_a_single_line() {
    let cases = [("\tfn f() {", "    y"), ("\t  x", "      y"), ("  x {", "  y")];
    check("rs", "A<CR>", 4, IndentSettings::Spaces(4), &cases).await;
    let cases = [("\tfn f() {", "y"), ("\t}", "y"), ("  x {", "y")];
    check("rs", "O", 4, IndentSettings::Spaces(4), &cases).await;
}

/// Languages without an indent query (C# has no `indents.scm` in nvim-treesitter) and plain text
/// keep the reference line's indent, braces or not.
#[tokio::test]
async fn braces_do_not_indent_without_an_indent_query() {
    for ext in ["cs", "txt"] {
        let cases = [("  x {", "  y"), ("  }", "  y"), ("\tx {", "    y")];
        check(ext, "A<CR>", 4, IndentSettings::Spaces(4), &cases).await;
        check(ext, "O", 4, IndentSettings::Spaces(4), &cases).await;
    }
}
