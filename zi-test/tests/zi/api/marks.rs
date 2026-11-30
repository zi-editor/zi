use std::ops::Range;

use zi::NamespaceId;

use crate::new;

fn check_marks_eq<'a>(
    marks: impl IntoIterator<Item = (NamespaceId, Range<usize>, &'a zi::Mark)>,
    expected: impl IntoIterator<Item = (NamespaceId, Range<usize>, zi::MarkId)>,
) {
    let marks =
        marks.into_iter().map(|(ns, range, mark)| (ns, range, mark.id())).collect::<Vec<_>>();
    let expected = expected.into_iter().collect::<Vec<_>>();
    assert_eq!(marks, expected);
}

#[tokio::test]
async fn marks() {
    let cx = new("abc\ndef\n").await;

    cx.with(|editor| {
        let ns = editor.default_namespace();
        let a = editor.create_mark(zi::Active, ns, zi::Mark::builder(2)).unwrap();
        check_marks_eq(editor.marks(zi::Active, ..), [(ns, 2..2, a)]);

        let b = editor.create_mark(zi::Active, ns, zi::Mark::builder(4)).unwrap();
        check_marks_eq(editor.marks(zi::Active, ..), [(ns, 2..2, a), (ns, 4..4, b)]);

        editor.edit(zi::Active, &zi::deltas![0..1 => ""]).unwrap();
        check_marks_eq(editor.marks(zi::Active, ..), [(ns, 1..1, a), (ns, 3..3, b)]);
    })
    .await;

    cx.cleanup().await;
}

#[tokio::test]
async fn create_and_delete_mark_many_times() {
    let cx = new("abc\ndef\n").await;

    cx.with(|editor| {
        let ns = editor.default_namespace();
        for _ in 0..3000 {
            let id = editor.create_mark(zi::Active, ns, zi::Mark::builder(2)).unwrap();
            check_marks_eq(editor.marks(zi::Active, ..), [(ns, 2..2, id)]);
            editor.delete_mark(zi::Active, ns, id);
            check_marks_eq(editor.marks(zi::Active, ..), []);
        }
    })
    .await;

    cx.cleanup().await;
}

#[tokio::test]
async fn create_mark_out_of_bounds() {
    let cx = new("abc").await;

    cx.with(|editor| {
        let ns = editor.default_namespace();
        let a = editor.create_mark(zi::Active, ns, zi::Mark::builder(1)).unwrap();
        assert_eq!(
            editor.create_mark(zi::Active, ns, zi::Mark::builder(1).width(5)),
            Err(zi::MarkInsertError::OutOfBounds { at: 1, width: 5, len: 4 })
        );
        assert_eq!(
            editor.create_mark(zi::Active, ns, zi::Mark::builder(usize::MAX).width(1)),
            Err(zi::MarkInsertError::OutOfBounds { at: usize::MAX, width: 1, len: 4 })
        );
        check_marks_eq(editor.marks(zi::Active, ..), [(ns, 1..1, a)]);
    })
    .await;

    cx.cleanup().await;
}
