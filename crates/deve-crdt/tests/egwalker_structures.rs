//! Tests aimed at the Phase 1b B2 structures of `EgWalkerText`
//! (`docs/work/1b.md`, B2): the order-statistic B-trees of the internal state
//! and of the document, the run-length document spans, retreat and advance
//! through the keymap, the heap walk between versions, and moving the
//! internal state back when an event is rejected.
//!
//! `EgWalkerText::new` and `EgWalkerText::without_optimizations` share every
//! one of these structures, so their agreement says nothing about them.
//! These tests compare against [`ReferenceText`] instead, run the kernel with
//! B-tree nodes of 3–6 entries (`with_node_capacity`, a test probe) so that
//! small histories reach node splits, cascading splits and root collapse,
//! and build histories with long-lived concurrent branches, which make the
//! internal state large and the moves between versions long.

mod common;

use common::text_fixtures::{del, ins};
use deve_crdt::ReplayError;
use deve_crdt::testkit::{Rng, TextHistoryConfig, random_delivery_order, text_history};
use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, to_string};
use deve_model::TextEvent;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

/// The kernel variants under test: default nodes and tiny nodes, both
/// modes.
fn variants(cap: usize) -> Vec<(String, EgWalkerText)> {
    vec![
        ("optimized".into(), EgWalkerText::new()),
        ("unoptimized".into(), EgWalkerText::without_optimizations()),
        (
            format!("optimized, cap {cap}"),
            EgWalkerText::with_node_capacity(true, cap),
        ),
        (
            format!("unoptimized, cap {cap}"),
            EgWalkerText::with_node_capacity(false, cap),
        ),
    ]
}

/// Applies `order` to the reference and every variant. Compares the full
/// visible sequences every `every` events and at the end, and checks every
/// variant's invariants at the same points. Returns the largest internal
/// record count seen.
fn compare(events: &[TextEvent], order: &[usize], cap: usize, every: usize) -> usize {
    let mut reference = ReferenceText::default();
    let mut kernels = variants(cap);
    let mut most_records = 0;
    for (step, &i) in order.iter().enumerate() {
        reference.apply(&events[i]).unwrap();
        for (name, k) in &mut kernels {
            k.apply(&events[i])
                .unwrap_or_else(|e| panic!("{name}, step {step}: {e}"));
            most_records = most_records.max(k.internal_records().unwrap_or(0));
        }
        if (step + 1) % every == 0 || step + 1 == order.len() {
            let want = reference.visible();
            for (name, k) in &kernels {
                assert_eq!(k.visible(), want, "{name}, order {order:?}, step {step}");
                k.check_invariants()
                    .unwrap_or_else(|e| panic!("{name}, step {step}: {e}"));
            }
        }
    }
    most_records
}

/// Few merges, so branches stay apart for many edits.
fn long_branches(replicas: usize, steps: usize, merge_percent: u8, seed: u64) -> Vec<TextEvent> {
    let cfg = TextHistoryConfig {
        replicas,
        steps,
        merge_percent,
        max_insert: 4,
        max_delete: 4,
        ..TextHistoryConfig::default()
    };
    text_history(&mut Rng::new(seed), &cfg)
}

/// Long concurrent branches, merged rarely, delivered in creation order and
/// in random causal orders (which interleave the branches), at node
/// capacities 3 and 4. The internal state must grow well past a few nodes,
/// so splits cascade.
#[test]
fn long_branches_match_the_reference_with_tiny_nodes() {
    let mut orders = Rng::new(0xb2_0000_0001);
    let mut most = 0;
    for seed in 0..12u64 {
        let replicas = 2 + usize::try_from(seed % 3).unwrap();
        let events = long_branches(replicas, 300, 4, 0xb2_1000 + seed);
        let cap = 3 + usize::try_from(seed % 2).unwrap();
        let creation: Vec<usize> = (0..events.len()).collect();
        most = most.max(compare(&events, &creation, cap, 25));
        let order = random_delivery_order(&events, &mut orders);
        most = most.max(compare(&events, &order, cap, 25));
    }
    assert!(
        most > 100,
        "the internal state stayed small: {most} records"
    );
}

