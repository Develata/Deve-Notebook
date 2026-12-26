//! What a key and a remote change allocate, by count, in a small and in a large
//! document. No time is measured (D68).
//!
//! The counting allocator needs `unsafe`. It is the only place in the crate.
#![allow(unsafe_code)]

use deve_editor::{
    Access, Answer, Builder, Byte, CaretTo, Changes, Confirmed, Direction, Editor, First,
    HostEvent, InputError, Name, NameRun, Names, Pos, Request, Revision, Role, RunId, Selection,
    Splice, Start, Text, Unit, rebase,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

#[cfg(feature = "layout")]
mod pane;

thread_local! {
    /// Allocations of this thread, and their bytes.
    static COUNT: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    /// The bytes that are allocated now.
    static LIVE: Cell<isize> = const { Cell::new(0) };
}

struct Counting;

fn count(bytes: usize) {
    let (calls, all) = COUNT.get();
    COUNT.set((calls + 1, all + bytes));
    LIVE.set(LIVE.get() + bytes as isize);
}

// SAFETY: every call goes to `System` with the arguments it came with. The
// counters are thread-locals without a destructor and allocate nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: as for the caller.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        LIVE.set(LIVE.get() - layout.size() as isize);
        // SAFETY: as for the caller.
        unsafe { System.dealloc(at, layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size);
        LIVE.set(LIVE.get() - layout.size() as isize);
        // SAFETY: as for the caller.
        unsafe { System.realloc(at, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The allocations and the bytes of one call.
fn cost<T>(call: impl FnOnce() -> T) -> ((usize, usize), T) {
    let before = COUNT.get();
    let result = call();
    let after = COUNT.get();
    ((after.0 - before.0, after.1 - before.1), result)
}

const SMALL: u32 = 2_000;
const LARGE: u32 = 2_000_000;

fn document(len: u32) -> Text {
    let line = "正文 text\n";
    let count = len as usize / line.chars().count();
    Text::try_from(line.repeat(count).as_str()).unwrap()
}

fn typed(len: u32, at: u32) -> Changes {
    let splice = Splice {
        at: Pos(at),
        len: 0,
        text: "字".into(),
    };
    Changes::from_splices(len, &[splice]).unwrap()
}

#[test]
fn a_key_copies_one_path_of_the_text() {
    let costs = [SMALL, LARGE].map(|len| {
        let host = document(len);
        // The first key after an answer finds every node shared.
        let (copy, mut view) = cost(|| host.clone());
        assert_eq!(copy, (0, 0));
        let changes = typed(view.len(), view.len() / 2);
        cost(|| view.apply(&changes).unwrap()).0
    });
    let [small, large] = costs;
    assert!(large.0 <= small.0 + 12, "allocations {small:?}, {large:?}");
    // 2,000,000 scalars are more than 3 MB.
    assert!(large.1 <= 64 * 1024, "bytes {small:?}, {large:?}");
}

fn name(run: u32, offset: u32) -> Name {
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(&run.to_le_bytes());
    let run = RunId(bytes);
    Name { run, offset }
}

/// Names for `len` scalars that came in runs of `each`.
fn named(len: u32, each: u32) -> Names {
    let runs = (0..len.div_ceil(each)).map(|run| {
        let len = each.min(len - run * each);
        NameRun::new(name(run, 0), len).unwrap()
    });
    Names::new(runs).unwrap()
}

/// The runs beside the host's text cost by their number, not by the length of
/// the document.
#[test]
fn names_cost_by_the_run() {
    assert_eq!(size_of::<NameRun>(), 40);
    let live = |each: u32| {
        let before = LIVE.get();
        let names = named(100_000, each);
        let live = LIVE.get() - before;
        assert_eq!(names.len(), 100_000);
        live as usize
    };
    // Every scalar an op of its own, ten scalars an op, and one import.
    let costs = [1, 10, 100_000].map(live);
    println!("names of 100,000 scalars: {costs:?} bytes");
    assert!(costs[0] <= 4_200_000, "{costs:?}");
    assert!(costs[1] <= 420_000, "{costs:?}");
    assert!(costs[2] <= 1_000, "{costs:?}");
}

/// One answer writes the runs around it and a new list of chunks, which has one
/// entry for 64 runs.
#[test]
fn a_step_does_not_see_the_length() {
    let costs = [SMALL, LARGE].map(|len| {
        let base = document(len);
        let len = base.len();
        let mut confirmed = Confirmed::new(base, named(len, 10)).unwrap();
        let shown = typed(len, 100);
        let queued = typed(len + 1, 101);
        let mut report = Builder::new(len);
        report.insert(Pos(100), "字", name(u32::MAX, 0)).unwrap();
        report.delete(Pos(len / 2), 30).unwrap();
        let other = name(u32::MAX - 1, 0);
        report.insert(Pos(40), "someone else", other).unwrap();
        let report = report.finish().unwrap();
        let names = [NameRun::new(name(u32::MAX, 0), 1).unwrap()];
        let (one, step) = cost(|| confirmed.take(&shown, &names, &report).unwrap());
        let (two, over) = cost(|| rebase(&queued, &step, First::Queued).unwrap());
        let (three, _) = cost(|| step.then(&over.queued).unwrap());
        let (map, _) = cost(|| over.step.map(Pos(102), Role::Caret));
        assert_eq!(map, (0, 0));
        (one, [two, three])
    });
    let [(small, algebra), (large, same)] = costs;
    assert_eq!(algebra, same);
    println!("one answer: {small:?}, {large:?}");
    assert!(large.0 <= small.0 + 24, "allocations {small:?}, {large:?}");
    // 2,000,000 scalars in 200,000 runs are 8 MB of names.
    assert!(large.1 <= 256 * 1024, "bytes {small:?}, {large:?}");
}

/// What the editor does with a key that goes on in the open batch, with one
/// that begins an edit, and with the answer to an edit.
#[test]
fn the_editor_does_not_see_the_length() {
    let costs = [SMALL, LARGE].map(|len| {
        let text = document(len);
        let len = text.len();
        let start = Start::new(Revision(0), text, named(len, 10));
        let mut editor = Editor::open(start, 0).unwrap();
        editor.select(0, Selection::caret(Pos(100)));
        let (first, _) = cost(|| editor.insert(0, "字").unwrap());
        for _ in 0..200 {
            editor.insert(0, "字").unwrap();
        }
        let (next, _) = cost(|| editor.insert(0, "字").unwrap());
        let (idle, _) = cost(|| (editor.next_call(), editor.selection()));
        assert_eq!(idle, (0, 0));
        // The batch has 603 bytes by now, and a key does not copy them.
        assert!(next.1 < 512, "{next:?}");
        editor.end_step(0);
        let requests = editor.requests();
        let [Request::Submit { edit, .. }] = requests[..] else {
            panic!("one edit");
        };
        editor.insert(0, "x").unwrap();
        let mut report = Builder::new(len);
        let own = "字".repeat(202);
        report.insert(Pos(100), &own, name(u32::MAX, 0)).unwrap();
        let event = HostEvent::Changed {
            from: Revision(0),
            to: Revision(1),
            changes: report.finish().unwrap(),
            answer: Some(Answer {
                edit,
                names: vec![NameRun::new(name(u32::MAX, 0), 202).unwrap()],
                place: None,
            }),
        };
        let (answer, step) = cost(|| editor.take(0, event));
        assert!(step.is_identity());
        [first, next, answer]
    });
    let [small, large] = costs;
    println!("a first key, a next one, an answer: {small:?}, {large:?}");
    for (small, large) in small.into_iter().zip(large) {
        assert!(large.0 <= small.0 + 24, "allocations {small:?}, {large:?}");
        // The document has more than 3 MB, and 8 MB of names.
        assert!(large.1 <= 256 * 1024, "bytes {small:?}, {large:?}");
    }
}

#[test]
fn moving_by_clusters_allocates_nothing() {
    let text = document(LARGE);
    let middle = Pos(text.len() / 2);
    let (moved, _) = cost(|| {
        let next = text.next_grapheme(middle);
        (text.prev_grapheme(next), text.is_grapheme_boundary(next))
    });
    assert_eq!(moved, (0, 0));
    // These words are on short lines, also in the larger document.
    let (word, _) = cost(|| (text.next_word_end(middle), text.prev_word_start(middle)));
    assert!(word.1 < 16 * 1024, "{word:?}");
}

/// Keep the same text and split it into sixteen times as many edits.
/// Joining a growing prefix copies it once for every later edit.
#[test]
fn putting_back_a_long_draft_joins_neighbours() {
    use deve_editor::{Code, Half, Then};

    let [few, many] = [16, 256].map(|edits| {
        const BYTES: usize = 1 << 20;
        let mut start = Start::new(Revision(0), document(0), named(0, 1));
        start.max_edit = BYTES / edits;
        start.backups = false;
        let part = "x".repeat(start.max_edit);
        let mut editor = Editor::open(start, 0).unwrap();
        for _ in 0..edits {
            editor.insert(0, &part).unwrap();
        }
        editor.end_step(0);
        let [Request::Submit { edit, .. }] = editor.requests()[..] else {
            panic!("first edit");
        };
        editor.take(
            0,
            HostEvent::Refused {
                edit,
                code: Code::from("no"),
                then: Then::Draft,
            },
        );
        let id = editor.drafts()[0].id();
        let ((_, bytes), step) = cost(|| editor.put_back(0, id, Half::Rest).unwrap());
        assert_eq!(step.inserted_len() as usize, BYTES);
        assert_eq!(editor.pending().count(), edits);
        bytes
    });
    println!("draft restore, cumulative bytes at 16 and 256 edits: {few}, {many}");
    assert!(many <= 4 * few, "cumulative bytes {few} vs {many}");
}

/// A word deletion in a line of one dot stops at its break. There can be a
/// long stretch without another word on the other side.
#[test]
fn erasing_a_word_reads_only_its_line() {
    for n in [SMALL, LARGE] {
        let dots = ".".repeat(n as usize);
        for (source, at, to, direction) in [
            (format!(".\n{dots}"), 0, 1, Direction::Forward),
            (format!("{dots}\r\n."), n + 3, n + 2, Direction::Back),
        ] {
            let text = Text::try_from(source.as_str()).unwrap();
            let (used, reached) = cost(|| text.reach(Pos(at), Unit::Word, direction));
            assert_eq!(reached, Pos(to));
            assert!(used.1 < 16 * 1024, "{direction:?} {n} {used:?}");
        }
    }
}

/// Ordinary words in a long paragraph need only their neighbours.
#[test]
fn word_motion_between_spaces_does_not_copy_the_line() {
    let paragraph = "one two ".repeat(25_000);
    let text = Text::try_from(paragraph.as_str()).unwrap();
    let at = Pos(100_000);
    let (used, targets) = cost(|| {
        (
            text.next_word_end(at),
            text.prev_word_start(at),
            text.segment_at(at),
            text.reach(at, Unit::Word, Direction::Forward),
        )
    });
    assert_eq!(
        targets,
        (Pos(100_003), Pos(99_996), at..Pos(100_003), Pos(100_003))
    );
    assert!(used.1 < 16 * 1024, "{used:?}");
}

/// The caller may give the same string at many places. Refusing it takes no
/// copy of those strings or of the text they would have made.
#[test]
fn a_refused_command_does_not_copy_its_replacements() {
    let text = "x".repeat(8192);
    let edits = vec![(Byte(0)..Byte(0), text.as_str()); 32];
    for refused in [InputError::TooLarge, InputError::Full, InputError::ReadOnly] {
        let mut start = Start::new(Revision(0), Text::default(), Names::new([]).unwrap());
        match refused {
            InputError::TooLarge => start.max_edit = 1,
            InputError::Full => start.max_pending = 1,
            InputError::ReadOnly => start.access = Access::ReadOnly("offline".into()),
            _ => unreachable!(),
        }
        let mut editor = Editor::open(start, 0).unwrap();
        for caret in [CaretTo::Carried, CaretTo::Behind] {
            let (used, result) = cost(|| editor.apply(0, 0, &edits, caret));
            assert_eq!(result, Err(refused));
            assert!(used.1 < 8 * 1024, "{refused:?} {caret:?} {used:?}");
        }
        assert!(editor.view().is_empty());
        assert!(!editor.can_undo());
        assert!(editor.requests().is_empty());
    }
}

#[test]
fn a_refused_paste_does_not_copy_the_clipboard() {
    let mut start = Start::new(Revision(0), Text::default(), Names::new([]).unwrap());
    start.max_edit = 1;
    let mut editor = Editor::open(start, 0).unwrap();
    let text = "x".repeat(8192);
    let (used, result) = cost(|| editor.paste(0, &text));
    assert_eq!(result, Err(InputError::TooLarge));
    assert!(used.1 < text.len(), "{used:?}");
}

/// A word step in a preview passes a hidden address of many short words. The
/// text around the caret is longer than a chunk of the rope, so each look at it
/// is a copy. One key takes at most three, however many words are hidden.
#[cfg(feature = "layout")]
#[test]
fn a_word_step_reads_a_hidden_address_a_few_times() {
    use deve_editor::Motion;
    for words in [2_000, 50_000] {
        for (behind, direction) in [("\n\nb", Direction::Forward), (" b", Direction::Back)] {
            let source = format!("[a]({}z){behind}", "a/".repeat(words));
            let text = Text::try_from(source.as_str()).unwrap();
            let end = text.end();
            let run = NameRun::new(name(1, 0), text.len()).unwrap();
            let names = Names::new([run]).unwrap();
            let mut editor = Editor::open(Start::new(Revision(0), text, names), 0).unwrap();
            // Beside the shown `a`, by the name on the other side of the step.
            let (at, to) = match direction {
                Direction::Forward => (Pos(2), end..=end),
                Direction::Back => (Pos(end.0 - 2), Pos(0)..=Pos(1)),
            };
            let mut pane = pane::Pane::new(&mut editor, deve_render::Mode::Preview);
            for extend in [false, true] {
                editor.select(0, Selection::caret(at));
                let stamp = pane.update(&mut editor);
                let step = Motion::Word(direction);
                let (used, moved) =
                    cost(|| editor.move_visual(0, &pane.view, &stamp, step, extend));
                moved.unwrap();
                assert!(
                    to.contains(&editor.selection().head),
                    "{direction:?} {words}"
                );
                let looks = used.1 as f64 / source.len() as f64;
                assert!(
                    (0.9..3.5).contains(&looks),
                    "{direction:?} {words} {used:?}"
                );
            }
        }
    }
}
