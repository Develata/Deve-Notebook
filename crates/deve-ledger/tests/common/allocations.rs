//! Per-thread deltas, so parallel tests and background I/O do not contribute.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

#[derive(Clone, Copy, Default, Debug)]
pub struct Counts {
    pub allocations: usize,
    pub bytes: usize,
    pub frees: usize,
    pub live: usize,
    pub peak: usize,
    pub last: Option<Layout>,
}

thread_local! {
    static COUNTS: Cell<Counts> = const { Cell::new(Counts { allocations: 0, bytes: 0, frees: 0, live: 0, peak: 0, last: None }) };
    static FILTER: Cell<Option<[Layout; 2]>> = const { Cell::new(None) };
}

pub fn snapshot() -> Counts {
    COUNTS.get()
}

/// Isolate two allocation layouts from unrelated work on this test thread.
#[allow(dead_code)]
pub fn with_layouts<T>(layouts: [Layout; 2], run: impl FnOnce() -> T) -> (T, Counts) {
    let previous = FILTER.replace(Some(layouts));
    let before = COUNTS.replace(Counts::default());
    let result = run();
    let counts = COUNTS.replace(before);
    FILTER.set(previous);
    (result, counts)
}

fn tracked(layout: Layout) -> bool {
    FILTER.get().is_none_or(|layouts| layouts.contains(&layout))
}

#[allow(dead_code)] // Shared with binaries that only count calls.
pub fn start_peak() -> usize {
    let mut counts = COUNTS.get();
    counts.peak = counts.live;
    COUNTS.set(counts);
    counts.live
}

struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;

// SAFETY: delegate each pointer and layout unchanged. The counter is const TLS
// with no destructor. Updates neither allocate nor panic. GlobalAlloc's default
// realloc and alloc_zeroed use these same methods.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !tracked(layout) {
            return unsafe { System.alloc(layout) };
        }
        let mut counts = COUNTS.get();
        counts.last = Some(layout);
        counts.live = counts.live.wrapping_add(layout.size());
        counts.peak = counts.peak.max(counts.live);
        counts.allocations = counts.allocations.wrapping_add(1);
        counts.bytes = counts.bytes.wrapping_add(layout.size());
        COUNTS.set(counts);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if !tracked(layout) {
            return unsafe { System.dealloc(ptr, layout) };
        }
        let mut counts = COUNTS.get();
        counts.live = counts.live.wrapping_sub(layout.size());
        counts.frees = counts.frees.wrapping_add(1);
        COUNTS.set(counts);
        unsafe { System.dealloc(ptr, layout) }
    }
}
