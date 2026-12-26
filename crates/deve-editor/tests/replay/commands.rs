//! Commands: movement, deletion, line breaks, whole lines, and what somebody
//! else computed.

use crate::session::{Life, PAUSE, Session, read_only};
use crate::two_hosts::Memory;
use crate::world::{BREAKS, Draw, End, World};
use deve_editor::{
    Byte, CaretTo, ChangeError, Direction, Editor, InputError, Pos, Selection, Text, TextError,
    Unit,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::collections::BTreeMap;
use std::ops::Range;

/// The lines of a text without their breaks, by CommonMark 0.31.2, §2.1.
fn lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(['\r', '\n']) {
        let len = 1 + usize::from(rest[at..].starts_with("\r\n"));
        lines.push(&rest[..at]);
        rest = &rest[at + len..];
    }
    lines.push(rest);
    lines
}

fn part(text: &str, range: Range<usize>) -> String {
    text.chars().skip(range.start).take(range.len()).collect()
}

/// The line break in place of a range of scalars, and the caret behind it, by
/// ADR 0022 §2.
pub fn line_break(text: &str, gap: Range<usize>) -> (String, usize) {
    let left = part(text, 0..gap.start);
    let right = part(text, gap.end..text.chars().count());
    let first = match text.find(['\r', '\n']).map(|at| &text[at..]) {
        Some(rest) if rest.starts_with("\r\n") => "\r\n",
        Some(rest) => &rest[..1],
        None => "\n",
    };
    let count = lines(&format!("{left}{right}")).len();
    let mut ways = [first, "\r\n", "\n"].into_iter();
    let new = ways.find(|new| lines(&format!("{left}{new}{right}")).len() == count + 1);
    let new = new.expect("one of them always does");
    let joins = new.ends_with('\r') && right.starts_with('\n');
    let caret = gap.start + new.len() + usize::from(joins);
    (new.to_owned(), caret)
}

/// Whether no caret can be there.
fn is_inside_break(text: &str, at: usize) -> bool {
    let (before, after) = text.split_at(at);
    before.ends_with('\r') && after.starts_with('\n')
}

fn open(text: &str) -> Session {
    Session::open(&Memory::new(text, None).file, 0)
}

fn select(session: &mut Session, anchor: u32, head: u32) {
    let (anchor, head) = (Pos(anchor), Pos(head));
    session.select(Selection { anchor, head });
}

fn ends(session: &Session) -> (u32, u32) {
    let selection = session.editor.selection();
    (selection.anchor.0, selection.head.0)
}

/// The step of each pending edit, and what it does.
fn edits(session: &Session) -> Vec<(u64, String)> {
    let edits = session.editor.pending().map(|edit| {
        let hunks = edit.changes.unwrap().hunks();
        let hunks = hunks.map(|hunk| match hunk.deleted {
            0 => format!("{}+{}", hunk.at.0, hunk.inserted),
            gone => format!("{}-{gone}{}", hunk.at.0, hunk.inserted),
        });
        (edit.step.0, hunks.collect::<Vec<_>>().join(","))
    });
    edits.collect()
}

/// Every text of at most `len` of these letters.
fn texts(letters: &[&str], len: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut from = 0;
    for _ in 0..len {
        let to = all.len();
        for index in from..to {
            let longer = letters.iter().map(|letter| all[index].clone() + letter);
            let longer: Vec<_> = longer.collect();
            all.extend(longer);
        }
        from = to;
    }
    all
}

// Line breaks.

