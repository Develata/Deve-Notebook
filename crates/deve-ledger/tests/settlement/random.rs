//! A: fixed-seed differential sequences with a reopen at every boundary.

use super::rules::{fixtures, prepared};
use super::*;
use crate::harness::{forged, frame, frame_with, insert, text_op};
use crate::support::World;
use deve_ledger::store::ReceiptState;
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::cell::RefCell;

#[test]
fn mixed_delivery_and_settlement_reopen() {
    let config = ProptestConfig {
        cases: if super::super::REDUCED_CASES { 12 } else { 24 },
        rng_seed: RngSeed::Fixed(0x5032_e001),
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let tally = RefCell::new(BTreeMap::<&str, usize>::new());
    let steps = prop::collection::vec(
        (
            0u8..10,
            0u8..2,
            0u64..5,
            prop::collection::vec(0usize..18, 1..8),
        ),
        8..22,
    );
    proptest!(config, |(steps in steps)| {
        let world = World::build();
        let mut c = Check::with_options(Limits::uniform(6), 50_000);
        let settle = |c: &mut Check, key: RequestKey, pin, frames: &[&[u8]], time| {
            // A terminal resend has the same answer type as a fresh judgment.
            let was_terminal = c.model.records.get(&key.bytes()).is_some_and(|record| {
                !matches!(record.outcome, Outcome::Waiting { .. })
            });
            let row = match c.settle_at(key, pin, frames, time) {
                Settlement::Receipt(_) if was_terminal => "row 4a",
                Settlement::Receipt(receipt) => match receipt.state {
                    ReceiptState::Committed => "committed",
                    ReceiptState::Rejected { .. } => "rejected",
                },
                Settlement::Waiting { .. } => "waiting",
                Settlement::RequestConflict => "row 4b",
                Settlement::RepositoryMismatch => "RepositoryMismatch",
                Settlement::EmptySignedEntry => panic!("nonempty generated entry"),
                Settlement::NotInitialized
                | Settlement::InitLedgerNotEmpty
                | Settlement::Unrecorded(_) => {
                    panic!("the store-level entry has no bootstrap rule")
                }
            };
            *tally.borrow_mut().entry(row).or_default() += 1;
        };
        prepared(&mut c, &world);
        let mut pool = fixtures(&world, &[
            "g1", "c0", "t0", "x8", "x8d", "m1", "g2", "rv1", "tm", "k1",
        ]);
        let g = world.get("g1");
        let mut bad_rules = g.body.clone();
        bad_rules[..2].fill(0);
        let mut bad_body = g.body.clone();
        bad_body.push(0xff);
        pool.extend([
            frame_with(g, &forged(g)),
            vec![0u8],
            deve_ledger::encode_frame(&bad_rules, &g.signature),
            deve_ledger::encode_frame(&bad_body, &g.signature),
            frame(&text_op(&world, "c0", insert(0, "abcdefghi"), &[], &[world.id("c0")], 1900)),
            frame(&text_op(&world, "c0", insert(0, "P"), &[world.id("t0")], &[], 1901)),
            frame(&text_op(&world, "c0", insert(0, "Q"), &[world.id("t0")], &[], 1902)),
            frame(&text_op(&world, "c0", insert(100, "R"), &[], &[world.id("c0")], 1903)),
        ]);
        // Reach the restore path and a live claim in every case.
        let rejected_key = request_key(0, 7);
        let rejected_frames: &[&[u8]] = &[&pool[5], &[0]];
        settle(&mut c, rejected_key, repo("R1"), rejected_frames, Some(100));
        settle(&mut c, request_key(0, 8), repo("R1"), &[&pool[15], &pool[15]], None);
        settle(&mut c, rejected_key, repo("R1"), rejected_frames, None);
        for (i, (kind, author, number, indices)) in steps.into_iter().enumerate() {
            let selected: Vec<_> = indices.iter().map(|&j| pool[j].as_slice()).collect();
            let time = (i % 2 == 0).then_some(101 + i as u64);
            match kind {
                0 => c.rebuild(),
                1 => { c.batch(&selected[..1], time); }
                2 | 3 => { c.batch(&selected, time); }
                _ => {
                    let repo = repo(if kind == 4 { "R2" } else { "R1" });
                    settle(&mut c, request_key(author, number), repo, &selected, time);
                }
            }
        }
    });
    let tally = tally.into_inner();
    eprintln!("settlement rows reached: {tally:?}");
    for row in [
        "committed",
        "rejected",
        "waiting",
        "row 4a",
        "row 4b",
        "RepositoryMismatch",
    ] {
        assert!(tally.contains_key(row), "fixed-seed run missed {row}");
    }
}
