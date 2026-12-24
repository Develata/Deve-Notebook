//! `Frontier::heap_bytes` against the allocator.
#![allow(unsafe_code)] // GlobalAlloc requires unsafe delegation to the system allocator.

use deve_model::{Frontier, OpId};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

thread_local! {
    static LIVE: Cell<isize> = const { Cell::new(0) };
}

struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;

// SAFETY: both methods forward the pointer and layout contracts unchanged to
// System. The counter is this thread's own and needs no allocation.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.set(LIVE.get() + layout.size() as isize);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.set(LIVE.get() - layout.size() as isize);
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn freed(set: Frontier) -> usize {
    let before = LIVE.get();
    drop(set);
    usize::try_from(before - LIVE.get()).expect("a drop frees")
}

/// Names that arrive in order, in reverse and scattered, and a clone of each.
#[test]
fn a_frontiers_bound_covers_what_it_frees() {
    let name = |i: u64| {
        let mut id = [0; 32];
        id[..8].copy_from_slice(&i.to_be_bytes());
        OpId(id)
    };
    for n in 0..200u64 {
        let orders: [Vec<u64>; 3] = [
            (0..n).collect(),
            (0..n).rev().collect(),
            (0..n)
                .map(|i| i.wrapping_mul(0x9e37_79b9_7f4a_7c15))
                .collect(),
        ];
        for order in orders {
            let set: Frontier = order.into_iter().map(name).collect();
            for set in [set.clone(), set] {
                let bound = set.heap_bytes();
                let held = freed(set);
                assert!(held <= bound, "{n} names hold {held}, over {bound}");
            }
        }
    }
}
