//! What a key and a remote change allocate, by count, in a small and in a large
//! document. No time is measured (D68).
//!
//! The counting allocator needs `unsafe`. It is the only place in the crate.
#![allow(unsafe_code)]

use deve_editor::{Builder, Changes, Pos, Role, Splice, Text, correct, rebase};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    /// Allocations of this thread, and their bytes.
    static COUNT: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

struct Counting;

fn count(bytes: usize) {
    let (calls, all) = COUNT.get();
    COUNT.set((calls + 1, all + bytes));
}

// SAFETY: every call goes to `System` with the arguments it came with. The
// counter is a thread-local without a destructor and allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: as for the caller.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        // SAFETY: as for the caller.
        unsafe { System.dealloc(at, layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size);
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

#[test]
fn the_algebra_does_not_see_the_length() {
    let costs = [SMALL, LARGE].map(|len| {
        let base = document(len);
        let len = base.len();
        let shown = typed(len, 100);
        let queued = typed(len + 1, 101);
        let mut report = Builder::new(len);
        report.insert(Pos(100), "字", Some(0)).unwrap();
        report.delete(Pos(len / 2), 30).unwrap();
        report.insert(Pos(40), "someone else", None).unwrap();
        let report = report.finish().unwrap();
        let (one, found) = cost(|| correct(&base, &shown, &report).unwrap());
        assert!(found.sound);
        let (two, over) = cost(|| rebase(&queued, &found.step).unwrap());
        let (three, _) = cost(|| found.step.then(&over.queued).unwrap());
        let (map, _) = cost(|| over.step.map(Pos(102), Role::Caret));
        assert_eq!(map, (0, 0));
        [one, two, three]
    });
    assert_eq!(costs[0], costs[1]);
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
    // The word rules take one string: a window, never the text.
    let (word, _) = cost(|| (text.next_word_end(middle), text.prev_word_start(middle)));
    assert!(word.1 < 16 * 1024, "{word:?}");
}
