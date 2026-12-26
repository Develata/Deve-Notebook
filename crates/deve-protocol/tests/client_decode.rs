//! A full document push through the decoder the protocol client calls.
//! Count requested heap bytes for this shape in an isolated executable.
//! This is not a bound for every message, codec storage or process RSS.
#![allow(unsafe_code)]
#[path = "support/counting.rs"]
mod counting;
use counting::{LIVE, PEAK};
use deve_model::{
    json::{Encode, Incoming, Outgoing, incoming},
    wire::*,
};
use deve_protocol::limits::HostLimits;
use std::sync::atomic::Ordering::Relaxed;

fn deletes(n: usize) -> String {
    let push = Push::StreamPart(StreamPart {
        subscription: 1,
        message: 1,
        part: 0,
        content: ChangeContent::Text(vec![
            TextChange::Delete(DeletePayload { pos: 0, len: 1 });
            n
        ]),
    });
    Outgoing::Push(&push).to_json()
}

#[test]
fn count_a_message_of_the_shortest_text_changes() {
    let budget = HostLimits::default().wire.message_bytes as usize;
    assert_eq!(budget, 2 << 20);
    let one = deletes(1).len();
    let step = deletes(2).len() - one;
    let n = 1 + (budget - one) / step;
    let mut text = deletes(n);
    assert!(text.len() <= budget && text.len() + step > budget);
    text.extend(std::iter::repeat_n(' ', budget - text.len()));
    assert_eq!(text.len(), budget);
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let Incoming::Push(Push::StreamPart(part)) = incoming(&text).unwrap() else {
        panic!("expected document part")
    };
    let ChangeContent::Text(changes) = part.content else {
        panic!("expected text")
    };
    let peak = PEAK.load(Relaxed) - before;
    let live = LIVE.load(Relaxed) - before;
    let expected = n * size_of::<TextChange>();
    assert_eq!(changes.len(), n);
    assert_eq!(changes.capacity(), n);
    assert_eq!(live, expected);
    assert!(
        peak <= expected + 4096,
        "an extra materialisation, peak {peak} for {expected}"
    );
    drop(changes);
    assert_eq!(LIVE.load(Relaxed), before);
    eprintln!("document push bytes {budget}, deletes {n}, live {live}, peak {peak}");
}
