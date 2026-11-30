//! A counting global allocator: live and peak heap bytes.
//!
//! This module is the only place in the crate where the workspace's
//! `unsafe_code = "deny"` is lifted. It forwards every call to
//! [`std::alloc::System`] and only adds bookkeeping, so the allocation
//! behaviour of the measured code is unchanged apart from two relaxed atomic
//! operations per call.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Bytes currently allocated through the global allocator.
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// Highest value of `LIVE` since start or the last [`reset_peak`].
static PEAK: AtomicUsize = AtomicUsize::new(0);
/// Highest value of `LIVE` since the process started. Never reset, so a
/// window reset ([`reset_peak`]) cannot lose the whole-run peak (B6).
static RUN_PEAK: AtomicUsize = AtomicUsize::new(0);

/// The counting allocator. Installed as the global allocator of this crate
/// (and so of every binary and test that links it).
pub struct Counting;

#[inline]
fn add(bytes: usize) {
    let now = LIVE.fetch_add(bytes, Relaxed) + bytes;
    PEAK.fetch_max(now, Relaxed);
    RUN_PEAK.fetch_max(now, Relaxed);
}

#[inline]
fn sub(bytes: usize) {
    LIVE.fetch_sub(bytes, Relaxed);
}

// SAFETY: every method forwards its arguments unchanged to `System`, which
// implements `GlobalAlloc`, so the layout and pointer contracts of the trait
// are exactly those `System` already upholds. The counters are atomics and
// never influence the returned pointers.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract for
        // `layout`, which is passed on untouched.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            add(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as in `alloc`.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            add(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller guarantees `ptr` was allocated by this allocator
        // (that is, by `System`) with `layout`.
        unsafe { System.dealloc(ptr, layout) };
        sub(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller guarantees `ptr` was allocated here with
        // `layout` and that `new_size` is valid, as `GlobalAlloc::realloc`
        // requires; both are passed on untouched.
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            // On failure (null) the old block stays valid, so nothing is
            // recounted; on success only the size delta moves.
            if new_size >= layout.size() {
                add(new_size - layout.size());
            } else {
                sub(layout.size() - new_size);
            }
        }
        new_ptr
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Bytes currently allocated.
pub fn live_bytes() -> usize {
    LIVE.load(Relaxed)
}

/// Highest live byte count since the process started or since the last
/// [`reset_peak`].
pub fn peak_bytes() -> usize {
    PEAK.load(Relaxed)
}

/// Highest live byte count since the process started. Unlike
/// [`peak_bytes`], [`reset_peak`] does not affect it.
pub fn run_peak_bytes() -> usize {
    RUN_PEAK.load(Relaxed)
}

/// Sets the peak to the current live byte count, so the next
/// [`peak_bytes`] covers only what happens from now on.
///
/// **Approximate across threads.** The load and the store are two atomic
/// operations: an allocation by another thread between them can be
/// overwritten by an older live count. The second `fetch_max` restores the
/// peak to at least the live count after the store, which bounds the loss
/// to an allocation that was also freed in that window. A window peak is
/// therefore approximate under concurrency; [`run_peak_bytes`] and the
/// process's `VmHWM` are not affected.
pub fn reset_peak() {
    PEAK.store(LIVE.load(Relaxed), Relaxed);
    PEAK.fetch_max(LIVE.load(Relaxed), Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_reset_keeps_the_whole_run_peak() {
        let big = vec![1u8; 64 << 20];
        let at_least = live_bytes();
        drop(std::hint::black_box(big));
        reset_peak();
        assert!(peak_bytes() < at_least, "the window peak was reset");
        assert!(run_peak_bytes() >= at_least, "the whole-run peak was not");
    }
}
