//! Tests aimed at the Phase 1b B2 structures of `EgWalkerText`
//! (`docs/work/1b.md`, B2): the order-statistic B-trees of the internal state
//! and of the document, the run-length document spans, retreat and advance
//! through the keymap, the heap walk between versions, moving the internal
//! state back when an event is rejected (on every path of `apply`), and
//! materializing characters across the store's storage chunks.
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
use deve_model::{ActorId, Frontier, IntentId, OpId, TextEvent, TextOp};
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

/// Which way `apply` took (or would take) an event, read from the counters
/// of a clone that applies an in-range twin of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Path {
    /// No internal state needed.
    Fast,
    /// The kept state was moved in place (and, for the bad event, back).
    Reuse,
    /// A state was built aside while another one was kept.
    RebuildBesideKept,
    /// A state was built aside with none kept (cleared or never built).
    RebuildFromNothing,
}

fn path_of(r: &EgWalkerText, twin: &TextEvent) -> Path {
    let before = r.stats();
    let kept = r.internal_base().is_some();
    let mut probe = r.clone();
    probe.apply(twin).expect("the twin is in range");
    let after = probe.stats();
    if after.fast_path > before.fast_path {
        Path::Fast
    } else if after.rebuilds == before.rebuilds {
        Path::Reuse
    } else if kept {
        Path::RebuildBesideKept
    } else {
        Path::RebuildFromNothing
    }
}

/// An out-of-range event and its in-range twin (insert at 0), both with
/// fresh IDs and the given parents.
fn bad_and_twin(n: u64, parents: &[OpId], delete: bool) -> (TextEvent, TextEvent) {
    let event = |id: u64, op: TextOp| TextEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(9),
        intent: IntentId::from_u64(id),
        text_parents: parents.iter().copied().collect(),
        auth_deps: Frontier::root(),
        op,
    };
    let bad = if delete {
        TextOp::Delete {
            pos: 0,
            len: u32::MAX,
        }
    } else {
        TextOp::Insert {
            pos: u32::MAX,
            text: "!".into(),
        }
    };
    let twin = TextOp::Insert {
        pos: 0,
        text: "?".into(),
    };
    (
        event((1 << 40) | (2 * n), bad),
        event((1 << 40) | (2 * n + 1), twin),
    )
}

