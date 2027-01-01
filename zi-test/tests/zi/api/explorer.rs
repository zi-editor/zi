use std::fs;
use std::path::Path;

use zi::{Active, Editor};
use zi_test::TestContext;

use crate::new;

/// Wait for the editor to be in some state, as listing a directory and opening a file finish later.
async fn until(cx: &TestContext, f: impl Fn(&mut Editor) -> bool + Copy + Send + 'static) {
    while !cx.with(f).await {
        cx.render().await;
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
}

async fn press_until_line(cx: &TestContext, keys: &'static str, line: &'static str) {
    cx.with(move |editor| editor.input(keys).unwrap()).await;
    until(cx, move |editor| editor.cursor_line().trim_end() == line).await;
}

async fn open(cx: &TestContext, path: impl AsRef<Path>) {
    cx.open(path.as_ref(), zi::OpenFlags::empty()).await.unwrap();
}

fn create(dir: &Path, files: &[&str]) {
    fs::create_dir_all(dir).unwrap();
    for file in files {
        fs::write(dir.join(file), format!("in {file}\n")).unwrap();
    }
}

fn select(editor: &mut Editor, entry: &str) {
    let line = editor.text(Active).to_string().lines().position(|l| l == entry).unwrap();
    editor.set_cursor(Active, (line, 0));
}

#[tokio::test]
async fn explorer_remembers_the_cursor_in_each_directory() {
    let cx = new("").await;
    let dir = cx.tempdir().unwrap();
    let (a, b) = (dir.join("a"), dir.join("b"));
    create(&a, &["1", "2", "3"]);
    create(&b, &["4", "5", "6"]);

    open(&cx, a.join("1")).await;
    press_until_line(&cx, "-", "../").await;
    cx.with(|editor| select(editor, "3")).await;
    press_until_line(&cx, "<CR>", "in 3").await;

    open(&cx, b.join("4")).await;
    press_until_line(&cx, "-", "../").await;
    cx.with(|editor| select(editor, "5")).await;

    // Leaving without opening the entry remembers it too.
    open(&cx, a.join("1")).await;
    press_until_line(&cx, "-", "3").await;
    open(&cx, b.join("6")).await;
    press_until_line(&cx, "-", "5").await;

    press_until_line(&cx, "-", "../").await;
    cx.with(|editor| select(editor, "b/")).await;
    press_until_line(&cx, "<CR>", "5").await;
    press_until_line(&cx, "-", "b/").await;

    let explorers = cx
        .with(|editor| {
            editor.buffers().filter(|b| b.file_type() == zi::filetype!(explorer)).count()
        })
        .await;
    assert_eq!(explorers, 3, "a directory has one explorer");
    cx.cleanup().await;
}

#[tokio::test]
async fn explorer_follows_the_entry_when_the_directory_changes() {
    let cx = new("").await;
    let dir = cx.tempdir().unwrap();
    create(&dir, &["b", "c", "d"]);

    open(&cx, dir.join("b")).await;
    press_until_line(&cx, "-", "../").await;
    cx.with(|editor| select(editor, "c")).await;
    press_until_line(&cx, "<CR>", "in c").await;

    create(&dir, &["a"]);
    cx.with(|editor| editor.input("-").unwrap()).await;
    until(&cx, |editor| editor.text(Active) == "../\n./\na\nb\nc\nd\n").await;
    assert_eq!(cx.with(|editor| editor.cursor_line()).await.trim_end(), "c");

    open(&cx, dir.join("b")).await;
    for file in ["b", "c", "d"] {
        fs::remove_file(dir.join(file)).unwrap();
    }
    cx.with(|editor| editor.input("-").unwrap()).await;
    until(&cx, |editor| editor.text(Active) == "../\n./\na\n").await;
    assert_eq!(cx.with(|editor| editor.cursor_line()).await.trim_end(), "a");
    cx.render().await;
    cx.cleanup().await;
}

#[tokio::test]
async fn explorer_lists_more_entries_than_fit() {
    let cx = new("").await;
    let dir = cx.tempdir().unwrap();
    let files = (10..60).map(|i| i.to_string()).collect::<Vec<_>>();
    create(&dir, &files.iter().map(String::as_str).collect::<Vec<_>>());

    open(&cx, dir.join("10")).await;
    press_until_line(&cx, "-", "../").await;
    press_until_line(&cx, "G", "59").await;
    press_until_line(&cx, "<CR>", "in 59").await;
    press_until_line(&cx, "-", "59").await;
    cx.cleanup().await;
}

#[tokio::test]
async fn parent_entry_opens_the_parent_of_the_explored_directory() {
    let cx = new("").await;
    let dir = cx.tempdir().unwrap();
    create(&dir.join("sub"), &["1"]);

    open(&cx, dir.join("sub/1")).await;
    press_until_line(&cx, "-", "../").await;
    cx.with(|editor| editor.input("<CR>").unwrap()).await;
    until(&cx, move |editor| editor.text(Active) == "../\n./\nsub/\n").await;
    cx.cleanup().await;
}
