//! Requested bytes above baseline, including both allocations during growth.
//! No executor, input allocation or formatting inside the measured operations.
#![allow(unsafe_code)] // The counting allocator delegates to System.
mod support;
use futures_util::{FutureExt, StreamExt};
#[path = "support/counting.rs"]
mod counting;
use counting::{LIVE, PEAK};
use deve_protocol::limits::HostLimits;
use futures_util::SinkExt;
use std::sync::atomic::Ordering::Relaxed;
use support::*;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Error, Message, protocol::Role},
};
#[derive(Clone, Copy)]
struct Step {
    size: usize,
    fragment: usize,
    keep: bool,
    ping: bool,
}
fn whole(size: usize) -> Step {
    Step {
        size,
        fragment: size,
        keep: false,
        ping: false,
    }
}

fn probe(read: usize, case: &str, steps: &[Step]) {
    let mut input = Vec::new();
    for s in steps {
        for offset in (0..s.size).step_by(s.fragment) {
            let n = s.fragment.min(s.size - offset);
            if s.ping && offset == s.fragment {
                input.extend([0x89, 0x81, 0, 0, 0, 0, 42]);
            }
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
        if s.ping && s.fragment < s.size {
            assert!(matches!(
                ws.next().now_or_never().unwrap().unwrap(),
                Ok(Message::Ping(_))
            ));
            ws.flush().now_or_never().unwrap().unwrap();
        }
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
        assert!(
            peak <= HostLimits::default().inbound_bytes() as usize + extra,
            "{case}[{i}] {peak}"
        );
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
        let mut seed = 0x98765432u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize
        };
        for _ in 0..8 {
            let mut steps = Vec::new();
            for _ in 0..5 {
                let size = MAX - next() % 65536;
                let fragment = match next() % 4 {
                    0 => size - 1,
                    1 => 100 + next() % read,
                    2 => size,
                    _ => 1 + next() % (size - 1),
                };
                steps.push(Step {
                    fragment,
                    ping: true,
                    ..whole(size)
                });
                if next() & 0x100 != 0 {
                    steps.push(whole(1 + next() % 125));
                }
            }
            probe(read, "seeded", &steps);
        }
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
