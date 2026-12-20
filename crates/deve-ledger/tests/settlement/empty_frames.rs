//! H15: keep judging in original request order after the full delivery trial.

use super::rules::{chain, prepared, rejected};
use super::*;
use crate::harness::{forged, frame, frame_with, insert, text_op};
use crate::persistent::versioned;
use crate::support::World;
use deve_ledger::store::ReceiptState;
use deve_ledger::{Rejection, State, encode_frame, op_id};
use deve_model::OpId;
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::cell::RefCell;

const FRAMING: &str = "Malformed{framing}";

fn unframed() -> [Vec<u8>; 5] {
    // At 70 bytes and above, make the prefix err in opposite directions.
    let mut short = encode_frame(&[0; 2], &[0; 64]);
    short[..4].copy_from_slice(&3u32.to_be_bytes());
    let mut long = encode_frame(&[0; 4], &[0; 64]);
    long[..4].copy_from_slice(&2u32.to_be_bytes());
    [vec![], vec![0], encode_frame(&[0], &[0; 64]), short, long]
}

fn bad_child(world: &World) -> crate::support::Signed {
    text_op(world, "c0", insert(9, "z"), &[world.id("t0")], &[], 2300)
}

#[test]
fn empty_frames_later_parent_wakes_earlier_rejection() {
    let world = World::build();
    let mut check = Check::new();
    prepared(&mut check, &world);
    let child = bad_child(&world);
    let c = frame(&child);
    let x = frame(world.get("t0"));
    let mut trial = check.model.ledger.clone();
    assert_eq!(trial.deliver(&c), Response::New(State::Parked));
    assert_eq!(trial.deliver(&x), Response::New(State::Admitted));
    assert_eq!(
        trial.state(&child.id),
        Some(State::Rejected(Rejection::OutOfRange))
    );
    rejected(
        check.settle(request_key(0, 1), &[&c, &[], &x]),
        "OutOfRange",
        0,
        Some(child.id),
    );
}

#[test]
fn empty_frames_framing_precedes_next_bad_signature() {
    let world = World::build();
    let g = world.get("g1");
    let good = frame(g);
    let forged = frame_with(g, &forged(g));
    let mut check = Check::new();
    for (i, bad) in unframed().iter().enumerate() {
        rejected(
            check.settle(request_key(0, i as u64), &[&good, bad, &forged]),
            FRAMING,
            1,
            None,
        );
    }
}

fn assert_seen(check: &Check, key: RequestKey, id: OpId) {
    assert_eq!(
        check.store().table_rows("rejected_seen").unwrap(),
        [(
            [key.creating_key.0, id.0].concat(),
            versioned(&key.request_id)
        )]
    );
}

#[test]
fn empty_frames_rolled_back_op_blocks_later_dependency() {
    let world = World::build();
    let mut check = Check::new();
    prepared(&mut check, &world);
    let first = request_key(0, 1);
    let x = world.get("t0");
    rejected(check.settle(first, &[&[], &frame(x)]), FRAMING, 0, None);
    assert_seen(&check, first, x.id);
    let (child, _) = chain(&world);
    rejected(
        check.settle(request_key(0, 2), &[&frame(&child)]),
        "DependsOnRejectedRequest",
        0,
        Some(child.id),
    );
}

fn static_rejections(world: &World) -> [Vec<u8>; 3] {
    let g = world.get("g1");
    let mut trailing = g.body.clone();
    trailing.push(0xff);
    [
        encode_frame(&[0, 0], &g.signature),
        encode_frame(&trailing, &g.signature),
        frame(world.get("x8")),
    ]
}

#[test]
fn empty_frames_record_stage_2_to_4_rejections() {
    let world = World::build();
    for (wire, code) in static_rejections(&world).iter().zip([
        "Malformed{rules}",
        "Malformed{trailing}",
        "WrongRepository",
    ]) {
        let mut check = Check::new();
        let id = op_id(parse_frame(wire).unwrap().body);
        let key = request_key(0, 1);
        rejected(check.settle(key, &[&[], wire]), FRAMING, 0, None);
        assert_seen(&check, key, id);
        rejected(
            check.settle(request_key(0, 2), &[wire, &[]]),
            code,
            0,
            Some(id),
        );
    }
}

#[test]
fn empty_frames_mixed_entries_match_reference() {
    let world = World::build();
    let g = world.get("g1");
    let (parked, _) = chain(&world);
    let held = text_op(
        &world,
        "c0",
        insert(0, "abcdefghi"),
        &[],
        &[world.id("c0")],
        2301,
    );
    let mut pool = vec![
        frame(g),
        frame(world.get("t0")),
        frame(&parked),
        frame(&held),
        frame(&bad_child(&world)),
        frame_with(g, &forged(g)),
    ];
    pool.extend(static_rejections(&world));
    pool.extend(unframed());
    let config = ProptestConfig {
        cases: 64,
        rng_seed: RngSeed::Fixed(0x5036_4a15),
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    // Include short all-framed entries as well as arbitrary interleavings.
    let entries = prop_oneof![
        1 => prop::collection::vec(0usize..4, 1..4),
        3 => prop::collection::vec(0usize..pool.len(), 2..12),
    ];
    let reached = RefCell::new(BTreeSet::new());
    proptest!(config, |(indices in entries)| {
        let mut check = Check::with_options(Limits::uniform(6), 50_000);
        prepared(&mut check, &world);
        let frames: Vec<_> = indices.iter().map(|&i| pool[i].as_slice()).collect();
        let first_bad = frames.iter().position(|f| parse_frame(f).is_err());
        // A later failure cannot win the receipt. Witness it independently
        // from actual deliveries, including frames after the framing error.
        let mut trial = check.model.ledger.clone();
        let mut seen = reached.borrow_mut();
        for (i, wire) in frames.iter().enumerate() {
            let reply = trial.deliver(wire);
            if first_bad.is_some_and(|bad| i > bad) && parse_frame(wire).is_ok()
                && matches!(reply, Response::CopyRefused(_) | Response::Rejected(_))
            {
                seen.insert("framed after");
            }
        }
        match check.settle(request_key(0, 1), &frames) {
            Settlement::Waiting { .. } => { seen.insert("waiting"); }
            Settlement::Receipt(receipt) => match receipt.state {
                ReceiptState::Committed => { seen.insert("committed"); }
                ReceiptState::Rejected { code, failing } => {
                    let codec::Failing { index, op } = failing.unwrap();
                    if code == "CapacityExceeded" {
                        assert_eq!(op, Some(held.id));
                        seen.insert("held");
                    } else if op.is_none() {
                        assert_eq!(code, FRAMING);
                        assert_eq!(Some(index as usize), first_bad);
                        seen.insert("unframed");
                    } else if first_bad.is_some_and(|bad| (index as usize) < bad) {
                        seen.insert("framed before");
                    }
                }
            },
            other => panic!("unexpected settlement: {other:?}"),
        }
    });
    let reached = reached.into_inner();
    eprintln!("empty_frames reached {reached:?}");
    for outcome in [
        "committed",
        "waiting",
        "held",
        "unframed",
        "framed before",
        "framed after",
    ] {
        assert!(reached.contains(outcome), "missing {outcome}");
    }
}
