//! Store-specific differential scenarios, with an independent commit oracle.

mod delivery;
mod fixtures;
mod lifecycle;
mod peer;

use crate::harness::{descriptor, frame, frame_with, insert, node, second, signed, text_op};
use crate::oracle::history;
use crate::support::{World, repo};
use deve_ledger::{Hold, Response, State, public_key};
use deve_model::{IntentId, OpId, Payload};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

type Pair = crate::persistent::Pair<{ super::REPLICA_BUDGET }>;

fn paired() -> Pair {
    Pair::new(repo("R1"), &descriptor(), &[1]).unwrap()
}

fn deliver_rows(pair: &mut Pair, world: &World, rows: &[&str]) {
    for row in rows {
        pair.deliver(&frame(world.get(row)));
    }
}

fn p3_shard(shard: u64) {
    let d = deve_ledger::Descriptor {
        root_key: public_key(&history::ROOT_SEED),
        nonce: history::NONCE,
    };
    let seeds = if super::REDUCED_CASES { 8 } else { 40 };
    let orders = if super::REDUCED_CASES { 3 } else { 12 };
    for seed in (shard..seeds).step_by(8) {
        let h = history::history(seed, 44);
        for k in 0..orders {
            let order = h.order(k);
            let mut pair = Pair::new(history::pinned(), &d, &[1]).unwrap();
            if order.config == history::Config::Simulated {
                pair.upgrade_simulated(&[2]).unwrap();
            }
            for (i, copy) in order.copies.into_iter().enumerate() {
                if matches!(order.config, history::Config::Upgrade { after } if i == after) {
                    pair.upgrade_simulated(&[2]).unwrap();
                }
                pair.deliver(&h.universe.frame(copy));
            }
        }
    }
}

macro_rules! p3_tests {
    ($($test:ident = $shard:literal),* $(,)?) => {$(
        #[test]
        fn $test() { p3_shard($shard); }
    )*};
}

p3_tests! {
    p3_store_0 = 0, p3_store_1 = 1, p3_store_2 = 2, p3_store_3 = 3,
    p3_store_4 = 4, p3_store_5 = 5, p3_store_6 = 6, p3_store_7 = 7,
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: if super::REDUCED_CASES { 8 } else { 24 },
        rng_seed: RngSeed::Fixed(0x5032_A001), failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn randomized_batches_reopen(step_groups in prop::collection::vec(
        (prop::collection::vec(0usize..76, 1..8), any::<bool>()), 1..20
    )) {
        let world = World::build();
        let pool = crate::common::fixtures::FIXTURES.iter()
            .map(|r| frame(world.get(r.id))).collect::<Vec<_>>();
        let mut pair = paired();
        // Force at least one reopen with a nonempty pending pool.
        prop_assert_eq!(pair.deliver(&frame(world.get("t0"))), Response::New(State::Parked));
        pair.batch(&[&frame(world.get("c0")), &frame(world.get("g1"))]);
        for (batch, repeat) in step_groups {
            let frames: Vec<_> = batch.iter().map(|&i| pool[i].as_slice()).collect();
            pair.batch(&frames);
            if repeat { pair.deliver(frames[0]); }
        }
        pair.rebuild();
    }
}

#[test]
fn first_kept_signature_survives_parking_and_reopen() {
    let world = World::build();
    let mut pair = paired();
    let t = world.get("t0");
    assert_eq!(pair.deliver(&frame(t)), Response::New(State::Parked));
    assert_eq!(
        pair.deliver(&frame_with(t, &second(&world, "t0"))),
        Response::Duplicate(State::Parked)
    );
    deliver_rows(&mut pair, &world, &["c0", "g1"]);
    assert_eq!(
        pair.store().kept_signature(&t.id).unwrap(),
        Some(t.signature)
    );
    assert_eq!(pair.store().state(&t.id).unwrap(), Some(State::Admitted));
}

