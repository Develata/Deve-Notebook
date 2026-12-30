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
use std::{
    io,
    pin::Pin,
    sync::atomic::Ordering::Relaxed,
    task::{Context, Poll},
};
use support::*;
use tokio::io::{AsyncRead, ReadBuf};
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
        let limits = HostLimits::default();
        samples.push((i, peak, retained));
        // One read allocation and one fragment collector. Each held
        // message may additionally pin an entire previous allocation.
        let extra = held.len() * (2 * MAX + 128 * 1024);
        assert!(
            peak <= (limits.inbound_bytes() + limits.growth_bytes()) as usize + extra,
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

/// A quiet peer costs no more than a new one, whatever it has said before.
fn resting() {
    use deve_model::wire::{Bytes, sync::*};
    use deve_protocol::sync::Socket;
    let long = Push::Data {
        binding: [1; 32],
        lane: EndPoint::Dialler,
        m: 1,
        reply: None,
        body: Body::Part {
            page: 0,
            index: 0,
            bytes: Bytes(vec![7; PART]),
        },
    };
    // What the pipe itself holds stays small beside a message.
    let (a, b) = tokio::io::duplex(1024);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let uri = "ws://localhost/sync";
    let (a, b) = runtime.block_on(futures_util::future::join(
        Socket::upgrade(a, false, uri),
        Socket::upgrade(b, true, uri),
    ));
    let (mut a, mut b) = (a.unwrap(), b.unwrap());
    let new = LIVE.load(Relaxed);
    runtime.block_on(async {
        for _ in 0..3 {
            a.start(&long).unwrap();
            let (sent, got) = futures_util::future::join(
                std::future::poll_fn(|cx| a.poll_flush(cx)),
                std::future::poll_fn(|cx| b.poll_read(cx)),
            )
            .await;
            sent.unwrap();
            assert_eq!(got.unwrap(), long);
        }
        // Only a read that finds nothing shows that the codec holds nothing.
        for s in [&mut a, &mut b] {
            std::future::poll_fn(|cx| {
                assert!(s.poll_read(cx).is_pending());
                Poll::Ready(())
            })
            .await
        }
    });
    let grown = LIVE.load(Relaxed) - new;
    let (a, b) = runtime.block_on(futures_util::future::join(a.rest(), b.rest()));
    let left = LIVE.load(Relaxed) - new;
    eprintln!("resting: grown={grown} left={left}");
    assert!(grown > 2 * PART, "{grown}");
    assert!(left <= 4096, "{left}");
    drop((a, b));
}

/// Gives the codec `step` bytes a poll, so that it waits mid-message.
struct Trickle<'a> {
    data: &'a [u8],
    step: usize,
    ready: bool,
}

impl AsyncRead for Trickle<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if !std::mem::replace(&mut self.ready, false) {
            self.ready = true;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let n = self.step.min(self.data.len()).min(buf.remaining());
        let (now, later) = self.data.split_at(n);
        buf.put_slice(now);
        self.data = later;
        Poll::Ready(Ok(()))
    }
}

/// What one connection keeps between polls, the message in its hand included, is
/// within its reservation, and no poll's peak passes that and the block reserved
/// once.
fn waiting(read: usize, case: &str, steps: &[Step], step: usize) {
    let mut input = Vec::new();
    for s in steps {
        for offset in (0..s.size).step_by(s.fragment) {
            let n = s.fragment.min(s.size - offset);
            frame(&mut input, offset == 0, offset + n == s.size, n);
        }
    }
    let limits = HostLimits::default();
    let before = LIVE.load(Relaxed);
    let io = Trickle {
        data: &input,
        step,
        ready: false,
    };
    let mut ws = WebSocketStream::from_raw_socket(
        tokio::io::join(io, tokio::io::sink()),
        Role::Server,
        Some(config(read)),
    )
    .now_or_never()
    .unwrap();
    let mut cx = Context::from_waker(futures_util::task::noop_waker_ref());
    let (mut kept, mut peak) = (0, 0);
    for s in steps {
        // A poll takes at least one byte of the input, or says it waits.
        let mut polls = 2 * input.len() + 2;
        loop {
            polls = polls.checked_sub(1).expect("the codec stopped reading");
            PEAK.store(LIVE.load(Relaxed), Relaxed);
            let next = ws.next().poll_unpin(&mut cx);
            peak = peak.max(PEAK.load(Relaxed) - before);
            match next {
                Poll::Pending => kept = kept.max(LIVE.load(Relaxed) - before),
                Poll::Ready(Some(Ok(Message::Text(text)))) => {
                    assert_eq!(text.len(), s.size);
                    // In hand while the host decodes it.
                    kept = kept.max(LIVE.load(Relaxed) - before);
                    break;
                }
                Poll::Ready(other) => panic!("{other:?}"),
            }
        }
    }
    drop(ws);
    // Before printing: captured output is an allocation too.
    assert_eq!(LIVE.load(Relaxed), before);
    eprintln!("{read} {case} step={step} kept={kept} peak={peak}");
    assert!(kept as u64 <= limits.inbound_bytes(), "{case} {kept}");
    assert!(
        peak as u64 <= limits.inbound_bytes() + limits.growth_bytes(),
        "{case} {peak}"
    );
}

#[test]
fn inbound_storage() {
    resting();
    for read in [16384, 4096] {
        for step in [1448, 16384] {
            let big = whole(MAX);
            waiting(read, "whole", &[big, big], step);
            for fragment in [MAX - 1, MAX / 2 + 1, 65536] {
                let cut = Step { fragment, ..big };
                waiting(read, "fragments", &[cut, cut], step);
                waiting(read, "warm fragments", &[whole(MAX - 65536), cut], step);
            }
        }
    }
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
