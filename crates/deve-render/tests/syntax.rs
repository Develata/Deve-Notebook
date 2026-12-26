//! The renderer side of ADR 0022 §6. Every range is in the unedited text.

use deve_render::{Document, Edit, ListAction, Plan, Stale, SyntaxError, TextRevision};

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

#[test]
fn rich_003_continue_then_clear_the_empty_marker() {
    for (prefix, sep) in [
        ("", "\n"),
        ("# intro\n", "\n"),
        ("🙂\r\n\r\n", "\r\n"),
        ("a\r\r", "\r"),
    ] {
        let mut doc = document(&format!("{prefix}- [ ] "));
        let gap = doc.text().len();
        let next = doc.list_enter(gap, ListAction::Continue).unwrap();
        assert_eq!(
            next.edits(&doc).unwrap(),
            [Edit {
                range: gap..gap,
                text: &format!("{sep}- [ ] ")
            }]
        );
        apply(&mut doc, &next);
        assert_eq!(doc.text(), format!("{prefix}- [ ] {sep}- [ ] "));
        let end = doc.text().len();
        let leave = doc.list_enter(end, ListAction::Exit).unwrap();
        assert_eq!(
            leave.edits(&doc).unwrap(),
            [Edit {
                range: end - 6..end,
                text: ""
            }]
        );
        apply(&mut doc, &leave);
        assert_eq!(doc.text(), format!("{prefix}- [ ] {sep}"));
        assert!(
            doc.list_enter(doc.text().len(), ListAction::Exit)
                .unwrap()
                .edits(&doc)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn structural_enter_counts_on_and_keeps_the_other_bytes() {
    for (left, right, inserted) in [
        ("+ one", "🙂\rnext", "\r+ "),
        ("* [X] a", "bc", "\n* [ ] "),
        // The next number, whatever stands below.
        ("1. a", "", "\n2. "),
        ("1. a\n1. b", "\n1. c", "\n2. "),
        ("007)  a", "b\r\n008)  c", "\r\n008)  "),
        ("- a\n\n  9. [x] b", "\n  10. c", "\n  10. [ ] "),
        ("099. a", "", "\n100. "),
        ("0. a", "", "\n1. "),
        ("999999998. a", "", "\n999999999. "),
        // A longer number begins no item.
        ("999999999. a", "", "\n999999999. "),
        ("- a\n  - b", "c", "\n  - "),
        ("h\r\n\r\n- a", "b\n\n", "\r\n- "),
    ] {
        let mut doc = document(&format!("{left}{right}"));
        let gap = left.len();
        let plan = doc.list_enter(gap, ListAction::Continue).unwrap();
        assert_eq!(
            plan.edits(&doc).unwrap(),
            [Edit {
                range: gap..gap,
                text: inserted
            }]
        );
        apply(&mut doc, &plan);
        assert_eq!(doc.text(), format!("{left}{inserted}{right}"));
    }
    let mut doc = document("- a\r- [ ] \n- next");
    let gap = doc.text().find('\n').unwrap();
    let plan = doc.list_enter(gap, ListAction::Exit).unwrap();
    apply(&mut doc, &plan);
    assert_eq!(doc.text(), "- a\r\n\n- next");
}

/// An Enter is a click and no target state (ADR 0022, "two real clicks are two
/// intents"). What stands behind the caret does not matter.
#[test]
fn every_enter_makes_an_item_also_above_one_with_the_same_marker() {
    for (item, inserted, rest) in [
        ("- a", "\n- ", "\n- b"),
        ("- a", "\n- ", "\n- "),
        ("- [ ] a", "\n- [ ] ", "\n- [ ] b"),
        ("- [x] a", "\r\n- [ ] ", "\r\n- [ ] b\r\n"),
        ("* ", "\r* ", "\r* "),
    ] {
        let mut doc = document(&format!("{item}{rest}"));
        let gap = item.len();
        for clicks in 1..4 {
            let plan = doc.list_enter(gap, ListAction::Continue).unwrap();
            assert_eq!(
                plan.edits(&doc).unwrap(),
                [Edit {
                    range: gap..gap,
                    text: inserted
                }]
            );
            apply(&mut doc, &plan);
            let new = inserted.repeat(clicks);
            assert_eq!(doc.text(), format!("{item}{new}{rest}"));
        }
    }
}

#[test]
fn list_actions_require_a_real_item_and_a_caret_after_the_marker() {
    let doc = document("- [ ] 🙂\r\nnot a marker");
    for at in [0, 1, 3, 5, 11, doc.text().len()] {
        assert_eq!(
            doc.list_enter(at, ListAction::Continue).unwrap_err(),
            SyntaxError::NotItem
        );
    }
    for at in [7, usize::MAX] {
        assert_eq!(
            doc.list_enter(at, ListAction::Continue).unwrap_err(),
            SyntaxError::Range
        );
    }
    assert_eq!(
        doc.list_enter(6, ListAction::Exit).unwrap_err(),
        SyntaxError::NotItem
    );
    for after in ["\n  continued", "\n  - child", "\n\n  paragraph"] {
        let doc = document(&format!("- [ ] {after}"));
        assert_eq!(
            doc.list_enter(6, ListAction::Exit).unwrap_err(),
            SyntaxError::NotItem
        );
    }
    for text in [
        "---\n- [ ] \n---\n",
        "~~~\n- [ ] \n~~~",
        "    - [ ] ",
        "prefix - [ ] ",
    ] {
        let doc = document(text);
        let at = text.find("[ ] ").unwrap() + 4;
        for action in [ListAction::Continue, ListAction::Exit] {
            assert_eq!(
                doc.list_enter(at, action).unwrap_err(),
                SyntaxError::NotItem,
                "{text:?}"
            );
        }
    }
}

#[test]
fn leaving_the_first_item_keeps_a_bom_and_repeats_on_the_empty_line() {
    for before in ["", "\u{feff}"] {
        let mut doc = document(&format!("{before}- [ ] "));
        let leave = doc.list_enter(doc.text().len(), ListAction::Exit).unwrap();
        apply(&mut doc, &leave);
        assert_eq!(doc.text(), before);
        let end = doc.text().len();
        assert!(
            doc.list_enter(end, ListAction::Exit)
                .unwrap()
                .edits(&doc)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            doc.list_enter(end, ListAction::Continue).unwrap_err(),
            SyntaxError::NotItem,
        );
    }
}

#[test]
fn task_box_needs_whitespace_after_the_closing_bracket() {
    for (marker, checked) in [("[ ]", true), ("[x]", false), ("[X]", false)] {
        for separator in [" ", "\t", "\r", "\n", "\r\n"] {
            let doc = document(&format!("- {marker}{separator}"));
            let plan = doc.set_checked(2..5, checked).unwrap();
            assert_eq!(
                plan.edits(&doc).unwrap(),
                [Edit {
                    range: 3..4,
                    text: if checked { "x" } else { " " }
                }]
            );
        }
        let doc = document(&format!("- {marker}"));
        assert_eq!(
            doc.set_checked(2..5, checked).unwrap_err(),
            SyntaxError::NotTask
        );
    }
}