fn config() -> Config {
    Config {
        cases: 48,
        rng_seed: RngSeed::Fixed(0xb2_57c0_0001),
        failure_persistence: None,
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(config())]

    /// Random shapes: replica count, length, merge rate (including no
    /// merges at all), node capacity, and a random delivery order.
    #[test]
    fn random_histories_match_the_reference(
        replicas in 2usize..=5,
        steps in 20usize..=160,
        merge_percent in 0u8..=25,
        cap in 3usize..=6,
        seed in any::<u64>(),
        order_seed in any::<u64>(),
    ) {
        let events = long_branches(replicas, steps, merge_percent, seed);
        let order = random_delivery_order(&events, &mut Rng::new(order_seed));
        compare(&events, &order, cap, 10);
    }
}

/// One author typing forward, one character per event: the document is a
/// single span however many events it holds, and stays one through the
/// node splits of the tree around it. A delete in the middle splits it;
/// typing elsewhere adds spans; deleting the inserted run lets the two
/// halves continue each other again.
#[test]
fn document_spans_follow_character_numbers() {
    let text: Vec<char> = "a😀é中 ".chars().cycle().take(2_000).collect();
    for cap in [3, 64] {
        let mut r = EgWalkerText::with_node_capacity(true, cap);
        let mut prev = vec![];
        for (i, c) in text.iter().enumerate() {
            let id = i as u64 + 1;
            r.apply(&ins(id, 1, &prev, i as u32, &c.to_string()))
                .unwrap();
            prev = vec![id];
        }
        assert_eq!(r.document_spans(), 1);
        // Insert a run in the middle: 3 spans.
        r.apply(&ins(5_000, 2, &prev, 1_000, "XYZ")).unwrap();
        assert_eq!(r.document_spans(), 3);
        // Delete one character of the first half: 4 spans.
        r.apply(&del(5_001, 2, &[5_000], 10, 1)).unwrap();
        assert_eq!(r.document_spans(), 4);
        // Delete the inserted run: the halves around it join.
        r.apply(&del(5_002, 2, &[5_001], 999, 3)).unwrap();
        assert_eq!(r.document_spans(), 2);
        let mut want: Vec<char> = text.clone();
        want.remove(10);
        assert_eq!(to_string(&r.visible()), want.iter().collect::<String>());
        r.check_invariants().unwrap();
    }
}

/// A long insert whose characters are deleted one by one from two
/// concurrent branches, at scattered offsets, then merged: records split at
/// character boundaries inside the insert (and inside the base run after a
/// rebuild), and merge back when the branches' states agree again.
#[test]
fn long_insert_splits_and_merges_at_character_boundaries() {
    let long: String = "λ😀ab".repeat(100); // 400 characters, mixed widths
    let mut events = vec![ins(1, 1, &[], 0, &long)];
    // Branch A deletes every 7th character from the right end; branch B
    // every 5th from position 3, both against their own versions.
    let (mut a, mut b) = (1u64, 1u64);
    let (mut len_a, mut len_b) = (400u32, 400u32);
    for k in 0..40u64 {
        let ia = 100 + 2 * k;
        let ib = 101 + 2 * k;
        let pos_a = (len_a - 1).saturating_sub(7 * (k as u32 % 50)) % len_a;
        events.push(del(ia, 2, &[a], pos_a, 1));
        len_a -= 1;
        let pos_b = (3 + 5 * k as u32) % len_b;
        events.push(del(ib, 3, &[b], pos_b, 1));
        len_b -= 1;
        a = ia;
        b = ib;
    }
    events.push(ins(1_000, 2, &[a, b], 0, ">"));
    for cap in [3, 5, 32] {
        let creation: Vec<usize> = (0..events.len()).collect();
        let most = compare(&events, &creation, cap, 1);
        assert!(most >= 40, "cap {cap}: only {most} records");
        let mut orders = Rng::new(0xb2_2000 + cap as u64);
        for _ in 0..3 {
            compare(
                &events,
                &random_delivery_order(&events, &mut orders),
                cap,
                7,
            );
        }
    }
}

