use super::{Edit, Instant, advance, line_starts, matching_starts, start};
use std::{cell::Cell, time::Duration};

thread_local! {
    pub(super) static WALKED: Cell<usize> = const { Cell::new(0) };
}

fn edit(old: &str, line: Option<usize>) -> Edit {
    Edit {
        old: old.to_owned(),
        new: String::new(),
        line,
    }
}

// Enumerate starts directly, including overlaps. Decide globally first.
fn reference(text: &str, old: &str, hint: Option<usize>) -> Result<usize, &'static str> {
    if old.is_empty() || hint == Some(0) {
        return Err("InvalidParams");
    }
    let mut all = Vec::new();
    let mut local = Vec::new();
    let mut line = 1;
    for (byte, ch) in text.char_indices() {
        if text[byte..].starts_with(old) {
            all.push(byte);
            if hint == Some(line) {
                local.push(byte);
            }
        }
        line += usize::from(ch == '\n');
    }
    match (&all[..], &local[..]) {
        ([], _) => Err("OldTextNotFound"),
        ([only], _) | (_, [only]) => Ok(*only),
        _ => Err("OldTextNotUnique"),
    }
}

fn strings(depth: usize) -> Vec<String> {
    let mut result = vec![String::new()];
    let mut first = 0;
    for _ in 0..depth {
        let last = result.len();
        for prefix in first..last {
            for suffix in ['a', '文', '\n'] {
                result.push(format!("{}{suffix}", result[prefix]));
            }
        }
        first = last;
    }
    result
}

#[test]
fn hints_match_all_literal_starts() {
    let mut literals = strings(3);
    literals.extend(["\r\n", "\n🙂", "\u{301}", "🙂e", "e\u{301}"].map(String::from));
    let mut texts = strings(4);
    texts.push("\u{feff}\r\n🙂e\u{301}\r\n🙂e\n\n🙂e\u{301}\n".to_owned());
    let until = Instant::now() + Duration::from_secs(30);
    for text in texts {
        for old in &literals {
            for hint in [
                None,
                Some(1),
                Some(5),
                Some(0),
                Some(3),
                Some(usize::MAX),
                Some(2),
                Some(4),
            ] {
                let edits = [edit(old, hint)];
                let got = matching_starts(&text, &edits, until);
                let result = got.as_ref().map(|starts| starts[0].0).map_err(|e| e.code());
                assert_eq!(
                    result,
                    reference(&text, old, hint),
                    "{text:?} {old:?} {hint:?}"
                );
            }
        }
    }
}

#[test]
fn byte_windows_preserve_overlaps_and_exclude_a_start_after_lf() {
    let until = Instant::now() + Duration::from_secs(5);
    for (text, old, n, expected) in [
        ("🙂🙂🙂", "🙂🙂", 1, Err("OldTextNotUnique")),
        ("文\n🙂文\n🙂", "\n🙂", 1, Ok(3)),
        ("文\n🙂文\n🙂", "\n🙂", 2, Ok(11)),
        ("a\n🙂b\nb", "b", 1, Err("OldTextNotUnique")),
        // The first window stops inside the emoji, before either match.
        ("a\n🙂bc\nbc", "bc", 1, Err("OldTextNotUnique")),
        ("a\n🙂bc", "bc", 1, Ok(6)),
        ("a\n🙂bc", "🙂bc", 1, Ok(2)),
        ("a\nb\nb", "b", 1, Err("OldTextNotUnique")),
        ("文", "文文", 0, Err("InvalidParams")),
        ("文", "文文", 1, Err("OldTextNotFound")),
    ] {
        let edits = [edit(old, Some(n))];
        let got = matching_starts(text, &edits, until);
        let result = got.as_ref().map(|starts| starts[0].0).map_err(|e| e.code());
        assert_eq!(result, expected, "{text:?} {old:?} {n}");
    }
}

#[test]
fn later_hints_do_not_hide_the_first_error_or_rescan_the_prefix() {
    let text = "xx\n".to_owned() + &"x\n".repeat(1023);
    let until = Instant::now() + Duration::from_secs(5);
    for (old, line, code, visited) in [
        ("x", None, "OldTextNotUnique", 0),
        ("", Some(1), "InvalidParams", 0),
        ("x", Some(0), "InvalidParams", 0),
        ("x", Some(1), "OldTextNotUnique", 1),
        ("z", Some(3), "OldTextNotFound", 3),
    ] {
        let edits = [edit(old, line), edit("x", Some(1024)), edit("x", Some(2))];
        for batch in [&edits[..2], &edits[..]] {
            WALKED.set(0);
            assert_eq!(
                matching_starts(&text, batch, until).err().unwrap().code(),
                code
            );
            assert_eq!(WALKED.get(), visited);
        }
    }
    WALKED.set(0);
    // Overlap is judged later. Count line location alone, even with duplicate hints.
    let edits = [3, 1024, 2, 512, 3, 7, 1024, 99].map(|n| edit("x", Some(n)));
    let got = matching_starts(&text, &edits, until).unwrap();
    assert_eq!(got.len(), edits.len());
    for ((i, e), expected) in got.iter().zip(&edits) {
        assert!(std::ptr::eq(*e, expected));
        assert_eq!(Ok(*i), reference(&text, &e.old, e.line));
    }
    assert_eq!(WALKED.get(), 1024);
    let edits = [2, 2, 2, 2].map(|n| edit("x", Some(n)));
    WALKED.set(0);
    assert_eq!(matching_starts(&text, &edits, until).unwrap().len(), 4);
    assert_eq!(WALKED.get(), 2);
}

