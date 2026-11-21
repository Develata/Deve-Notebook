//! The Phase 1a main gate: the FugueMax reference interpreter (W1) and the
//! Eg-walker replay (W2), written independently, produce the same
//! `(CharId, value, author)` sequence on random multi-replica histories,
//! after every event and in several causal delivery orders.
//!
//! Added at integration by Claude (`docs/work/1a.md`). Neither writer saw
//! the other's code.

mod common;

use deve_crdt::testkit::{Rng, TextHistoryConfig, random_delivery_order, text_history, text_stats};
use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica};
use deve_model::TextEvent;
use proptest::prelude::*;
use proptest::test_runner::{Config, FileFailurePersistence, RngSeed};

/// The generated history for one case: `testkit::text_history` with the
/// default shape (inserts of 1–3 characters from an alphabet with
/// multi-byte and combining characters, deletes of 1–3, 30 % merges, 30 %
/// deletes) and the given replica and step counts.
fn history(replicas: usize, steps: usize, seed: u64) -> Vec<TextEvent> {
    let cfg = TextHistoryConfig {
        replicas,
        steps,
        ..TextHistoryConfig::default()
    };
    text_history(&mut Rng::new(seed), &cfg)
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

    /// Proptest shrinks these parameters, not individual generation steps:
    /// a shrunk failure has fewer replicas or steps, or other seeds, and the
    /// generator rebuilds the whole history from them.
    #[test]
    fn reference_and_egwalker_agree(
        replicas in 2usize..=5,
        steps in 1usize..=40,
        seed in any::<u64>(),
        order_seed in any::<u64>(),
    ) {
        let events = history(replicas, steps, seed);
        let creation: Vec<usize> = (0..events.len()).collect();
        compare(&events, &creation);
        let mut rng = Rng::new(order_seed);
        for _ in 0..3 {
            compare(&events, &random_delivery_order(&events, &mut rng));
        }
    }
}

/// The shared paper fixtures, through both implementations side by side.
#[test]
fn fixtures_agree() {
    for fixture in common::text_fixtures::text_fixtures() {
        let orders = common::order::delivery_orders(&fixture.events, 2_000);
        // A cyclic fixture would have no orders and pass with no comparison.
        assert!(!orders.is_empty(), "{}: no delivery order", fixture.name);
        for order in orders {
            compare(&fixture.events, &order);
        }
    }
}

/// The generator must produce what the gate is about: concurrent edits,
/// merges (events with several parents), deletes, multi-character and
/// non-ASCII inserts, and multi-head results. Builds 300 histories over a
/// fixed seed range, the same shapes as the proptest, checks the rates, and
/// runs the comparison on them too (creation order plus one random order).
#[test]
fn generator_covers_concurrency_merges_and_deletes() {
    let total = 300u64;
    let (mut merged, mut deleted, mut multi_char, mut non_ascii, mut multi_head) = (0, 0, 0, 0, 0);
    let mut orders = Rng::new(0x5eed_1a00_0000_0001);
    for seed in 0..total {
        let replicas = 2 + usize::try_from(seed % 4).unwrap();
        let steps = 1 + usize::try_from(seed * 7 % 40).unwrap();
        let events = history(replicas, steps, 0x1a_d1ff_0000 + seed);
        let stats = text_stats(&events);
        merged += u64::from(stats.merges > 0);
        deleted += u64::from(stats.deletes > 0);
        multi_char += u64::from(stats.multi_char_inserts > 0);
        non_ascii += u64::from(stats.non_ascii_inserts > 0);
        multi_head += u64::from(stats.heads > 1);
        let creation: Vec<usize> = (0..events.len()).collect();
        compare(&events, &creation);
        compare(&events, &random_delivery_order(&events, &mut orders));
    }
    eprintln!(
        "of {total} histories: merged {merged}, deleted {deleted}, multi-char {multi_char}, \
         non-ASCII {non_ascii}, multi-head {multi_head}"
    );
    assert!(merged * 2 >= total, "merges in {merged}/{total}");
    assert!(deleted * 2 >= total, "deletes in {deleted}/{total}");
    assert!(
        multi_char * 2 >= total,
        "multi-character inserts in {multi_char}/{total}"
    );
    assert!(
        non_ascii * 2 >= total,
        "non-ASCII inserts in {non_ascii}/{total}"
    );
    assert!(
        multi_head * 2 >= total,
        "multiple heads in {multi_head}/{total}"
    );
}