/// ADR 0022, "Editor Enter": every selection and every caret in every text of
/// at most five letters.
#[test]
fn enter_makes_one_line_more() {
    let mut cases = 0;
    for before in texts(&["a", "\r", "\n"], 5) {
        for start in 0..=before.len() {
            for end in start..=before.len() {
                if is_inside_break(&before, start) || is_inside_break(&before, end) {
                    continue;
                }
                cases += 1;
                let mut session = open(&before);
                select(&mut session, end as u32, start as u32);
                let (new, caret) = line_break(&before, start..end);
                let changes = session.call(Editor::break_line).unwrap();
                session.check();
                let after = format!("{}{new}{}", &before[..start], &before[end..]);
                assert_eq!(session.view(), after, "{before:?} {start}..{end}");
                assert_eq!(ends(&session), (caret as u32, caret as u32));
                // One insertion, and only what was selected is gone.
                let hunks: Vec<_> = changes.hunks().collect();
                assert_eq!(hunks.len(), 1);
                assert_eq!(hunks[0].deleted, (end - start) as u32);
                assert_eq!(hunks[0].inserted, new);
            }
        }
    }
    assert!(cases > 5000, "{cases}");
}

/// The example of ADR 0022 §2.
#[test]
fn enter_over_a_letter_between_a_cr_and_an_lf() {
    let mut session = open("\rX\n");
    select(&mut session, 1, 2);
    session.call(Editor::break_line).unwrap();
    assert_eq!(session.view(), "\r\r\n");
    assert_eq!(ends(&session), (3, 3));
    // The surviving LF separates the new CR from the next letter. Two edits
    // are needed, but both are the same undo step.
    session.replace("y", true);
    session.check();
    assert_eq!(session.view(), "\r\r\ny");
    assert_eq!(edits(&session), [(1, "1-1\r".into()), (1, "3+y".into())]);
}

/// ADR 0022 §2: between the CR and the LF of one line break is no place for a
/// caret. One that is set there goes before the CR, and so does the line break
/// that is typed then. A caret that a change by others leaves there goes behind
/// the LF, so that it stays behind the CR that the user typed.
#[test]
fn a_caret_that_is_set_inside_a_line_break_goes_before_it() {
    let mut session = open("a\r\nb");
    select(&mut session, 2, 2);
    assert_eq!(ends(&session), (1, 1));
    session.call(Editor::break_line).unwrap();
    assert_eq!(session.view(), "a\r\n\r\nb");
    assert_eq!(ends(&session), (3, 3));
    // A selection has whole clusters, on both sides.
    select(&mut session, 2, 4);
    assert_eq!(ends(&session), (1, 5));

    let mut host = Memory::new("", None);
    let mut session = Session::open(&host.file, 0);
    session.replace("\r", true);
    let edit = session.submit().unwrap();
    session.take(host.write(&edit));
    session.take(host.other(1, "\n"));
    session.check();
    assert_eq!((session.view(), ends(&session)), ("\r\n".into(), (2, 2)));
}

/// A line break ends the step, and what is typed behind it goes on with its
/// own.
#[test]
fn a_line_is_a_step() {
    let mut session = open("");
    for text in ["one", "two"] {
        for letter in text.chars() {
            session.replace(&letter.to_string(), true);
        }
        session.call(Editor::break_line).unwrap();
        session.check();
    }
    session.replace("x", true);
    session.check();
    let (steps, texts): (Vec<_>, Vec<_>) = edits(&session).into_iter().unzip();
    assert_eq!(texts, ["0+one", "3+\ntwo", "7+\nx"]);
    assert!(steps.is_sorted_by(|a, b| a < b), "{steps:?}");
}

// Movement and deletion.

const PIECES: &[&str] = &[
    "a",
    "word",
    "can't",
    " ",
    "  ",
    "\t",
    "\n",
    "\r\n",
    "\r",
    "数",
    "学",
    "，",
    "e\u{301}",
    "\u{301}",
    "👨‍👩‍👧‍👦",
    "🇨🇳",
    "$x_1$",
    "नि",
    "שלום",
    "\u{2028}",
    "\u{85}",
    "\u{600}",
];
const UNITS: [Unit; 4] = [Unit::Cluster, Unit::Word, Unit::Line, Unit::Document];
const DIRECTIONS: [Direction; 2] = [Direction::Back, Direction::Forward];