#[test]
fn only_backwards_hints_need_a_table() {
    let ordered = [Some(2), Some(2), None, Some(0), Some(50), Some(4)];
    let mut edits = ordered.map(|n| edit("x", n));
    assert_eq!(super::out_of_order(&edits, 20).capacity(), 0);
    edits.swap(0, 5);
    let hints = super::out_of_order(&edits, 20);
    assert_eq!(hints, [(2, 0..0)]);
    // Being above the immediately preceding hint does not mean the
    // iterator can still reach the line. It already reached line 9.
    let edits = [1, 3, 9, 3, 7, 3, 7, 9, 10].map(|n| edit("x", Some(n)));
    assert_eq!(super::out_of_order(&edits, 20), [(3, 0..0), (7, 0..0)]);
}

#[test]
fn every_four_edit_batch_agrees_with_independent_search_in_request_order() {
    let text = "\u{feff}x\r\n文\n\nx🙂\n";
    let until = Instant::now() + Duration::from_secs(10);
    let cases = [
        ("x", Some(1)),
        ("\n文\n", Some(1)),
        ("文", Some(2)),
        ("\n", Some(3)),
        ("x", Some(4)),
        ("🙂", Some(5)),
        ("🙂", Some(9)),
        ("文", None),
        ("x", Some(5)),
        ("x", Some(0)),
        ("x", Some(usize::MAX)),
        ("z", Some(2)),
    ];
    for mut i in 0..cases.len().pow(4) {
        let batch: [_; 4] = std::array::from_fn(|_| {
            let (old, hint) = cases[i % cases.len()];
            i /= cases.len();
            edit(old, hint)
        });
        let want = batch
            .iter()
            .map(|e| reference(text, &e.old, e.line))
            .collect::<Result<Vec<_>, _>>();
        let got = matching_starts(text, &batch, until);
        match (want, got) {
            (Ok(bytes), Ok(matches)) => {
                assert_eq!(bytes.len(), matches.len());
                for ((byte, edit), (start, expected)) in
                    matches.into_iter().zip(bytes.into_iter().zip(&batch))
                {
                    assert_eq!(byte, start);
                    assert!(std::ptr::eq(edit, expected));
                }
            }
            (Err(code), Err(fault)) => assert_eq!(code, fault.code()),
            _ => panic!("matching disagrees with individual starts"),
        }
    }
}

#[test]
fn a_distant_hint_checks_time_between_blocks() {
    let text = "x\n".repeat(12_300);
    WALKED.set(0);
    let expired = advance(&mut line_starts(&text), 12_289, Instant::now());
    assert_eq!(expired.unwrap_err().code(), "DeadlineExceeded");
    assert!(WALKED.get() <= 4096);
    // A distant first hint may have earlier offsets to save every few
    // lines. Even the shorter gaps together can exceed the deadline.
    for n in [1, 4095, 4096] {
        let expired = advance(&mut line_starts(&text), n, Instant::now());
        assert_eq!(expired.unwrap_err().code(), "DeadlineExceeded");
    }
    let until = Instant::now() + Duration::from_secs(5);
    WALKED.set(0);
    let edits = [12_289, 1, 4097].map(|n| edit("x", Some(n)));
    let found = matching_starts(&text, &edits, until).unwrap();
    assert_eq!(WALKED.get(), 12_289);
    for (byte, edit) in found {
        assert_eq!(byte, 2 * (edit.line.unwrap() - 1));
    }
    let edits = [edit("x", Some(usize::MAX))];
    WALKED.set(0);
    let missing = matching_starts(&text, &edits, until);
    assert_eq!(missing.err().unwrap().code(), "OldTextNotUnique");
    assert_eq!(WALKED.get(), 0);
}

#[test]
fn read_offsets_include_trailing_empty_lines_and_survive_misses() {
    let text = "文\n\n🙂\r\n";
    for (n, byte) in [
        (4, Some(11)),
        (5, None),
        (3, Some(5)),
        (0, None),
        (2, Some(4)),
        (usize::MAX, None),
        (2, Some(4)),
        (4, Some(11)),
        (1, Some(0)),
    ] {
        assert_eq!(start(text, n), byte);
    }
    assert_eq!(start("", 1), Some(0));
}