/// Two branches kept open for a long time, then an out-of-range event whose
/// parents force the internal state to retreat one branch and advance the
/// other. It must be rejected with the state moved back: the rendering
/// (records, prepare version, targets, document, counters) is unchanged,
/// and later events give the same result as on a replica that never saw it.
#[test]
fn rejection_after_a_long_move_leaves_the_state_unchanged() {
    // Shared start, then 60 edits on each branch, interleaved.
    let mut events = vec![ins(1, 1, &[], 0, "0123456789")];
    let (mut a, mut b) = (1u64, 1u64);
    for k in 0..60u64 {
        let ia = 10 + 2 * k;
        let ib = 11 + 2 * k;
        events.push(ins(ia, 1, &[a], (k % 7) as u32, "a"));
        if k % 4 == 3 {
            events.push(del(ib, 2, &[b], 2, 2));
        } else {
            events.push(ins(ib, 2, &[b], 10 + (k % 3) as u32, "bb"));
        }
        a = ia;
        b = ib;
    }
    // Branch b's version: 10 + 2·45 − 2·15 = 70 characters.
    let bad = ins(500, 3, &[b], 71, "!");
    let good = ins(500, 3, &[b], 70, "!");
    let after = ins(501, 1, &[a, 500], 0, "<");
    for cap in [3, 32] {
        for optimized in [true, false] {
            let fresh = || EgWalkerText::with_node_capacity(optimized, cap);
            let mut r = fresh();
            for e in &events {
                r.apply(e).unwrap();
            }
            // The last event was on branch b; move the prepare version to
            // branch a so that the bad event needs a long move.
            r.apply(&ins(499, 1, &[a], 0, "^")).unwrap();
            let records = r.internal_records();
            assert!(records.unwrap() > 50, "{records:?}");
            let before = format!("{r:?}");
            let stats = r.stats();
            assert!(matches!(
                r.apply(&bad),
                Err(ReplayError::OutOfRange { visible: 70, .. })
            ));
            assert_eq!(format!("{r:?}"), before, "cap {cap}, optimized {optimized}");
            assert_eq!(r.stats(), stats);
            assert_eq!(r.internal_records(), records);
            r.check_invariants().unwrap();

            let mut control = fresh();
            for e in &events {
                control.apply(e).unwrap();
            }
            control.apply(&ins(499, 1, &[a], 0, "^")).unwrap();
            for e in [&good, &after] {
                r.apply(e).unwrap();
                control.apply(e).unwrap();
                assert_eq!(r.visible(), control.visible());
                r.check_invariants().unwrap();
            }
            assert_eq!(r.stats(), control.stats());
        }
    }
}

/// A rebuild from a late critical version after many fast-path events:
/// the base run covers the document of the critical version, and the
/// replayed branch splits it at many places, with tiny nodes.
#[test]
fn rebuild_splits_a_large_base_run() {
    let mut events = vec![];
    let mut prev: Vec<u64> = vec![];
    for i in 0..300u64 {
        let id = i + 1;
        events.push(ins(id, 1, &prev, i as u32, "x"));
        prev = vec![id];
    }
    // Branch from 300: 40 inserts spread over the document; concurrently,
    // 40 deletes on the main line.
    let (mut a, mut b) = (300u64, 300u64);
    for k in 0..40u64 {
        let ia = 1_000 + k;
        let ib = 2_000 + k;
        events.push(ins(ia, 2, &[a], (k * 7) as u32 % 300, "Y"));
        events.push(del(ib, 1, &[b], (k * 5) as u32 % 250, 1));
        a = ia;
        b = ib;
    }
    events.push(ins(3_000, 3, &[a, b], 0, "<"));
    for cap in [3, 4] {
        let creation: Vec<usize> = (0..events.len()).collect();
        let most = compare(&events, &creation, cap, 5);
        assert!(most > 80, "cap {cap}: only {most} records");
    }
    let mut r = EgWalkerText::new();
    for e in &events[..302] {
        r.apply(e).unwrap();
    }
    assert_eq!(r.internal_base(), Some(300), "rebuilt from {{300}}");
}