/// Random histories in random causal orders, with an out-of-range event
/// injected before about a third of the steps. Its parents are one to three
/// random applied events, so it can take every path of `apply`. Each
/// variant must reject it with the reference's error (same visible count),
/// and its rendering (records, prepare version, targets, document,
/// critical prefixes), counters and invariants must be unchanged; at the
/// end every variant must still match the reference. Counts the paths the
/// optimized variants took in `paths`, indexed by [`Path`].
fn rejections_leave_no_trace(
    events: &[TextEvent],
    order: &[usize],
    cap: usize,
    rng: &mut Rng,
    paths: &mut [usize; 4],
) {
    let mut reference = ReferenceText::default();
    let mut kernels = variants(cap);
    let mut applied: Vec<OpId> = Vec::new();
    for (step, &i) in order.iter().enumerate() {
        if !applied.is_empty() && rng.below(3) == 0 {
            let k = 1 + rng.below(3);
            let parents: Vec<OpId> = (0..k)
                .map(|_| applied[usize::try_from(rng.below(applied.len() as u64)).unwrap()])
                .collect();
            let (bad, twin) = bad_and_twin(step as u64, &parents, rng.below(2) == 0);
            let want = reference.apply(&bad).expect_err("out of range");
            assert!(matches!(want, ReplayError::OutOfRange { .. }), "{want:?}");
            for (name, k) in &mut kernels {
                if name.starts_with("optimized") {
                    let p = path_of(k, &twin);
                    paths[p as usize] += 1;
                }
                let before = format!("{k:?}");
                let stats = k.stats();
                let records = k.internal_records();
                assert_eq!(k.apply(&bad), Err(want.clone()), "{name}, step {step}");
                assert_eq!(format!("{k:?}"), before, "{name}, step {step}");
                assert_eq!((k.stats(), k.internal_records()), (stats, records));
                k.check_invariants()
                    .unwrap_or_else(|e| panic!("{name}, step {step}: {e}"));
            }
        }
        reference.apply(&events[i]).unwrap();
        for (name, k) in &mut kernels {
            k.apply(&events[i])
                .unwrap_or_else(|e| panic!("{name}, step {step}: {e}"));
        }
        applied.push(events[i].id);
    }
    let want = reference.visible();
    for (name, k) in &kernels {
        assert_eq!(k.visible(), want, "{name}");
        k.check_invariants()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// The rejection test above over random shapes and node capacities 3–6.
/// It must reach every path of `apply`: the fast path, the kept state moved
/// and moved back, a state built aside next to a kept one, and a state built
/// aside with none kept.
#[test]
fn random_rejections_leave_the_replica_unchanged() {
    let mut rng = Rng::new(0xb2_3000_0001);
    let mut paths = [0usize; 4];
    for seed in 0..40u64 {
        let replicas = 2 + usize::try_from(seed % 3).unwrap();
        let merge_percent = [0u8, 4, 15, 30][usize::try_from(seed % 4).unwrap()];
        let events = long_branches(
            replicas,
            60 + 3 * seed as usize,
            merge_percent,
            0xb2_4000 + seed,
        );
        let order = random_delivery_order(&events, &mut rng);
        let cap = 3 + usize::try_from(seed % 4).unwrap();
        rejections_leave_no_trace(&events, &order, cap, &mut rng, &mut paths);
    }
    assert!(paths.iter().all(|&n| n > 0), "paths taken: {paths:?}");
}

/// More than one storage chunk (4096) of inserted characters from two
/// authors, with deletes across the chunk boundary, in several delivery
/// orders: `visible()` reads character values chunk by chunk and skips
/// delete events between inserts, and must give the reference's identities,
/// values and authors.
#[test]
fn visible_spans_storage_chunks() {
    let block = |c: char, n: usize| -> String { std::iter::repeat_n(c, n).collect() };
    let events = vec![
        ins(1, 1, &[], 0, &block('a', 1_500)),
        ins(2, 2, &[], 0, &block('b', 1_500)),
        del(3, 1, &[1], 700, 300),
        ins(4, 1, &[3], 700, &"xy😀".repeat(400)),
        del(5, 2, &[2], 10, 5),
        ins(6, 2, &[1, 2], 1_499, &block('c', 1_000)),
        del(7, 1, &[4, 6], 1_000, 2_000),
        ins(8, 2, &[7], 0, &block('d', 600)),
        ins(9, 1, &[7], 1_200, "é"),
        del(10, 2, &[8, 9, 5], 3_000, 10),
    ];
    let mut orders = vec![(0..events.len()).collect::<Vec<_>>()];
    let mut rng = Rng::new(0xb2_5000_0001);
    for _ in 0..4 {
        orders.push(random_delivery_order(&events, &mut rng));
    }
    for order in &orders {
        let mut reference = ReferenceText::default();
        for &i in order {
            reference.apply(&events[i]).unwrap();
        }
        let want = reference.visible();
        assert!(want.len() > 2_000, "{}", want.len());
        for (name, mut k) in variants(5) {
            for &i in order {
                k.apply(&events[i]).unwrap();
            }
            assert_eq!(k.visible(), want, "{name}, order {order:?}");
            k.check_invariants().unwrap();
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

/// Replicas that mostly type backwards (inserts at position 0, Phase 2 P0)
/// on concurrent branches, so the internal state holds long chains of
/// left-child edges and `integrate` climbs them through the walker. Event
/// `i` has ID `i + 1`.
fn backward_branches(
    replicas: usize,
    steps: usize,
    merge_percent: u64,
    seed: u64,
) -> Vec<TextEvent> {
    let mut rng = Rng::new(seed);
    let mut events: Vec<TextEvent> = Vec::new();
    let mut parent_idx: Vec<Vec<usize>> = Vec::new();
    // Per replica: the indices of the events it has seen.
    let mut seen: Vec<Vec<usize>> = vec![Vec::new(); replicas];
    for _ in 0..steps {
        let r = usize::try_from(rng.below(replicas as u64)).unwrap();
        if rng.below(100) < merge_percent {
            let other = usize::try_from(rng.below(replicas as u64)).unwrap();
            let mut union: Vec<usize> = seen[r].iter().chain(&seen[other]).copied().collect();
            union.sort_unstable();
            union.dedup();
            seen[r] = union;
            continue;
        }
        let mut mine = seen[r].clone();
        mine.sort_unstable();
        // The replica's text at its version, to keep positions in range.
        let mut view = ReferenceText::default();
        for &i in &mine {
            view.apply(&events[i]).unwrap();
        }
        let len = u32::try_from(view.visible().len()).unwrap();
        let named: std::collections::HashSet<usize> = mine
            .iter()
            .flat_map(|&i| parent_idx[i].iter().copied())
            .collect();
        let heads: Vec<usize> = mine.into_iter().filter(|i| !named.contains(i)).collect();
        let parents: Vec<u64> = heads.iter().map(|&i| i as u64 + 1).collect();
        let id = events.len() as u64 + 1;
        let author = r as u64 + 1;
        let roll = rng.below(100);
        let ev = if roll < 15 && len > 0 {
            let pos = u32::try_from(rng.below(u64::from(len))).unwrap();
            let n = 1 + u32::try_from(rng.below(u64::from((len - pos).min(3)))).unwrap();
            del(id, author, &parents, pos, n)
        } else {
            let pos = if roll < 80 {
                0
            } else {
                u32::try_from(rng.below(u64::from(len) + 1)).unwrap()
            };
            let text = ["z", "y", "xw"][usize::try_from(rng.below(3)).unwrap()];
            ins(id, author, &parents, pos, text)
        };
        events.push(ev);
        parent_idx.push(heads);
        seen[r].push(events.len() - 1);
    }
    events
}

/// Backward typing on long branches, in creation order and in random causal
/// orders, at node capacities 3–5: the kernel against the reference, with
/// every invariant, (W6) `left_stops` included, checked along the way.
#[test]
fn backward_typing_branches_match_the_reference() {
    let mut orders = Rng::new(0x90_0000_0001);
    let mut most = 0;
    for seed in 0..10u64 {
        let replicas = 2 + usize::try_from(seed % 3).unwrap();
        let events = backward_branches(replicas, 250, 3, 0x90_1000 + seed);
        let cap = 3 + usize::try_from(seed % 3).unwrap();
        let creation: Vec<usize> = (0..events.len()).collect();
        most = most.max(compare(&events, &creation, cap, 20));
        let order = random_delivery_order(&events, &mut orders);
        most = most.max(compare(&events, &order, cap, 20));
    }
    assert!(most > 50, "the internal state stayed small: {most} records");
}
