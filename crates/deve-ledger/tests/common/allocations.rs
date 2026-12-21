//! Per-thread deltas, so parallel tests and background I/O do not contribute.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

#[derive(Clone, Copy, Default, Debug)]
pub struct Counts {
    pub allocations: usize,
    pub frees: usize,
}

thread_local! {
    static COUNTS: Cell<Counts> = const { Cell::new(Counts { allocations: 0, frees: 0 }) };
}

pub fn snapshot() -> Counts {
    COUNTS.get()
}

struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;

// SAFETY: delegate each pointer and layout unchanged. The counter is const TLS
// with no destructor. Updates neither allocate nor panic. GlobalAlloc's default
// realloc and alloc_zeroed use these same methods.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut counts = COUNTS.get();
        counts.allocations = counts.allocations.wrapping_add(1);
        COUNTS.set(counts);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let mut counts = COUNTS.get();
        counts.frees = counts.frees.wrapping_add(1);
        COUNTS.set(counts);
        unsafe { System.dealloc(ptr, layout) }
    }
}
