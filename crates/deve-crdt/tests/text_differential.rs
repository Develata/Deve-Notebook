//! The Phase 1a main gate: the FugueMax reference interpreter (W1) and the
//! Eg-walker replay (W2), written independently, produce the same
//! `(CharId, value, author)` sequence on random multi-replica histories,
//! after every event and in several causal delivery orders.
//!
//! Added at integration by Claude (`docs/work/1a.md`). Neither writer saw
//! the other's code.

mod common;

use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica};
use deve_model::{ActorId, Frontier, OpId, TextEvent, TextOp};
use proptest::prelude::*;
use proptest::test_runner::{Config, FileFailurePersistence, RngSeed};
use std::collections::BTreeSet;

/// One generated step: which replica acts, what it does, and seeds for the
/// position, length and text.
#[derive(Clone, Debug)]
struct Step {
    replica: u8,
    kind: u8,
    pos: u32,
    len: u8,
    text: Vec<u8>,
}

const ALPHABET: [char; 8] = ['a', 'b', 'c', 'é', '中', '😀', '\u{301}', ' '];

fn step() -> impl Strategy<Value = Step> {
    (
        any::<u8>(),
        0u8..10,
        any::<u32>(),
        any::<u8>(),
        prop::collection::vec(any::<u8>(), 1..=3),
    )
        .prop_map(|(replica, kind, pos, len, text)| Step {
            replica,
            kind,
            pos,
            len,
            text,
        })
}

/// A replica during generation: what it knows, its reference state, and its
/// heads.
struct Sim {
    known: BTreeSet<OpId>,
    doc: ReferenceText,
}

/// Op IDs are a bijection of the creation counter (multiplication by an odd
/// constant mod 2^64), so ID order is unrelated to creation order.
fn op_id(counter: u64) -> OpId {
    OpId::from_u64(counter.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

/// Turns steps into a valid history: each edit is made by one replica
/// against its own current version; merges copy another replica's events.
/// Returns the events in creation order, which is a causal order.
fn history(replicas: usize, steps: &[Step]) -> Vec<TextEvent> {
    let mut sims: Vec<Sim> = (0..replicas)
        .map(|_| Sim {
            known: BTreeSet::new(),
            doc: ReferenceText::default(),
        })
        .collect();
    let mut events: Vec<TextEvent> = Vec::new();
    for s in steps {
        let r = usize::from(s.replica) % replicas;
        if s.kind >= 7 && replicas > 1 {
            // Merge: replica r learns everything replica `from` knows.
            let from = (r + 1 + usize::from(s.len) % (replicas - 1)) % replicas;
            let learn: Vec<TextEvent> = events
                .iter()
                .filter(|e| sims[from].known.contains(&e.id) && !sims[r].known.contains(&e.id))
                .cloned()
                .collect();
            for e in learn {
                sims[r].doc.apply(&e).expect("creation order is causal");
                sims[r].known.insert(e.id);
            }
            continue;
        }
        let heads: Frontier = {
            let known = &sims[r].known;
            let parents: BTreeSet<OpId> = events
                .iter()
                .filter(|e| known.contains(&e.id))
                .flat_map(|e| e.text_parents.iter().copied())
                .collect();
            known
                .iter()
                .filter(|id| !parents.contains(id))
                .copied()
                .collect()
        };
        let visible = u32::try_from(sims[r].doc.visible().len()).unwrap();
        let op = if s.kind >= 5 && visible > 0 {
            let pos = s.pos % visible;
            let len = 1 + u32::from(s.len) % (visible - pos).min(3);
            TextOp::Delete { pos, len }
        } else {
            let text: String = s
                .text
                .iter()
                .map(|b| ALPHABET[usize::from(*b) % ALPHABET.len()])
                .collect();
            TextOp::Insert {
                pos: s.pos % (visible + 1),
                text,
            }
        };
        let event = TextEvent {
            id: op_id(events.len() as u64),
            author: ActorId::from_u64(r as u64 + 1),
            text_parents: heads,
            auth_deps: Frontier::root(),
            op,
        };
        sims[r]
            .doc
            .apply(&event)
            .expect("generated against its own version");
        sims[r].known.insert(event.id);
        events.push(event);
    }
    events
}

/// A causal delivery order other than creation order, chosen by `seed`:
/// repeatedly pick one of the ready events.
fn shuffled_order(events: &[TextEvent], mut seed: u64) -> Vec<usize> {
    let mut placed: BTreeSet<OpId> = BTreeSet::new();
    let mut left: Vec<usize> = (0..events.len()).collect();
    let mut out = Vec::with_capacity(events.len());
    while !left.is_empty() {
        let ready: Vec<usize> = left
            .iter()
            .copied()
            .filter(|&i| events[i].text_parents.iter().all(|p| placed.contains(p)))
            .collect();
        // xorshift64; fixed per case, so the order is reproducible.
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let pick = ready[(seed % ready.len() as u64) as usize];
        placed.insert(events[pick].id);
        left.retain(|&i| i != pick);
        out.push(pick);
    }
    out
}

/// Applies `order` to a fresh reference and a fresh Eg-walker replica (both
/// modes) and compares the full visible sequences after every event.
fn compare(events: &[TextEvent], order: &[usize]) {
    let mut reference = ReferenceText::default();
    let mut optimized = EgWalkerText::new();
    let mut plain = EgWalkerText::without_optimizations();
    for (step, &i) in order.iter().enumerate() {
        let e = &events[i];
        reference.apply(e).unwrap();
        optimized.apply(e).unwrap();
        plain.apply(e).unwrap();
        let want = reference.visible();
        assert_eq!(
            optimized.visible(),
            want,
            "optimized, order {order:?}, step {step}"
        );
        assert_eq!(
            plain.visible(),
            want,
            "unoptimized, order {order:?}, step {step}"
        );
    }
}

fn config() -> Config {
    Config {
        cases: 384,
        rng_seed: RngSeed::Fixed(0x1a_d1ff_0001),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/text_differential.txt"
        )))),
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn reference_and_egwalker_agree(
        replicas in 2usize..=5,
        steps in prop::collection::vec(step(), 1..=40),
        seed in 1u64..,
    ) {
        let events = history(replicas, &steps);
        let creation: Vec<usize> = (0..events.len()).collect();
        compare(&events, &creation);
        for k in 0..3 {
            compare(&events, &shuffled_order(&events, seed.wrapping_add(k)));
        }
    }
}