#[test]
fn raise_needs_two_more_units_and_restores_empty_hold() {
    let world = World::build();
    let mut pair = paired();
    pair.set_capacity_limit(2);
    deliver_rows(&mut pair, &world, &["g1", "c0"]);
    let doc = node(&world, "c0");
    let big = text_op(&world, "c0", insert(0, "abc"), &[], &[world.id("c0")], 3001);
    assert_eq!(
        pair.deliver(&frame(&big)),
        Response::New(State::Held(Hold::CapacityExceeded))
    );
    assert!(pair.store().is_held(&doc).unwrap());
    assert_eq!(pair.store().text(&doc).unwrap(), None);
    pair.rebuild();
    pair.set_capacity_limit(3);
    pair.raise_limits();
    assert_eq!(
        pair.store().state(&big.id).unwrap(),
        Some(State::Held(Hold::CapacityExceeded))
    );
    pair.set_capacity_limit(4);
    pair.raise_limits();
    assert_eq!(pair.store().text(&doc).unwrap().as_deref(), Some("abc"));
}

#[test]
fn parent_links_reach_capacity_first() {
    let world = World::build();
    let mut pair = paired();
    pair.set_capacity_limit(6);
    deliver_rows(&mut pair, &world, &["g1", "c0"]);
    let c0 = world.id("c0");
    let a = text_op(&world, "c0", insert(0, "a"), &[], &[c0], 5001);
    let b = text_op(&world, "c0", insert(0, "b"), &[], &[c0], 5002);
    let c = text_op(&world, "c0", insert(0, "c"), &[a.id, b.id], &[c0], 5003);
    let d = text_op(&world, "c0", insert(0, "d"), &[a.id, b.id], &[c0], 5004);
    let e = text_op(&world, "c0", insert(0, "e"), &[c.id, d.id], &[c0], 5005);
    for op in [&a, &b, &c, &d] {
        assert_eq!(pair.deliver(&frame(op)), Response::New(State::Admitted));
    }
    // Admitting e would give five events, five scalars and six parent links.
    assert_eq!(
        pair.deliver(&frame(&e)),
        Response::New(State::Held(Hold::CapacityExceeded))
    );
}

#[test]
fn capacity_counts_inserted_unicode_scalars() {
    let world = World::build();
    let mut pair = paired();
    pair.set_capacity_limit(3);
    deliver_rows(&mut pair, &world, &["g1", "c0"]);
    let op = text_op(&world, "c0", insert(0, "é🙂"), &[], &[world.id("c0")], 5101);
    assert_eq!(pair.deliver(&frame(&op)), Response::New(State::Admitted));
    assert_eq!(
        pair.store().text(&node(&world, "c0")).unwrap().as_deref(),
        Some("é🙂")
    );
}

#[test]
fn depends_on_held_becomes_parked_on_raise() {
    let world = World::build();
    let mut pair = paired();
    pair.set_capacity_limit(2);
    deliver_rows(&mut pair, &world, &["g1", "c0"]);
    let a = text_op(&world, "c0", insert(0, "ab"), &[], &[world.id("c0")], 3010);
    let absent = OpId([0xaf; 32]);
    let b = text_op(&world, "c0", insert(0, "d"), &[a.id], &[absent], 3011);
    assert_eq!(pair.deliver(&frame(&b)), Response::New(State::Parked));
    assert_eq!(
        pair.deliver(&frame(&a)),
        Response::New(State::Held(Hold::CapacityExceeded))
    );
    assert_eq!(
        pair.store().state(&b.id).unwrap(),
        Some(State::Held(Hold::DependsOnHeld))
    );
    pair.set_capacity_limit(3);
    pair.raise_limits();
    assert_eq!(pair.store().state(&b.id).unwrap(), Some(State::Parked));
    pair.rebuild();
}

#[test]
fn retained_level_and_author_are_used_after_rebuild() {
    let world = World::build();
    let mut pair = paired();
    deliver_rows(
        &mut pair,
        &world,
        &["g1", "g2", "c0", "t0", "k1", "uA", "uP", "v1"],
    );
    assert!(
        pair.store()
            .control_level(&world.id("v1"))
            .unwrap()
            .is_some()
    );
    pair.rebuild();
    let mut revert = world.get("v1").op.clone();
    revert.intent = IntentId::from_u64(3020);
    revert.parents = [world.id("v1")].into_iter().collect();
    revert.payload = Payload::Revert {
        targets: vec![world.id("v1")],
    };
    let op = signed(revert, "D1");
    assert_eq!(pair.deliver(&frame(&op)), Response::New(State::Admitted));
    assert_eq!(
        pair.store().control_level(&op.id).unwrap(),
        pair.control_level(&world.id("v1"))
    );
}