fn text() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(PIECES), 0..20).prop_map(|all| all.concat())
}

fn unit() -> impl Strategy<Value = Unit> {
    prop::sample::select(&UNITS[..])
}

fn direction() -> impl Strategy<Value = Direction> {
    prop::sample::select(&DIRECTIONS[..])
}

/// The end of the text on that side.
fn edge(direction: Direction, len: u32) -> u32 {
    match direction {
        Direction::Back => 0,
        Direction::Forward => len,
    }
}

/// The scalar behind a place, seen in that direction.
fn next(text: &str, at: u32, direction: Direction) -> Option<char> {
    let at = at as usize;
    match direction {
        Direction::Back => text.chars().take(at).last(),
        Direction::Forward => text.chars().nth(at),
    }
}

fn is_break(char: char) -> bool {
    ['\r', '\n'].contains(&char)
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 3000,
        rng_seed: RngSeed::Fixed(0x6a_e2_01),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// A movement gets on until the end, and never into a cluster. A line ends
    /// where its break is. The anchor stays.
    #[test]
    fn a_movement_gets_on(
        text in text(), at in any::<(u16, u16)>(), unit in unit(), direction in direction(),
    ) {
        let mut session = open(&text);
        let len = text.chars().count() as u32;
        let share = |share: u16| u32::from(share) * (len + 1) / 65536;
        select(&mut session, share(at.0), share(at.1));
        let (anchor, head) = ends(&session);
        session.call(|editor, now| editor.extend(now, unit, direction));
        session.check();
        let (stays, to) = ends(&session);
        prop_assert_eq!(stays, anchor);
        let on = match direction {
            Direction::Back => to < head,
            Direction::Forward => to > head,
        };
        match unit {
            Unit::Line => {
                prop_assert!(on || to == head);
                let passed = part(&text, head.min(to) as usize..head.max(to) as usize);
                prop_assert!(!passed.contains(is_break));
                prop_assert!(next(&text, to, direction).is_none_or(is_break));
            }
            Unit::Document => prop_assert_eq!(to, edge(direction, len)),
            Unit::Cluster | Unit::Word => prop_assert!(on || head == edge(direction, len)),
        }

        // Without an anchor it is the same, but a cluster out of a selection
        // goes to its edge.
        select(&mut session, anchor, head);
        session.call(|editor, now| editor.go(now, unit, direction));
        let gone = match (unit, direction) {
            (Unit::Cluster, Direction::Back) if anchor != head => anchor.min(head),
            (Unit::Cluster, Direction::Forward) if anchor != head => anchor.max(head),
            _ => to,
        };
        prop_assert_eq!(ends(&session), (gone, gone));
    }

    /// A deletion takes something as long as there is something. A word or a
    /// line goes up to the edge of the line, and a line break goes alone.
    #[test]
    fn a_deletion_stays_in_its_line(
        text in text(), at in any::<u16>(), unit in unit(), direction in direction(),
    ) {
        let mut session = open(&text);
        let len = text.chars().count() as u32;
        let at = u32::from(at) * (len + 1) / 65536;
        select(&mut session, at, at);
        let caret = ends(&session).0;
        let step = session.editor.view().step(Pos(caret), unit, direction).0;
        let erase = |editor: &mut Editor, now| editor.erase(now, unit, direction);
        let changes = session.call(erase).unwrap();
        session.check();
        prop_assert_eq!(changes.is_identity(), caret == edge(direction, len));
        let hunks: Vec<_> = changes.hunks().collect();
        let Some(hunk) = hunks.first() else {
            return Ok(());
        };
        prop_assert_eq!((hunks.len(), hunk.inserted), (1, ""));
        let (start, end) = (hunk.at.0, hunk.at.0 + hunk.deleted);
        let (from, to) = match direction {
            Direction::Back => (end, start),
            Direction::Forward => (start, end),
        };
        prop_assert_eq!(from, caret);
        // What was apart can be one cluster now.
        let stays = session.editor.view().ceil_grapheme(Pos(start)).0;
        prop_assert_eq!(ends(&session), (stays, stays));
        let gone = part(&text, start as usize..end as usize);
        match unit {
            Unit::Cluster | Unit::Document => prop_assert_eq!(to, step),
            _ if ["\r", "\n", "\r\n"].contains(&&*gone) => {}
            Unit::Word | Unit::Line => {
                prop_assert!(!gone.contains(is_break), "{gone:?}");
                // And it is no less than it could be.
                let stops = next(&text, to, direction).is_none_or(is_break);
                prop_assert!(stops || unit == Unit::Word && to == step);
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 3000,
        rng_seed: RngSeed::Fixed(0x6a_e2_04),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// No movement or deletion ends inside a cluster, wherever it begins.
    #[test]
    fn a_target_is_the_edge_of_a_cluster(text in text()) {
        let view = Text::try_from(&*text).unwrap();
        for at in (0..=view.len()).map(Pos) {
            for unit in UNITS {
                for direction in DIRECTIONS {
                    let step = view.step(at, unit, direction);
                    prop_assert_eq!(step, view.floor_grapheme(step), "{:?} {:?}", at, unit);
                    let reach = view.reach(at, unit, direction);
                    prop_assert_eq!(reach, view.floor_grapheme(reach));
                }
            }
        }
    }
}

/// The user's own deletion can join a CR and an LF. The caret goes behind both:
/// what was before it stays before it.
#[test]
fn a_deletion_that_joins_a_line_break_ends_behind_it() {
    let mut session = open("\rX\n");
    select(&mut session, 2, 2);
    let erase = |editor: &mut Editor, now| editor.erase(now, Unit::Cluster, Direction::Back);
    session.call(erase).unwrap();
    session.check();
    assert_eq!((session.view(), ends(&session)), ("\r\n".into(), (2, 2)));
}

/// What a selection makes of a movement and of a deletion.
#[test]
fn a_selection_is_left_at_its_edge_and_deleted_whole() {
    let mut session = open("one two three");
    let go = |session: &mut Session, unit, direction| {
        session.call(|editor, now| editor.go(now, unit, direction));
        ends(session)
    };
    for (anchor, head) in [(4, 7), (7, 4)] {
        select(&mut session, anchor, head);
        assert_eq!(go(&mut session, Unit::Cluster, Direction::Back), (4, 4));
        select(&mut session, anchor, head);
        assert_eq!(go(&mut session, Unit::Cluster, Direction::Forward), (7, 7));
    }
    // Any other unit goes from the head.
    select(&mut session, 7, 4);
    assert_eq!(go(&mut session, Unit::Word, Direction::Forward), (7, 7));
    select(&mut session, 4, 7);
    assert_eq!(go(&mut session, Unit::Word, Direction::Forward), (13, 13));
    for unit in UNITS {
        let mut session = open("one two three");
        select(&mut session, 7, 4);
        let erase = |editor: &mut Editor, now| editor.erase(now, unit, Direction::Forward);
        session.call(erase).unwrap();
        assert_eq!(session.view(), "one  three");
        assert_eq!(ends(&session), (4, 4));
    }
}

/// Deleting word after word is one step, like deleting letter after letter.
#[test]
fn deletions_side_by_side_are_one_step() {
    let mut session = open("one two three");
    select(&mut session, 13, 13);
    for unit in [Unit::Word, Unit::Cluster, Unit::Word] {
        let erase = |editor: &mut Editor, now| editor.erase(now, unit, Direction::Back);
        session.call(erase).unwrap();
        session.check();
    }
    assert_eq!(edits(&session), [(1, "4-9".into())]);
}

/// At the end of a line, or at its start, only the line break goes.
#[test]
fn a_word_goes_without_the_line_break() {
    let (word, line) = (Unit::Word, Unit::Line);
    let (back, forward) = (Direction::Back, Direction::Forward);
    for (text, at, unit, direction, after) in [
        ("one\r\ntwo", 5, word, back, "onetwo"),
        ("one\r\ntwo", 3, word, forward, "onetwo"),
        ("one\n  two", 6, word, back, "one\ntwo"),
        ("one  \ntwo", 3, word, forward, "one\ntwo"),
        ("one\ntwo", 5, line, back, "one\nwo"),
        ("one\ntwo", 4, line, back, "onetwo"),
        ("one\ntwo", 1, line, forward, "o\ntwo"),
        ("one\ntwo", 3, line, forward, "onetwo"),
    ] {
        let mut session = open(text);
        select(&mut session, at, at);
        let erase = |editor: &mut Editor, now| editor.erase(now, unit, direction);
        session.call(erase).unwrap();
        assert_eq!(session.view(), after, "{text:?} {at} {unit:?}");
    }
}

/// The only letter that makes the underscores a word can be far behind or
/// ahead of the caret. Movement and deletion must agree about it.
#[test]
fn a_word_can_have_its_only_letter_at_either_end() {
    for n in [63, 64, 65, 256, 1025] {
        let run = "_".repeat(n);
        let accents = "\u{301}".repeat(n - 1);
        let n = n as u32;
        for (text, from, to, direction) in [
            (format!("a{run} b"), n, n + 1, Direction::Forward),
            (format!("a a{accents}_ b"), n + 2, n + 3, Direction::Forward),
            (format!("a {run}b"), 3, 2, Direction::Back),
        ] {
            let mut session = open(&text);
            select(&mut session, from, from);
            session.call(|editor, now| editor.go(now, Unit::Word, direction));
            assert_eq!(ends(&session), (to, to), "{n} {direction:?}");
            select(&mut session, from, from);
            session.call(|editor, now| editor.extend(now, Unit::Word, direction));
            assert_eq!(ends(&session), (from, to));
            select(&mut session, from, from);
            let erase = |editor: &mut Editor, now| editor.erase(now, Unit::Word, direction);
            session.call(erase).unwrap();
            let at = from.min(to) as usize;
            let mut expected = text.chars().collect::<Vec<_>>();
            assert_eq!(expected.remove(at), '_');
            assert_eq!(session.view(), expected.iter().collect::<String>());
            session.check();
        }
    }
}

#[test]
fn a_deletion_reaches_from_the_caret_the_editor_would_set() {
    let text = "a\r\nbe\u{301} z";
    let mut session = open(text);
    assert_eq!(
        session
            .editor
            .view()
            .reach(Pos(2), Unit::Word, Direction::Forward),
        Pos(3)
    );
    for raw in 0..=text.chars().count() as u32 + 1 {
        select(&mut session, raw, raw);
        let at = session.editor.selection().head;
        let view = session.editor.view();
        for unit in UNITS {
            for direction in DIRECTIONS {
                assert_eq!(
                    view.reach(Pos(raw), unit, direction),
                    view.reach(at, unit, direction),
                    "{raw} {unit:?} {direction:?}",
                );
            }
        }
    }
}

// Whole lines and pastes.

#[test]
fn lines_are_selected_with_their_breaks() {
    let mut session = open("one\r\ntwo\nthree");
    for (from, wanted) in [
        ((1, 1), (0, 5)),
        // It ends where the second line starts, so it does not touch that.
        ((5, 1), (0, 5)),
        ((1, 6), (0, 9)),
        ((14, 14), (9, 14)),
    ] {
        select(&mut session, from.0, from.1);
        // The second time it stays.
        for _ in 0..2 {
            session.call(Editor::select_lines);
            assert_eq!(ends(&session), wanted);
        }
    }
    session.call(Editor::select_all);
    assert_eq!(ends(&session), (0, 14));
}

/// The line of the caret goes, in every short text, and the caret is at the
/// start of the next one or at the end. Ranges have their test beside the
/// function.
#[test]
fn a_deleted_line_is_one_step() {
    for text in texts(&["a", "\r", "\n"], 5) {
        for at in 0..=text.len() {
            if is_inside_break(&text, at) {
                continue;
            }
            let mut session = open(&text);
            select(&mut session, at as u32, at as u32);
            let mut left = lines(&text);
            let number = lines(&text[..at]).len() - 1;
            left.remove(number);
            if left.is_empty() {
                left.push("");
            }
            session.call(Editor::delete_lines).unwrap();
            session.check();
            let after = session.view();
            assert_eq!(lines(&after), left, "{text:?} {at}");
            let caret = ends(&session).0 as usize;
            let before = &after[..caret];
            if number + 1 < lines(&text).len() {
                assert_eq!(lines(before).len() - 1, number, "{text:?} {at}");
                assert!(caret == 0 || before.ends_with(['\r', '\n']));
            } else {
                assert_eq!(caret, after.len());
            }
        }
    }
    let mut session = open("one\ntwo\nthree");
    select(&mut session, 5, 5);
    session.call(Editor::delete_lines).unwrap();
    assert_eq!(
        (session.view(), ends(&session)),
        ("one\nthree".into(), (4, 4))
    );
    session.call(Editor::delete_lines).unwrap();
    assert_eq!((session.view(), ends(&session)), ("one".into(), (3, 3)));
    let steps = edits(&session).into_iter().map(|(step, _)| step);
    assert_eq!(steps.collect::<Vec<_>>(), [1, 2]);
}

/// The mixed line endings of a paste stay as they are, and the keys around it
/// are other steps.
#[test]
fn a_paste_keeps_its_bytes_and_is_a_step() {
    let mut session = open("a\nb");
    select(&mut session, 1, 1);
    session.replace("x", true);
    let paste = |editor: &mut Editor, now| editor.paste(now, "\r\n1\r2\n");
    session.call(paste).unwrap();
    session.replace("y", true);
    session.check();
    assert_eq!(session.view(), "ax\r\n1\r2\ny\nb");
    let (steps, texts): (Vec<_>, Vec<_>) = edits(&session).into_iter().unzip();
    assert_eq!(steps, [1, 2, 3]);
    assert_eq!(texts, ["1+x", "2+\r\n1\r2\n", "8+y"]);
}

// What somebody else computed.

fn apply(
    session: &mut Session,
    version: u64,
    edits: &[(Range<usize>, &str)],
    caret: CaretTo,
) -> Result<(), InputError> {
    let edits = edits.iter().map(|(range, text)| {
        let range = Byte(range.start)..Byte(range.end);
        (range, *text)
    });
    let edits: Vec<_> = edits.collect();
    let done = session.call(|editor, now| editor.apply(now, version, &edits, caret));
    session.check();
    done.map(|_| ())
}

/// A box behind a character of four bytes is ticked. The caret stays in the
/// text of the item, and a second time does nothing.
#[test]
fn a_task_is_ticked() {
    let mut session = open("- 𝄞\n- [ ] 👍🏽 done");
    let caret = session.view().chars().count() as u32 - 2;
    select(&mut session, caret, caret);
    let at = session.view().find("[ ]").unwrap() + 1;
    let version = session.editor.version();
    let tick = [(at..at + 1, "x")];
    apply(&mut session, version, &tick, CaretTo::Carried).unwrap();
    assert_eq!(session.view(), "- 𝄞\n- [x] 👍🏽 done");
    assert_eq!(ends(&session), (caret, caret));
    assert_eq!(edits(&session), [(1, "7-1x".into())]);
    // The state is there, so the renderer has nothing to replace.
    let version = session.editor.version();
    apply(&mut session, version, &[], CaretTo::Carried).unwrap();
    assert_eq!(session.editor.version(), version);
    assert_eq!(edits(&session).len(), 1);
}

/// Two texts around the selection leave the same text selected, or the caret
/// goes behind them.
#[test]
fn the_caret_goes_where_the_command_says() {
    for (caret, wanted) in [(CaretTo::Carried, (4, 1)), (CaretTo::Behind, (5, 5))] {
        let mut session = open("数𝄞b!");
        select(&mut session, 3, 0);
        apply(&mut session, 0, &[(0..0, "*"), (8..8, "*")], caret).unwrap();
        assert_eq!(session.view(), "*数𝄞b*!");
        assert_eq!(ends(&session), wanted);
    }
}

/// Enter in a list: the next item, and then one that leaves its list by one
/// level. The caret stays behind the marker, and does not go where the text
/// changed.
#[test]
fn an_item_is_continued_and_left() {
    let mut session = open("  - a");
    select(&mut session, 5, 5);
    apply(&mut session, 0, &[(5..5, "\n  - ")], CaretTo::Behind).unwrap();
    assert_eq!(ends(&session), (10, 10));
    let version = session.editor.version();
    apply(&mut session, version, &[(6..8, "")], CaretTo::Behind).unwrap();
    assert_eq!(session.view(), "  - a\n- ");
    assert_eq!(ends(&session), (8, 8));
}

/// A conversion of several formulas is one edit and one step.
#[test]
fn several_places_are_one_step() {
    let mut session = open("\\(x\\) and \\(y\\)");
    let convert = [(0..2, "$"), (3..5, "$"), (10..12, "$"), (13..15, "$")];
    apply(&mut session, 0, &convert, CaretTo::Carried).unwrap();
    assert_eq!(session.view(), "$x$ and $y$");
    assert_eq!(edits(&session), [(1, "0-2$,3-2$,10-2$,13-2$".into())]);
}

/// Nothing to replace is no command: the batch goes on, and there is nothing
/// to undo.
#[test]
fn a_command_with_nothing_to_do_does_nothing() {
    let mut session = open("ab");
    apply(&mut session, 0, &[], CaretTo::Behind).unwrap();
    assert!(!session.editor.can_undo());
    assert_eq!(session.life(), Life::Idle);
    session.replace("x", true);
    let version = session.editor.version();
    apply(&mut session, version, &[], CaretTo::Behind).unwrap();
    assert_eq!(session.editor.next_call(), Some(PAUSE));
    session.replace("y", true);
    assert_eq!(edits(&session), [(1, "0+xy".into())]);
}

/// Computed for another text, or for no place in this one.
#[test]
fn a_command_that_does_not_fit_changes_nothing() {
    let mut session = open("数b");
    let outside = InputError::Place(TextError::OutOfRange);
    let halved = InputError::Place(TextError::NotBoundary);
    let order = InputError::Change(ChangeError::OutOfOrder);
    session.replace("x", true);
    let calls = session.editor.next_call();
    for (version, (start, end), refused) in [
        (0, (0, 1), InputError::Stale),
        (2, (0, 1), InputError::Stale),
        (1, (0, 9), outside),
        (1, (2, 4), halved),
        (1, (1, 3), halved),
        (1, (4, 1), order),
    ] {
        let range = Range { start, end };
        let done = apply(&mut session, version, &[(range, "y")], CaretTo::Behind);
        assert_eq!(done, Err(refused));
        assert_eq!((session.view(), ends(&session)), ("x数b".into(), (1, 1)));
        assert_eq!(session.editor.next_call(), calls, "the batch goes on");
    }
    // A change by somebody else makes another text too.
    let mut host = Memory::new("ab", None);
    let mut session = Session::open(&host.file, 0);
    let version = session.editor.version();
    session.take(host.other(1, "x"));
    let done = apply(&mut session, version, &[(0..1, "y")], CaretTo::Behind);
    assert_eq!(done, Err(InputError::Stale));
}

#[test]
fn a_plan_checks_ranges_before_access_and_keeps_the_order_of_equal_insertions() {
    let mut session = open("数ab");
    let here = [(3..3, "x"), (3..3, "y")];
    apply(&mut session, 0, &here, CaretTo::Carried).unwrap();
    assert_eq!(session.view(), "数xyab");
    assert_eq!(edits(&session), [(1, "1+xy".into())]);

    let mut session = open("数ab");
    session.take(read_only());
    for (version, edits, refused) in [
        (1, vec![(1..2, "x")], InputError::Stale),
        (
            0,
            vec![(1..2, "x")],
            InputError::Place(TextError::NotBoundary),
        ),
        (
            0,
            vec![(0..4, "x"), (3..5, "y")],
            ChangeError::OutOfOrder.into(),
        ),
    ] {
        assert_eq!(
            apply(&mut session, version, &edits, CaretTo::Behind),
            Err(refused)
        );
    }
    assert_eq!(session.view(), "数ab");
    assert_eq!(session.life(), Life::Idle);
}

/// Without access every command that writes is refused, and the caret still
/// moves.
#[test]
fn a_document_that_cannot_be_written_can_be_read() {
    let mut session = open("one two");
    session.take(read_only());
    let refused = Err(InputError::ReadOnly);
    let erase = |editor: &mut Editor, now| editor.erase(now, Unit::Word, Direction::Forward);
    assert_eq!(session.call(erase), refused);
    assert_eq!(session.call(Editor::break_line), refused);
    assert_eq!(session.call(Editor::delete_lines), refused);
    assert_eq!(session.call(|editor, now| editor.paste(now, "x")), refused);
    let done = apply(&mut session, 0, &[(0..1, "y")], CaretTo::Behind);
    assert_eq!(done, Err(InputError::ReadOnly));
    assert_eq!(session.view(), "one two");
    session.call(|editor, now| editor.extend(now, Unit::Word, Direction::Forward));
    assert_eq!(ends(&session), (0, 3));
}

// The random sessions.

const ENDS: [End; 4] = [End::Rest, End::Closed, End::BadSnapshot, End::NoSnapshot];

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 3000,
        rng_seed: RngSeed::Fixed(0x6a_e2_02),
        failure_persistence: None,
        max_shrink_iters: 20_000,
        ..ProptestConfig::default()
    })]

    /// Everything that holds for typing holds for commands: see
    /// `any_order_of_events`. Here many letters are line breaks.
    #[test]
    fn any_order_of_commands(
        len in 0..9u32, end in prop::sample::select(&ENDS[..]),
        events in prop::collection::vec(any::<Draw>(), 0..70),
    ) {
        let mut world = World::with(len, BREAKS);
        for event in events {
            world.command(event);
        }
        world.finish(end);
    }
}

#[test]
fn the_commands_are_not_empty() {
    let mut seen = BTreeMap::<&str, u32>::new();
    let mut state = 0x6a_e2_03_u64;
    let mut draw = || {
        state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
        (state >> 40) as u16
    };
    for round in 0..400 {
        let mut world = World::with(6, BREAKS);
        for _ in 0..100 {
            world.command((draw() as u8, draw(), draw()));
        }
        world.finish(ENDS[round % 4]);
        for (what, count) in world.seen {
            *seen.entry(what).or_default() += count;
        }
    }
    println!("{seen:#?}");
    for what in [
        "apply",
        "break a line",
        "change while in flight",
        "delete lines",
        "erase",
        "extend",
        "go",
        "paste",
        "refused, goes again",
        "select all",
        "select lines",
        "undo",
    ] {
        let count = seen.get(what).copied().unwrap_or_default();
        assert!(count >= 20, "{what}: {count}");
    }
}
