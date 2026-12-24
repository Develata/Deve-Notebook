//! Sessions replayed against hosts that live in memory.
//!
//! - `world`: random orders of typing, other writers, answers, refusals and
//!   lost answers, against a small ledger.
//! - `life`: every state of an edit against every event, and single cases.
//! - `two_hosts`: one input stream, and a second host that refuses a write
//!   (ADR 0026, proof 1).

mod ledger;
mod life;
mod session;
mod two_hosts;
mod world;

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::collections::BTreeMap;
use world::{Draw, Naming, World};

fn events() -> impl Strategy<Value = Vec<Draw>> {
    prop::collection::vec(any::<Draw>(), 0..70)
}

const NAMINGS: [Naming; 4] = [Naming::All, Naming::NoAnswers, Naming::Own, Naming::None];

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 3000,
        rng_seed: RngSeed::Fixed(0x6a_e0_03),
        failure_persistence: None,
        max_shrink_iters: 20_000,
        ..ProptestConfig::default()
    })]

    /// Whatever happens in whatever order, and whatever the host names: the view
    /// is the host's text with the user's pending edits, a queued deletion hits
    /// what the user deleted, nothing that stays moves, the caret stays between
    /// its neighbours, and no typed character is lost or doubled.
    #[test]
    fn any_order_of_events(
        len in 0..9u32, naming in prop::sample::select(&NAMINGS[..]), close in 0..6u8,
        events in events(),
    ) {
        let mut world = World::new(len, naming);
        for event in events {
            world.run(event);
        }
        world.finish(close == 0);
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
    for round in 0..1200 {
        let mut world = World::new(6, NAMINGS[round % 4]);
        for _ in 0..100 {
            world.run((draw() as u8, draw(), draw()));
        }
        world.finish(round % 8 < 4 && round % 3 == 0);
        for (what, count) in world.seen {
            *seen.entry(what).or_default() += count;
        }
    }
    println!("{seen:#?}");
    for what in [
        "abandoned, and submitted",
        "answer with later commits",
        "answer without a commit",
        "caret goes to the undone text",
        "change while in flight",
        "closed",
        "commit wakes another op",
        "draft put back",
        "gap",
        "gap with the answer",
        "nothing left to submit",
        "redo",
        "refused",
        "refused for now",
        "refused, goes again",
        "snapshot",
        "text that cannot be placed",
        "undo",
        "unknown, but committed",
        "unknown, not committed",
        "waiting",
    ] {
        let count = seen.get(what).copied().unwrap_or_default();
        assert!(count >= 20, "{what}: {count}");
    }
}
