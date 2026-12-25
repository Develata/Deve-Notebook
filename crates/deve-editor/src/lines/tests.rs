use super::*;

/// The lines of a text, counted by hand: CommonMark 0.31.2, §2.1.
fn lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(['\r', '\n']) {
        lines.push(&rest[..at]);
        let len = match rest[at..].starts_with("\r\n") {
            true => 2,
            false => 1,
        };
        rest = &rest[at + len..];
    }
    lines.push(rest);
    lines
}

/// Every text of at most `len` letters.
fn texts(letters: &[&str], len: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut last = all.clone();
    for _ in 0..len {
        let longer = last
            .iter()
            .flat_map(|text| letters.iter().map(move |letter| format!("{text}{letter}")));
        last = longer.collect();
        all.extend(last.iter().cloned());
    }
    all
}

fn text(text: &str) -> Text {
    Text::try_from(text).unwrap()
}

/// ADR 0022, "Enter rule", all of its 6,652 cases: any text of at most five
/// letters, any range of it deleted, empty or not, and the break put in right
/// there.
#[test]
fn a_line_break_makes_one_line_more() {
    let (mut cases, mut inside) = (0, 0);
    for before in texts(&["a", "\r", "\n"], 5) {
        let first = before.find(['\r', '\n']);
        let first = first.map_or("\n", |at| match before[at..].starts_with("\r\n") {
            true => "\r\n",
            false => &before[at..=at],
        });
        for start in 0..=before.len() {
            for end in start..=before.len() {
                cases += 1;
                let whole = text(&before);
                let gap = Pos(start as u32)..Pos(end as u32);
                if start == end && whole.is_inside_break(gap.start) {
                    inside += 1;
                }
                let new = whole.line_break(gap).unwrap();
                let (left, right) = (&before[..start], &before[end..]);
                let more = |text: &str| {
                    let count = lines(&format!("{left}{right}")).len();
                    lines(&format!("{left}{text}{right}")).len() == count + 1
                };
                // The bytes: the first candidate that does it.
                let wanted = [first, "\r\n", "\n"].into_iter().find(|text| more(text));
                assert_eq!(Some(new.text), wanted, "{before:?} {start}..{end}");
                // The caret: behind the one break that has the new characters.
                let after = format!("{left}{}{right}", new.text);
                let behind = new.behind.0 as usize;
                let new_end = left.len() + new.text.len();
                assert!((new_end..=new_end + 1).contains(&behind));
                assert!(!text(&after).is_inside_break(new.behind));
                let holds = after[..behind].ends_with("\r\n");
                let start = behind - if holds { 2 } else { 1 };
                assert!(start <= left.len(), "one break holds all of it");
            }
        }
    }
    assert_eq!((cases, inside), (6652, 142));
}

/// Check the position arithmetic without a four-gigabyte fixture.
#[test]
fn enter_near_the_last_position_does_not_overflow() {
    for (first, after, at) in [
        ("\n", None, u32::MAX),
        ("\r\n", None, u32::MAX - 1),
        ("\r", Some('\n'), u32::MAX - 1),
    ] {
        assert_eq!(Break::at(Pos(at), first, after), Err(ChangeError::TooLong));
        let new = Break::at(Pos(at - 1), first, after).unwrap();
        assert_eq!(new.behind, Pos(u32::MAX));
    }
}

/// Every place of a text is in one line. One between a CR and its LF is in the
/// line that they end, and one behind the text is in the last line.
#[test]
fn a_place_is_in_one_line() {
    for before in texts(&["a", "\r", "\n"], 6) {
        let whole = text(&before);
        for at in 0..=before.len() + 1 {
            let place = Pos(at as u32);
            let at = at.min(before.len());
            let at = at - usize::from(whole.is_inside_break(Pos(at as u32)));
            let number = lines(&before[..at]).len() - 1;
            let (start, end) = (whole.line_start(place), whole.line_end(place));
            let (start, end) = (start.0 as usize, end.0 as usize);
            assert!((start..=end).contains(&at), "{before:?} {at}");
            assert_eq!(before[start..end], *lines(&before)[number]);
            assert_eq!(lines(&before[..start]).len() - 1, number);
        }
    }
}

/// Without some lines, the others are left in their order, and the caret is at
/// the start of the one behind them, or at the end.
#[test]
fn exactly_the_touched_lines_go() {
    // The lines with their own break, without it, and with the one before.
    let mut ways = [0; 3];
    for before in texts(&["a", "\r", "\n"], 7) {
        let whole = text(&before);
        let old = lines(&before);
        let edges: Vec<_> = (0..=before.len())
            .filter(|at| !whole.is_inside_break(Pos(*at as u32)))
            .collect();
        for (index, &start) in edges.iter().enumerate() {
            for &end in &edges[index..] {
                let first = lines(&before[..start]).len() - 1;
                let mut last = lines(&before[..end]).len() - 1;
                if start < end && before[..end].ends_with(['\r', '\n']) {
                    last -= 1;
                }
                let range = Pos(start as u32)..Pos(end as u32);
                let (gone, caret) = whole.without_lines(range.clone());
                let (left, right) = (gone.start.0 as usize, gone.end.0 as usize);
                let after = format!("{}{}", &before[..left], &before[right..]);
                let mut others = [&old[..first], &old[last + 1..]].concat();
                if others.is_empty() {
                    others.push("");
                }
                assert_eq!(lines(&after), others, "{before:?} {start}..{end}");

                let (caret, inside) = (caret.0 as usize, text(&after).is_inside_break(caret));
                assert!(!inside);
                if last + 1 < old.len() {
                    let ends = caret == 0 || after[..caret].ends_with(['\r', '\n']);
                    assert!(ends && lines(&after[..caret]).len() - 1 == first);
                } else {
                    assert_eq!(caret, after.len());
                }

                let whole = whole.whole_lines(range);
                let (from, to) = (whole.start.0 as usize, whole.end.0 as usize);
                assert_eq!(lines(&before[..from]).len() - 1, first);
                let mut touched = old[first..=last].to_vec();
                if last + 1 < old.len() {
                    touched.push("");
                }
                assert_eq!(lines(&before[from..to]), touched);
                let way = match gone.start < whole.start {
                    true => 2,
                    false => usize::from(gone.end < whole.end),
                };
                ways[way] += 1;
            }
        }
    }
    assert!(ways.iter().all(|count| *count >= 100), "{ways:?}");
}

/// `ropey` ends lines there if it is asked to, and it is by default.
#[test]
fn other_signs_end_no_line() {
    for sign in ["\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}"] {
        let whole = text(&format!("a{sign}b\nc"));
        assert_eq!(whole.line_end(Pos(0)), Pos(3));
        assert_eq!(whole.line_start(Pos(3)), Pos(0));
        let alone = text(&format!("a{sign}b"));
        assert_eq!(alone.line_break(Pos(1)..Pos(1)).unwrap().text, "\n");
        assert_eq!(alone.whole_lines(Pos(0)..Pos(0)), Pos(0)..Pos(3));
    }
}
