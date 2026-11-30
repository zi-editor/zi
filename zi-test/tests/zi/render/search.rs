use expect_test::expect;

use crate::new;

#[tokio::test]
async fn search_match_across_lines() {
    let cx = new("abc\ndef").with_size((10, 5)).await;
    cx.with(|editor| {
        assert_eq!(editor.search(r"c\nd").count(), 1);
    })
    .await;

    cx.snapshot(expect![[r#"
        "   1 abc  "
        "   2 def  "
        "          "
        "buffer://s"
        "/c\nd|    "
    "#]])
        .await;

    cx.cleanup().await;
}
