use crate::new;

#[tokio::test]
async fn picker() {
    let cx = new("").await;
    cx.with(|editor| {
        assert_eq!(editor.views().count(), 1);
        let current_buf = editor.buffer(zi::Active).id();

        editor.open_file_picker(".");
        assert_ne!(
            editor.buffer(zi::Active).id(),
            current_buf,
            "view should be focused on new buffer of picker"
        );

        editor.close_view(zi::Active);
        assert_eq!(
            editor.buffer(zi::Active).id(),
            current_buf,
            "view should be focused on original buffer after closing picker"
        );

        assert_eq!(editor.views().count(), 1, "the picker views should be gone");

        editor.open_file_picker(".");
        assert_eq!(
            editor.views().count(),
            4,
            "the file picker consists of 3 views (picker, results, and preview)"
        );

        editor.open_file_picker(".");
        assert_eq!(
            editor.views().count(),
            4,
            "opening another picker should not create new set of views"
        );
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn picker_input() {
    let cx = new("").await;
    cx.with(|editor| {
        editor.open_jump_list(zi::Active);
        editor.input("abc").unwrap();
        assert_eq!(editor.text(zi::Active), "abc");
        assert_eq!(editor.cursor(zi::Active), (0, 3));

        editor.input("<BS>").unwrap();
        assert_eq!(editor.text(zi::Active), "ab");
        assert_eq!(editor.cursor(zi::Active), (0, 2));
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn explorer_opened_behind_picker() {
    let cx = new("").await;
    cx.with(|editor| {
        let start_view = editor.view(zi::Active).id();
        editor.open_file_picker(".");
        let picker_buf = editor.buffer(zi::Active).id();

        editor.open_file_explorer_in(start_view, ".");
        assert_eq!(editor.buffer(zi::Active).id(), picker_buf, "the picker should keep focus");
        assert_eq!(editor.mode(), zi::Mode::Insert);
        assert_eq!(editor.buffer(start_view).file_type(), zi::filetype!(explorer));

        editor.input("<Esc>").unwrap();
        assert_eq!(editor.views().count(), 1, "the picker should close");
        assert_eq!(editor.view(zi::Active).id(), start_view);
        assert_eq!(editor.buffer(zi::Active).file_type(), zi::filetype!(explorer));
    })
    .await;
    cx.cleanup().await;
}

#[tokio::test]
async fn file_picker_frame() {
    let cx = zi_test::new("").with_size((50, 14)).await;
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
    cx.snapshot(expect_test::expect![[r#"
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
