//! Sessions replayed against hosts that live in memory.
//!
//! - `world`: random orders of typing, other writers, answers, refusals and
//!   lost answers, against a small ledger.
//! - `life`: every state of an edit against every event, and single cases.
//! - `crash`: the client dies at every moment, and starts again from its disk.
//! - `hold`: what others do while the user holds the pointer down.
//! - `typing`: batches, steps, limits and the clock.
//! - `gate`: whether the user may change the text now, in every state.
//! - `commands`: what a key or a menu does.
//! - `two_hosts`: one input stream, and a second host that refuses a write
//!   (ADR 0026, proof 1).

mod commands;
mod crash;
mod gate;
#[cfg(feature = "layout")]
mod hold;
mod ledger;
mod life;
#[cfg(feature = "layout")]
#[path = "../pane/mod.rs"]
mod pane;
mod session;
mod two_hosts;
mod typing;
mod world;

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::collections::BTreeMap;
use world::{Draw, End, World};

fn events() -> impl Strategy<Value = Vec<Draw>> {
    prop::collection::vec(any::<Draw>(), 0..70)
}

/// Most sessions come to rest.
const ENDS: [End; 6] = [
    End::Rest,
    End::Closed,
    End::Rest,
    End::BadSnapshot,
    End::Rest,
    End::NoSnapshot,
];

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 3000,
        rng_seed: RngSeed::Fixed(0x6a_e0_03),
        failure_persistence: None,
        max_shrink_iters: 20_000,
        ..ProptestConfig::default()
    })]

    /// Whatever happens in whatever order: the view is the host's text with the
    /// user's pending edits, a queued deletion hits what the user deleted,
    /// nothing that stays moves, the caret stays between its neighbours, no
    /// typed character is lost or doubled, and a crash at any moment loses only
    /// what was typed just before it.
    #[test]
    fn any_order_of_events(
        len in 0..9u32, end in prop::sample::select(&ENDS[..]), events in events(),
    ) {
        let mut world = World::new(len);
        for event in events {
            world.run(event);
        }
        world.finish(end);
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
    for round in 0..2000 {
        let mut world = World::new(6);
        for _ in 0..100 {
            world.run((draw() as u8, draw(), draw()));
        }
        world.finish(ENDS[round % 6]);
        for (what, count) in world.seen {
            *seen.entry(what).or_default() += count;
        }
    }
    println!("{seen:#?}");
    for what in [
        "a draft joins another",
        "a name twice",
        "a word when something is due",
        "a wrong length",
        "abandoned, and submitted",
        "an answer with a wrong place",
        "an answer with wrong names",
        "answer with later commits",
        "answer without a commit",
        "caret goes to the undone text",
        "change while in flight",
        "closed",
        "closed by a bad snapshot",
        "closed without a snapshot",
        "commit wakes another op",
        "discarded",
        "found when it shows",
        "gap",
        "gap with the answer",
        "nothing left to submit",
        "nothing left to undo or redo",
        "parted when the first part does not show yet",
        "put back",
        "put back on its first part",
        "put back, perhaps there",
        "redo",
        "refused",
        "refused, goes again",
        "snapshot",
        "undo",
        "unknown, but committed",
        "unknown, not committed",
    ] {
        let count = seen.get(what).copied().unwrap_or_default();
        assert!(count >= 20, "{what}: {count}");
    }
}

/// Some text, and then mostly undos and redos. They wait behind each other, get
/// answers, are refused or lost, and are asked for again.
#[test]
fn any_order_of_undos() {
    // Undos, the host with its answers, others, and the user who gives up. A
    // new text comes seldom, since it ends the redos.
    const KINDS: [u8; 16] = [0, 4, 4, 4, 4, 4, 4, 4, 7, 7, 7, 9, 9, 11, 18, 18];
    let mut seen = BTreeMap::<&str, u32>::new();
    let mut state = 0x6a_e0_05_u64;
    let mut draw = || {
        state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
        (state >> 40) as u16
    };
    for round in 0..2400 {
        let mut world = World::new(6);
        for step in 0..100 {
            let kind = match step < 20 {
                true => draw() as u8,
                false => KINDS[usize::from(draw()) % KINDS.len()],
            };
            // An undo is as likely as a redo.
            let a = match (kind, draw() % 2) {
                (4, 0) => 0,
                _ => draw(),
            };
            world.run((kind, a, draw()));
        }
        world.finish(ENDS[round % 6]);
        for (what, count) in world.seen {
            *seen.entry(what).or_default() += count;
        }
    }
    println!("{seen:#?}");
    for what in [
        "a redo of a later step first",
        "nothing left to undo or redo",
        "redo",
        "refused",
        "undo",
        "unknown, but committed",
        "unknown, not committed",
    ] {
        let count = seen.get(what).copied().unwrap_or_default();
        assert!(count >= 20, "{what}: {count}");
    }
}

/// The user mostly holds the pointer down, and the host and others go on.
#[cfg(feature = "layout")]
#[test]
fn any_order_during_a_press() {
    // Little is typed, since a key ends the press.
    const KINDS: [u8; 22] = [
        0, 0, 3, 7, 7, 9, 9, 11, 11, 12, 14, 14, 16, 16, 17, 18, 20, 20, 20, 20, 20, 20,
    ];
    let mut seen = BTreeMap::<&str, u32>::new();
    let mut state = 0x6a_e0_06_u64;
    let mut draw = || {
        state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
        (state >> 40) as u16
    };
    for round in 0..1800 {
        let mut world = World::new(6);
        for _ in 0..100 {
            let kind = KINDS[usize::from(draw()) % KINDS.len()];
            world.run((kind, draw(), draw()));
        }
        world.finish(ENDS[round % 6]);
        for (what, count) in world.seen {
            *seen.entry(what).or_default() += count;
        }
    }
    println!("{seen:#?}");
    for what in [
        "a change waits for the pointer",
        "a snapshot waits for the pointer",
        "an answer while something waits",
        "closed",
        "closed by a bad snapshot",
        "closed without a snapshot",
        "dragged",
        "found when it shows",
        "gap",
        "parted when the first part waits for the pointer",
        "pressed",
        "pressed when something waits",
        "refused",
        "refused, goes again",
        "shown for an edit that leaves",
        "shown in spite of the pointer",
        "unknown, but committed",
        "unknown, not committed",
    ] {
        let count = seen.get(what).copied().unwrap_or_default();
        assert!(count >= 20, "{what}: {count}");
    }
}