/// The shared paper fixtures, through both implementations side by side.
#[test]
fn fixtures_agree() {
    for fixture in common::text_fixtures::text_fixtures() {
        for order in common::order::delivery_orders(&fixture.events, 2_000) {
            compare(&fixture.events, &order);
        }
    }
}

/// The generator must produce what the gate is about: concurrent edits,
/// merges (events with several parents), deletes and multi-head results.
/// Builds 300 histories from a fixed xorshift stream, checks the rates, and
/// runs the comparison on them too.
#[test]
fn generator_covers_concurrency_merges_and_deletes() {
    let mut x: u64 = 0x5eed_1a00_0000_0001;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let (mut merged, mut deleted, mut multi_head, total) = (0, 0, 0, 300);
    for _ in 0..total {
        let replicas = 2 + (next() % 4) as usize;
        let steps: Vec<Step> = (0..1 + next() % 40)
            .map(|_| Step {
                replica: next() as u8,
                kind: (next() % 10) as u8,
                pos: next() as u32,
                len: next() as u8,
                text: (0..1 + next() % 3).map(|_| next() as u8).collect(),
            })
            .collect();
        let events = history(replicas, &steps);
        if events.iter().any(|e| e.text_parents.len() > 1) {
            merged += 1;
        }
        if events.iter().any(|e| matches!(e.op, TextOp::Delete { .. })) {
            deleted += 1;
        }
        let parents: BTreeSet<OpId> = events
            .iter()
            .flat_map(|e| e.text_parents.iter().copied())
            .collect();
        if events.iter().filter(|e| !parents.contains(&e.id)).count() > 1 {
            multi_head += 1;
        }
        let creation: Vec<usize> = (0..events.len()).collect();
        compare(&events, &creation);
        compare(&events, &shuffled_order(&events, next() | 1));
    }
    assert!(merged * 2 >= total, "merges in {merged}/{total}");
    assert!(deleted * 2 >= total, "deletes in {deleted}/{total}");
    assert!(
        multi_head * 2 >= total,
        "multiple heads in {multi_head}/{total}"
    );
    eprintln!("merged {merged}, deleted {deleted}, multi-head {multi_head} of {total}");
}
