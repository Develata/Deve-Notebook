//! The renderer side of ADR 0022 §6. Every range is in the unedited text.

use deve_render::{Document, Edit, Plan, Stale, SyntaxError, TextRevision};

fn document(source: &str) -> Document {
    Document::new(source.to_owned(), TextRevision(7)).unwrap()
}

fn apply(doc: &mut Document, plan: &Plan) {
    let edits = plan.edits(doc).unwrap();
    assert!(!edits.is_empty());
    assert!(edits.windows(2).all(|p| p[0].range.end <= p[1].range.start));
    for edit in &edits {
        assert_ne!(&doc.text()[edit.range.clone()], edit.text);
    }
    let from = doc.revision();
    doc.edit(from, TextRevision(from.0 + 1), &edits).unwrap();
}

#[test]
fn plans_belong_to_one_document_and_one_revision_even_when_empty() {
    let mut a = document("- [ ] a\n");
    let b = document(a.text());
    let empty = a.set_checked(2..5, false).unwrap();
    let change = a.set_checked(2..5, true).unwrap();
    assert_eq!(change.document(), a.id());
    assert_eq!(change.revision(), a.revision());
    assert_eq!(change.edits(&b), Err(Stale::Document));
    assert!(empty.edits(&a).unwrap().is_empty());
    apply(&mut a, &change);
    for plan in [change, empty] {
        assert_eq!(
            plan.edits(&a),
            Err(Stale::Revision {
                have: TextRevision(8)
            })
        );
        assert_eq!(plan.edits(&b), Err(Stale::Document));
    }
    let fresh = a.set_checked(2..5, false).unwrap();
    a.reset("- [x] a\n".to_owned(), TextRevision(9)).unwrap();
    assert_eq!(
        fresh.edits(&a),
        Err(Stale::Revision {
            have: TextRevision(9)
        })
    );
}

#[test]
fn set_checked_replaces_one_byte_and_preserves_every_other_character() {
    for (old, checked, new) in [(" ", true, "x"), ("x", false, " "), ("X", false, " ")] {
        let prefix = "\u{feff}---\r\ns: [x]\r...\n\n🙂 e\u{301}\0\r\n\r\n> * [";
        let suffix = "] task\t🙂 [x]\r\n";
        let source = format!("{prefix}{old}{suffix}");
        let mut doc = document(&source);
        let at = prefix.len();
        let marker = at - 1..at + 2;
        let same = doc.set_checked(marker.clone(), !checked).unwrap();
        assert!(same.edits(&doc).unwrap().is_empty());
        let plan = doc.set_checked(marker.clone(), checked).unwrap();
        assert!(plan.skipped().is_empty());
        assert_eq!(doc.text(), source);
        assert_eq!(
            plan.edits(&doc).unwrap(),
            [Edit {
                range: at..at + 1,
                text: new
            }]
        );
        apply(&mut doc, &plan);
        assert_eq!(doc.text(), format!("{prefix}{new}{suffix}"));
        assert!(
            doc.set_checked(marker, checked)
                .unwrap()
                .edits(&doc)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn only_the_exact_range_of_a_task_mark_is_a_target() {
    for source in [
        "[x] prose",
        "- [x]word",
        "- [xx] conflict",
        "- [ ] text [x] trailing",
        "    - [x] code",
        "~~~\n- [x] fenced\n~~~",
        "---\nx: [x]\n---\n",
        "<!-- - [x] hidden -->",
    ] {
        let left = source.rfind('[').unwrap();
        let end = left + source[left..].find(']').unwrap() + 1;
        let doc = document(source);
        assert_eq!(
            doc.set_checked(left..end, false).unwrap_err(),
            SyntaxError::NotTask,
            "{source:?}"
        );
    }
    let doc = document("- [x] 🙂");
    for bad in [0..3, 2..4, 3..4, 2..6] {
        assert_eq!(
            doc.set_checked(bad, false).unwrap_err(),
            SyntaxError::NotTask
        );
    }
    let two = 2;
    for bad in [3..two, 7..8, 0..usize::MAX] {
        assert_eq!(doc.set_checked(bad, false).unwrap_err(), SyntaxError::Range);
    }
}
