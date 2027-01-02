use super::*;
use crate::new;

async fn new_() -> TestContext {
    let cx = new("").with_size((100, 8)).await;
    cx.with(|editor| {
        editor.settings().file_picker_split_ratio.write((0, 100));
        editor.open_file_picker("tests/zi/testdirs");
    })
    .await;
    cx
}

#[tokio::test]
async fn file_picker() {
    let cx = new_().await;

    cx.with(|editor| editor.input("bin").unwrap()).await;

    // Preview the binary file shouldn't break. Currently just renders an empty buffer.
    cx.snapshot(expect![[r#"
        "── files ─────────────────────────────────────────┬─────────────────────────────────────────────────"
        "❯ bin|                                            │                                                 "
        "  tests/zi/testdirs/binary.bin                    │                                                 "
        "                                                  │                                                 "
        "                                                  │                                                 "
        "                                                  │                                                 "
        "buffer://picker:1:3                                                                                 "
        "-- INSERT --                                                                                        "
    "#]])
        .await;

    cx.cleanup().await;
}

#[tokio::test]
async fn file_picker_relative_path_and_preview() {
    let cx = new("").with_size((50, 14)).await;
    let dir = cx.tempdir().unwrap();
    std::fs::write(dir.join("one.txt"), "first\nsecond\n").unwrap();
    cx.with(move |editor| {
        std::env::set_current_dir(dir).unwrap();
        editor.open_file_picker(".");
        editor.input("oe").unwrap();
    })
    .await;

    while !cx.with(|editor| editor.views().any(|v| editor.text(v.id()) == "first\nsecond\n")).await
    {
        cx.render().await;
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    cx.snapshot(expect![[r#"
        "   1                                              "
        "                                                  "
        "                                                  "
        "                                                  "
        "── files ────────────────┬────────────────────────"
        "❯ oe|                    │ first                  "
        "  one.txt                │ second                 "
        "                         │                        "
        "                         │                        "
        "                         │                        "
        "                         │                        "
        "                         │                        "
        "buffer://picker:1:2                               "
        "-- INSERT --                                      "
    "#]])
        .await;
    cx.cleanup().await;
}
