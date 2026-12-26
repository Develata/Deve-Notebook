//! What an edit costs, in blocks and not in time (D68), and texts that are
//! hard on purpose.

use super::{checked, document};
use crate::document::{Document, Edit, TextRevision, Work};

/// A text of `n` paragraphs, each with some of everything.
fn long(n: usize) -> String {
    (0..n)
        .map(|i| format!("Paragraph {i} with *emphasis*, `code`, $x_{i}$ and [a link](u{i}).\n\n"))
        .collect()
}

/// Applies one edit and returns what it cost.
fn edit(document: &mut Document, at: usize, len: usize, text: &str) -> Work {
    let from = document.revision();
    let edit = Edit {
        range: at..at + len,
        text,
    };
    document
        .edit(from, TextRevision(from.0 + 1), &[edit])
        .expect("a legal edit");
    super::check(document).expect("sound blocks");
    document.work()
}

#[test]
fn one_key_builds_one_block() {
    let text = long(1000);
    let mut document = checked(&text);
    assert_eq!(document.work().projected, 2000);
    let at = text.find("Paragraph 500").unwrap();
    for (n, key) in ["a", "b", " ", "中"].iter().enumerate() {
        let work = edit(&mut document, at + n, 0, key);
        assert_eq!(
            work,
            Work {
                again: 0,
                steps: 0,
                blocks: 2000,
                compared: 1999,
                projected: 1,
                faults: 0
            },
            "{key:?}"
        );
    }
    // Backspace.
    assert_eq!(edit(&mut document, at, 1, "").projected, 1);
}

#[test]
fn enter_splits_one_block_into_three() {
    let text = long(100);
    let mut document = checked(&text);
    let at = text.find("50 with").unwrap();
    // The two halves, and the blank line between them.
    assert_eq!(edit(&mut document, at, 0, "\n\n").projected, 3);
    // Joining them again builds one.
    assert_eq!(edit(&mut document, at, 2, "").projected, 1);
}

#[test]
fn a_definition_changes_the_blocks_that_use_it() {
    let mut text = long(100);
    text += "[r]: /u\n\n[r] here\n\nand [r]\n\nnot r\n";
    let mut document = checked(&text);
    let at = text.find("/u\n").unwrap();
    // Two paragraphs that nobody touched, and the definition itself.
    assert_eq!(edit(&mut document, at + 1, 1, "v").projected, 3);
}

#[test]
fn an_open_fence_changes_what_follows_and_closing_it_changes_it_back() {
    let text = long(10);
    let mut document = checked(&text);
    let at = text.find("Paragraph 5").unwrap();
    let work = edit(&mut document, at, 0, "```\n");
    // The code, and the last blank line, which was one of two before.
    assert_eq!((work.blocks, work.projected), (12, 2));
    let work = edit(&mut document, at, 4, "");
    assert_eq!((work.blocks, work.projected), (20, 10));
}

#[test]
fn an_edit_without_effect_builds_nothing() {
    let text = long(10);
    let mut document = checked(&text);
    let from = document.revision();
    document.edit(from, TextRevision(1), &[]).unwrap();
    assert_eq!(document.work().projected, 0);
    document.reset(text.clone(), TextRevision(2)).unwrap();
    assert_eq!(document.work().projected, 0);
    // Control: another text of the same shape builds everything.
    let other = text.to_uppercase();
    document.reset(other, TextRevision(3)).unwrap();
    // The blank line at the end is the same.
    assert_eq!(document.work().projected, 19);
}

#[test]
fn hostile_texts_are_read() {
    let n = 20_000;
    for text in [
        ">".repeat(n),
        "- ".repeat(n / 10),
        "[".repeat(n),
        "[a](".repeat(n),
        "$".repeat(n),
        "$ a".repeat(n),
        "$$a\n".repeat(n),
        "\\(".repeat(n),
        "`a``b".repeat(n),
        "*a _b ".repeat(n),
        "<!--\n".repeat(n),
        "<div>\n<!--\n".repeat(n),
        "a<!--".repeat(n),
        "&amp".repeat(n),
        "|a".repeat(n) + "\n" + &"|-".repeat(n) + "\n" + &"|b".repeat(n),
        "|a|\n|-|\n".to_owned() + &"|b|\n".repeat(n),
        "[a]: b\n".repeat(n),
        "[^a]: b\n\n".repeat(n / 10) + "[^a]",
        "> a\n\n".repeat(n),
        "http://a.b/*".repeat(n),
        "1http://a.b/* ".repeat(n),
        "$\u{a0}$".repeat(n),
        "\0".repeat(n),
        "\r".repeat(n),
    ] {
        checked(&text);
    }
}

#[test]
fn a_document_without_text_has_a_place_for_the_caret() {
    for text in ["", "\n", "\n\n", "a", "a\n"] {
        let document = document(text);
        let last = document.blocks().last().expect("a block");
        assert_eq!(
            last.at as usize + last.body.len as usize,
            text.len(),
            "{text:?}"
        );
    }
    assert_eq!(document("a\n").blocks().len(), 2);
}
