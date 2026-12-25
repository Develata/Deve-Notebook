//! `Document` as a host uses it.

use deve_render::{Document, DocumentError, Edit, TextRevision};

fn new(text: &str) -> Document {
    Document::new(text.to_owned(), TextRevision(5)).unwrap()
}

fn edits(document: &mut Document, edits: &[(usize, usize, &str)]) -> Result<(), DocumentError> {
    let list: Vec<_> = edits
        .iter()
        .map(|(start, end, text)| Edit {
            range: *start..*end,
            text,
        })
        .collect();
    let from = document.revision();
    document.edit(from, TextRevision(from.0 + 1), &list)
}

#[test]
fn edits_refer_to_the_text_before_the_change() {
    let mut document = new("abcdef");
    edits(
        &mut document,
        &[
            (0, 1, "A"),
            (2, 2, "1"),
            (2, 2, "2"),
            (2, 4, ""),
            (6, 6, "!"),
        ],
    )
    .unwrap();
    assert_eq!(document.text(), "Ab12ef!");
    assert_eq!(document.revision(), TextRevision(6));
}

#[test]
fn a_refused_edit_changes_nothing() {
    let text = "# aé\n";
    let bad = |index| Err(DocumentError::Range { index });
    for (list, error) in [
        (&[(7, 7, "x")][..], bad(0)),
        (&[(3, 4, "x")], bad(0)),
        (&[(4, 5, "x")], bad(0)),
        (&[(0, 1, "x"), (0, 2, "y")], bad(1)),
        (&[(2, 3, "x"), (0, 1, "y")], bad(1)),
    ] {
        let mut document = new(text);
        assert_eq!(edits(&mut document, list), error, "{list:?}");
        assert_eq!(
            (document.text(), document.revision()),
            (text, TextRevision(5))
        );
        assert_eq!(document.outline().count(), 1);
    }
    #[expect(clippy::reversed_empty_ranges, reason = "that is the case")]
    let edit = Edit {
        range: 3..2,
        text: "",
    };
    let mut document = new(text);
    assert_eq!(
        document.edit(TextRevision(5), TextRevision(6), &[edit]),
        bad(0)
    );
}

#[test]
fn revisions_only_grow() {
    let mut document = new("a");
    let wrong = |given| {
        Err(DocumentError::Revision {
            have: TextRevision(5),
            given: TextRevision(given),
        })
    };
    assert_eq!(
        document.edit(TextRevision(4), TextRevision(6), &[]),
        wrong(4)
    );
    assert_eq!(
        document.edit(TextRevision(5), TextRevision(5), &[]),
        wrong(5)
    );
    assert_eq!(document.reset("b".into(), TextRevision(5)), wrong(5));
    assert_eq!(document.text(), "a");
    document
        .edit(TextRevision(5), TextRevision(9), &[])
        .unwrap();
    document.reset("b".into(), TextRevision(10)).unwrap();
    assert_eq!(
        (document.text(), document.revision()),
        ("b", TextRevision(10))
    );
}

#[test]
fn the_outline_has_what_the_headings_display() {
    let text =
        "---\n# no\n---\n# A *b* `c` $x$ &amp; [l](u)\n\n> two\n> lines\n> ---\n\n    # code\n";
    let mut document = new(text);
    let outline: Vec<_> = document
        .outline()
        .map(|h| (h.level, h.title, &text[h.range]))
        .collect();
    assert_eq!(
        outline,
        [
            (
                1,
                "A b c $x$ & l".to_owned(),
                "# A *b* `c` $x$ &amp; [l](u)\n"
            ),
            (2, "two lines".to_owned(), "> two\n> lines\n> ---\n"),
        ]
    );
    let at = text.find("# A").unwrap();
    edits(&mut document, &[(at, at, "#")]).unwrap();
    assert_eq!(document.outline().next().unwrap().level, 2);
}

#[test]
fn a_document_can_move_to_another_thread() {
    fn sendable<T: Send>() {}
    sendable::<Document>();
}
