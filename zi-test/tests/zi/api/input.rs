use zi::input::Event;
use zi::{Active, Mode};

use crate::new;

fn paste(editor: &mut zi::Editor, text: &str) {
    editor.handle_input(Event::Paste(text.into()));
}

#[track_caller]
fn assert_text(editor: &zi::Editor, expected: &str) {
    assert_eq!(editor.text(Active).to_string(), expected);
}

#[tokio::test]
async fn bracketed_paste_is_literal_and_repeatable() {
    let cx = new("").await;
    cx.with(|editor| {
        editor.input("if").unwrap();
        paste(editor, "d{\r\n\tλ:quit\r\nx");
        assert_text(editor, "fd{\n\tλ:quit\nx\n");
        assert_eq!(editor.cursor(Active), (2, 1));
        assert_eq!(editor.mode(), Mode::Insert);

        editor.input("<Esc>u").unwrap();
        assert!(editor.text(Active).is_empty());
        editor.input(".").unwrap();
        assert_text(editor, "fd{\n\tλ:quit\nx\n");
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn bracketed_paste_preserves_trailing_whitespace_after_escape() {
    let cx = new("seed").await;
    cx.with(|editor| {
        editor.input("A").unwrap();
        paste(editor, "end  \n\t ");
        editor.input("<Esc>").unwrap();
        assert_text(editor, "seedend  \n\t \n");
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn bracketed_paste_repeats_with_a_counted_insert() {
    let cx = new("").await;
    cx.with(|editor| {
        editor.input("2i").unwrap();
        paste(editor, "x  ");
        editor.input("<Esc>").unwrap();
        assert_text(editor, "x  x  \n");
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn bracketed_paste_in_normal_mode_goes_after_the_cursor() {
    let cx = new("abc").await;
    cx.with(|editor| {
        editor.set_cursor(Active, (0, 1));
        paste(editor, "XY");
        assert_text(editor, "abXYc\n");
        assert_eq!(editor.cursor(Active), (0, 3));
        assert_eq!(editor.mode(), Mode::Normal);

        editor.input(".").unwrap();
        assert_text(editor, "abXYXYc\n");
        assert_eq!(editor.cursor(Active), (0, 5));

        editor.input("uu").unwrap();
        assert_text(editor, "abc\n");
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn bracketed_paste_in_normal_mode_on_an_empty_line() {
    let cx = new("").await;
    cx.with(|editor| {
        paste(editor, "XY");
        assert_text(editor, "XY\n");
        assert_eq!(editor.cursor(Active), (0, 1));
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn bracketed_paste_in_normal_mode_across_lines() {
    let cx = new("abc").await;
    cx.with(|editor| {
        editor.set_cursor(Active, (0, 1));
        paste(editor, "X\nY");
        assert_text(editor, "abX\nYc\n");
        assert_eq!(editor.cursor(Active), (1, 0));
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn bracketed_paste_replaces_a_visual_selection() {
    let cx = new("abcdef").await;
    cx.with(|editor| {
        editor.set_cursor(Active, (0, 1));
        editor.input("vl").unwrap();
        paste(editor, "XY");
        assert_text(editor, "aXYdef\n");
        assert_eq!(editor.cursor(Active), (0, 2));
        assert_eq!(editor.mode(), Mode::Normal);
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn bracketed_paste_replaces_a_visual_block() {
    let cx = new("abcd\nefgh").await;
    cx.with(|editor| {
        editor.set_cursor(Active, (0, 1));
        editor.input("<C-v>jl").unwrap();
        paste(editor, "XY");
        assert_text(editor, "aXYd\neh\n");
        assert_eq!(editor.cursor(Active), (0, 2));
        assert_eq!(editor.mode(), Mode::Normal);
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn bracketed_paste_replaces_a_visual_line() {
    let cx = new("first\nsecond\nthird").await;
    cx.with(|editor| {
        editor.set_cursor(Active, (1, 0));
        editor.input("V").unwrap();
        paste(editor, "replacement");
        assert_text(editor, "first\nreplacement\nthird\n");
        assert_eq!(editor.mode(), Mode::Normal);
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn bracketed_paste_into_the_command_line_joins_lines() {
    let cx = new("").await;
    cx.with(|editor| {
        editor.input(":").unwrap();
        paste(editor, "echo\na");
        assert_eq!(editor.command_buffer(), Some(":echo a"));
        assert_eq!(editor.mode(), Mode::Command);
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn escape_clears_untouched_autoindent() {
    let cx = new("    x").await;
    cx.with(|editor| {
        editor.input("A<CR>").unwrap();
        assert_eq!(editor.cursor_line(), "    ");
        editor.input("<Esc>").unwrap();
        assert_text(editor, "    x\n\n");
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn escape_clears_untouched_autoindent_after_leaving_its_line() {
    let cx = new("    x").await;
    cx.with(|editor| {
        editor.input("A<CR>").unwrap();
        editor.set_cursor(Active, (0, 0));
        editor.input("<Esc>").unwrap();
        assert_text(editor, "    x\n\n");
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn escape_keeps_autoindent_before_text() {
    let cx = new("    xfoo").await;
    cx.with(|editor| {
        editor.set_cursor(Active, (0, 5));
        editor.input("i<CR>").unwrap();
        assert_eq!(editor.cursor_line(), "    foo");
        editor.input("<Esc>").unwrap();
        assert_text(editor, "    x\n    foo\n");
    })
    .await;
    cx.cleanup().await;
}
