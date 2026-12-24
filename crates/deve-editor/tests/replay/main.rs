//! Sessions replayed against hosts that live in memory.
//!
//! - `world`: random orders of typing, other writers, answers, refusals and
//!   lost answers, against a small ledger.
//! - `two_hosts`: one input stream, and a second host that refuses a write
//!   (ADR 0026, proof 1).

mod ledger;
mod session;
mod two_hosts;
mod world;

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::collections::BTreeMap;
use world::{Event, World};

fn events() -> impl Strategy<Value = Vec<Event>> {
    prop::collection::vec(any::<Event>(), 0..70)
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 1500,
        rng_seed: RngSeed::Fixed(0x6a_e0_03),
        failure_persistence: None,
        max_shrink_iters: 20_000,
        ..ProptestConfig::default()
    })]

    /// Whatever happens in whatever order: the view is the host's text with
    /// the user's pending edits, nothing that stays moves, the caret stays
    /// between its neighbours, and no typed character is lost or doubled.
    #[test]
    fn any_order_of_events(len in 0..9u32, events in events()) {
        let mut world = World::new(len);
        for event in events {
            world.run(event);
        }
        world.finish();
    }
}

/// The random orders reach every case the rule speaks of.
#[test]
fn the_cases_are_not_empty() {
    let mut seen = BTreeMap::<&str, u32>::new();
    let mut state = 0x6a_e0_04_u64;
    let mut draw = || {
        state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
        (state >> 40) as u16
    };
    for _ in 0..500 {
        let mut world = World::new(6);
        for _ in 0..70 {
            world.run((draw() as u8, draw(), draw()));
        }
        world.finish();
        for (what, count) in world.seen {
            *seen.entry(what).or_default() += count;
        }
    }
    for what in [
        "answer with later commits",
        "change while in flight",
        "commit wakes another op",
        "draft put back",
        "redo",
        "refused",
        "refused, to be rebased",
        "snapshot",
        "undo",
        "unknown, but committed",
        "unknown, not committed",
    ] {
        let count = seen.get(what).copied().unwrap_or_default();
        println!("{what}: {count}");
        assert!(count >= 20, "{what}: {count}");
    }
}
