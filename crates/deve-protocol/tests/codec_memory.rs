//! Requested bytes above baseline, including both allocations during growth.
//! No executor, input allocation or formatting inside the measured operations.
#![allow(unsafe_code)] // The counting allocator delegates to System.
mod support;
use futures_util::{FutureExt, StreamExt};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};
use support::*;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Error, Message, protocol::Role},
};
struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: Forward pointers and layouts unchanged. The default realloc
// allocates before freeing, so the peak includes both allocations.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
            PEAK.fetch_max(live, Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[derive(Clone, Copy)]
struct Step {
    size: usize,
    fragment: usize,
    keep: bool,
}
fn whole(size: usize) -> Step {
    Step {
        size,
        fragment: size,
        keep: false,
    }
}

fn probe(read: usize, case: &str, steps: &[Step]) {
    let mut input = Vec::new();
    for s in steps {
        for offset in (0..s.size).step_by(s.fragment) {
            let n = s.fragment.min(s.size - offset);
            frame(&mut input, offset == 0, offset + n == s.size, n);
        }
    }
    let mut held = Vec::with_capacity(steps.len());
    let mut samples = Vec::with_capacity(steps.len());
    let before = LIVE.load(Relaxed);
    let live = || LIVE.load(Relaxed) - before;
    PEAK.store(before, Relaxed);
    let mut ws = WebSocketStream::from_raw_socket(
        tokio::io::join(input.as_slice(), tokio::io::sink()),
        Role::Server,
        Some(config(read)),
    )
    .now_or_never()
    .unwrap();
    assert!((read..=read + 1024).contains(&live()));
    for (i, s) in steps.iter().enumerate() {
        match ws.next().now_or_never().unwrap().unwrap() {
            Ok(Message::Text(text)) => {
                assert_eq!(s.size, text.len());
                assert!(s.size <= MAX && text.bytes().all(|b| b == b'x'));
                if s.keep {
                    held.push(text);
                }
            }
            Err(Error::Capacity(_)) => assert!(s.size > MAX),
            other => panic!("{other:?}"),
        }
        let peak = PEAK.load(Relaxed) - before;
        let retained = live();
        samples.push((i, peak, retained));
        // One read allocation and one fragment collector. Each held
        // message may additionally pin an entire previous allocation.
        let extra = held.len() * (2 * MAX + 128 * 1024);
        assert!(peak <= 11 * 1024 * 1024 + extra);
        let collector = if s.size > MAX && s.fragment < s.size {
            2 * MAX
        } else {
            0
        };
        assert!(retained <= 2 * MAX + 128 * 1024 + collector + extra);
        PEAK.store(LIVE.load(Relaxed), Relaxed);
    }
    let mut released = 0;
    if !held.is_empty() {
        let pinned = live();
        held.clear();
        released = pinned - live();

        assert!(released >= MAX - 65536);
    }
    let remaining = live();
    drop(ws);
    let end = live();
    for (i, peak, retained) in samples {
        eprintln!("{read} {case}[{i}] peak={peak} retained={retained}");
    }
    if released > 0 {
        eprintln!("{read} {case} released={released} remaining={remaining}");
    }
    assert_eq!(end, 0);
}

#[test]
fn inbound_storage() {
    for read in [16384, 4096] {
        let big = whole(MAX);
        let small = whole(32);
        probe(read, "whole", &[big]);
        probe(
            read,
            "large fragments",
            &[Step {
                fragment: MAX - 1,
                ..big
            }],
        );
        // Force a second growth of the read buffer, then a near-maximum
        // collector growth while that larger allocation is retained.
        probe(
            read,
            "warm fragments",
            &[
                whole(MAX - 65536),
                Step {
                    fragment: MAX - 1,
                    ..big
                },
            ],
        );
        probe(read, "tiny fragments", &[Step { fragment: 1, ..big }]);
        probe(read, "small first", &[small, big, big]);
        probe(read, "frame refusal", &[whole(MAX + 1)]);
        probe(
            read,
            "sum refusal",
            &[Step {
                fragment: MAX,
                ..whole(MAX + 1)
            }],
        );
        probe(
            read,
            "pinned small",
            &[
                whole(MAX - 65536),
                Step {
                    keep: true,
                    ..small
                },
                big,
            ],
        );
        probe(
            read,
            "held sequence",
            &[
                Step { keep: true, ..big },
                Step {
                    keep: true,
                    ..small
                },
                big,
            ],
        );
    }
}
