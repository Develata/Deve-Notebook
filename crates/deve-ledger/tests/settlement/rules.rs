//! B: signed-entry outcomes from S2 §1.11.

use super::*;
use crate::harness::{forged, frame, frame_with, insert, second_signature, text_op};
use crate::support::{World, unhex};
use deve_ledger::store::ReceiptState;
use deve_model::OpId;

pub(super) fn fixtures(world: &World, names: &[&str]) -> Vec<Vec<u8>> {
    names.iter().map(|id| frame(world.get(id))).collect()
}

pub(super) fn prepared(check: &mut Check, world: &World) {
    let prefix = fixtures(world, &["g1", "c0"]);
    check.batch(&refs(&prefix), None);
}

pub(super) fn refs(frames: &[Vec<u8>]) -> Vec<&[u8]> {
    frames.iter().map(Vec::as_slice).collect()
}

pub(super) fn committed(answer: Settlement) -> deve_ledger::store::Receipt {
    let Settlement::Receipt(receipt) = answer else {
        panic!("expected committed receipt, got {answer:?}");
    };
    assert_eq!(receipt.state, ReceiptState::Committed);
    receipt
}

pub(super) fn rejected(answer: Settlement, code: &str, index: u32, id: Option<OpId>) {
    let Settlement::Receipt(receipt) = answer else {
        panic!("expected rejected receipt, got {answer:?}");
    };
    assert_eq!(
        receipt.state,
        ReceiptState::Rejected {
            code: code.into(),
            failing: Some(codec::Failing { index, op: id }),
        }
    );
    assert_eq!(receipt.op_count, 0);
}

fn s2_frames(bytes: &[u8]) -> Vec<&[u8]> {
    let mut rest = &bytes[39..];
    let count = u32::from_be_bytes(bytes[35..39].try_into().unwrap());
    let frames = (0..count)
        .map(|_| {
            let (n, tail) = rest.split_first_chunk::<4>().unwrap();
            let (frame, after) = tail.split_at(u32::from_be_bytes(*n) as usize);
            rest = after;
            frame
        })
        .collect();
    assert!(rest.is_empty());
    frames
}

#[test]
fn entry_digest_vectors_and_conflicts() {
    let vector_file = include_str!("../../../../docs/research/2026-12-02-s2-vectors/vectors.json");
    let vectors: serde_json::Value = serde_json::from_str(vector_file).unwrap();
    let entries = ["E1", "E2", "E3", "E4"].map(|name| {
        let entry = &vectors["signed_entries"][name];
        let request = unhex(entry["request"].as_str().unwrap());
        let digest = unhex(entry["digest"].as_str().unwrap());
        assert_eq!(request.len() as u64, entry["request_len"].as_u64().unwrap());
        assert_eq!(request[2..34], repo("R1").0);
        let mut encoded = Vec::new();
        encode_entry(repo("R1"), &s2_frames(&request), |part| {
            encoded.extend_from_slice(part)
        });
        assert_eq!(encoded, request);
        assert_eq!(
            digest_entry(repo("R1"), &s2_frames(&request)).as_slice(),
            digest
        );
        request
    });
    let [e1, e2, e3, e4] = entries.each_ref().map(|entry| s2_frames(entry));

    let mut check = Check::new();
    let first = request_key(0, 1);
    committed(check.settle(first, &e1));
    assert_eq!(check.settle(first, &e4), Settlement::RequestConflict);
    let ordered = request_key(0, 2);
    committed(check.settle(ordered, &e2));
    assert_eq!(check.settle(ordered, &e3), Settlement::RequestConflict);

    let frame = parse_frame(e1[0]).unwrap();
    let signature = second_signature("R", frame.body);
    let resigned = deve_ledger::encode_frame(frame.body, &signature);
    assert_eq!(
        check.settle(first, &[&resigned]),
        Settlement::RequestConflict
    );
    let dup = committed(check.settle(request_key(0, 3), &[&resigned]));
    assert_eq!(
        dup.inline_ops,
        [codec::ReceiptOp {
            id: deve_ledger::op_id(frame.body),
            new: false
        }]
    );
    assert_eq!(
        check.store().kept_signature(&dup.inline_ops[0].id).unwrap(),
        Some(*frame.signature)
    );
    assert_eq!(
        check.settle_at(first, repo("R2"), &e1, None),
        Settlement::RepositoryMismatch
    );
    assert_eq!(check.settle(first, &[]), Settlement::EmptySignedEntry);
}

#[test]
fn flags_and_refused_copy_take_the_occurrence_result() {
    let world = World::build();
    let g = world.get("g1");
    let valid = frame(g);
    let bad = frame_with(g, &forged(g));
    let mut check = Check::new();
    let receipt = committed(check.settle(request_key(0, 0), &[&valid, &valid]));
    assert_eq!(
        receipt
            .inline_ops
            .iter()
            .map(|op| op.new)
            .collect::<Vec<_>>(),
        [true, false]
    );
    let receipt = committed(check.settle(request_key(0, 1), &[&valid, &valid]));
    assert_eq!(
        receipt
            .inline_ops
            .iter()
            .map(|op| op.new)
            .collect::<Vec<_>>(),
        [false, false]
    );
    rejected(
        check.settle(request_key(0, 2), &[&valid, &bad]),
        "BadSignature",
        1,
        Some(g.id),
    );
    rejected(
        check.settle(request_key(0, 3), &[&valid, &[0]]),
        "Malformed{framing}",
        1,
        None,
    );
    assert!(
        check
            .store()
            .table_rows("rejected_seen")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn terminal_receipt_survives_device_revocation() {
    let world = World::build();
    let [g, c, revocation] = ["g1", "c0", "rv1"].map(|id| frame(world.get(id)));
    let mut check = Check::new();
    check.batch(&[&g], None);
    let id = request_key(0, 1);
    let before = committed(check.settle_at(id, repo("R1"), &[&c], Some(10)));
    committed(check.settle(request_key(0, 2), &[&revocation]));
    assert_eq!(
        check.store().revocations_of(&world.id("g1")).unwrap(),
        [world.id("rv1")]
    );
    assert_eq!(
        committed(check.settle_at(id, repo("R1"), &[&c], Some(200))),
        before
    );
}

#[test]
fn rejected_dependency_is_scoped_and_disappears_for_a_new_id() {
    let world = World::build();
    let [d, x8, x8d] = ["t0", "x8", "x8d"].map(|id| frame(world.get(id)));
    let e = text_op(&world, "c0", insert(0, "E"), &[world.id("t0")], &[], 1800);
    let e_frame = frame(&e);
    let mut check = Check::new();
    prepared(&mut check, &world);
    let first = request_key(0, 1);
    rejected(
        check.settle(first, &[&d, &[0]]),
        "Malformed{framing}",
        1,
        None,
    );
    rejected(
        check.settle(request_key(0, 2), &[&d, &[0]]),
        "Malformed{framing}",
        1,
        None,
    );
    assert_eq!(
        check.store().table_rows("rejected_seen").unwrap(),
        [(
            [first.creating_key.0, world.id("t0").0].concat(),
            crate::persistent::versioned(&first.request_id)
        )]
    );
    let id = request_key(0, 3);
    let prior = check.settle(id, &[&e_frame]);
    rejected(prior.clone(), "DependsOnRejectedRequest", 0, Some(e.id));
    assert_eq!(
        check.settle(request_key(1, 3), &[&e_frame]),
        Settlement::Waiting {
            missing: vec![world.id("t0")]
        }
    );
    check.batch(&[&d], Some(40));
    committed(check.settle(request_key(0, 4), &[&e_frame]));
    assert_eq!(check.settle(id, &[&e_frame]), prior);
    rejected(
        check.settle(request_key(0, 5), &[&x8]),
        "WrongRepository",
        0,
        Some(world.id("x8")),
    );
    rejected(
        check.settle(request_key(0, 6), &[&x8d]),
        "DependsOnRejectedRequest",
        0,
        Some(world.id("x8d")),
    );
}

#[test]
fn held_occurrence_with_a_rejected_external_dependency() {
    let world = World::build();
    let mut check = Check::with_options(Limits::uniform(3), 10_000);
    prepared(&mut check, &world);
    let big = text_op(&world, "c0", insert(0, "abc"), &[], &[world.id("c0")], 1801);
    assert_eq!(
        check.batch(&[&frame(&big)], None),
        [Response::New(deve_ledger::State::Held(
            deve_ledger::Hold::CapacityExceeded
        ))]
    );
    let x8 = world.get("x8");
    rejected(
        check.settle(request_key(0, 1), &[&frame(x8)]),
        "WrongRepository",
        0,
        Some(x8.id),
    );
    let q = text_op(&world, "c0", insert(0, "a"), &[big.id], &[x8.id], 1802);
    // Under another key x8 is merely missing, and q is held.
    rejected(
        check.settle(request_key(1, 2), &[&frame(&q)]),
        "DependsOnHeld",
        0,
        Some(q.id),
    );
    rejected(
        check.settle(request_key(0, 2), &[&frame(&q)]),
        "DependsOnRejectedRequest",
        0,
        Some(q.id),
    );
}

pub(super) fn chain(world: &World) -> (crate::support::Signed, crate::support::Signed) {
    let p = text_op(world, "c0", insert(0, "P"), &[world.id("t0")], &[], 1810);
    let q = text_op(world, "c0", insert(0, "Q"), &[p.id], &[], 1811);
    (p, q)
}

#[test]
fn live_claim_excludes_rejected_seen_and_rejudges_with_new_clock() {
    let world = World::build();
    let mut check = Check::new();
    prepared(&mut check, &world);
    let (p, q) = chain(&world);
    let (p_frame, q_frame) = (frame(&p), frame(&q));
    let x_frame = frame(world.get("t0"));
    rejected(
        check.settle(request_key(0, 1), &[&p_frame, &[0]]),
        "Malformed{framing}",
        1,
        None,
    );
    let p_key = request_key(0, 2);
    let q_key = request_key(0, 3);
    let waiting = Settlement::Waiting {
        missing: vec![world.id("t0")],
    };
    assert_eq!(
        check.settle_at(p_key, repo("R1"), &[&p_frame], Some(100)),
        waiting
    );
    assert_eq!(
        check.settle(p_key, &[&q_frame]),
        Settlement::RequestConflict
    );
    assert_eq!(
        check.settle_at(p_key, repo("R1"), &[&p_frame], Some(200)),
        waiting
    );
    assert_eq!(
        check.model.records[&request_key_bytes(p_key)].received,
        Some(200)
    );
    assert_eq!(
        check.settle(q_key, &[&q_frame]),
        Settlement::Waiting {
            missing: vec![p.id]
        }
    );
    check.batch(&[&x_frame], None);
    committed(check.settle(p_key, &[&p_frame]));
    committed(check.settle(q_key, &[&q_frame]));
    assert!(check.store().table_rows("claim_ops").unwrap().is_empty());
}

#[test]
fn delivered_parked_op_can_be_seen_in_a_rejection_and_then_woken() {
    let world = World::build();
    let mut check = Check::new();
    prepared(&mut check, &world);
    let (p, q) = chain(&world);
    let (p_frame, q_frame) = (frame(&p), frame(&q));
    let x_frame = frame(world.get("t0"));
    assert_eq!(
        check.batch(&[&p_frame], Some(100)),
        [Response::New(deve_ledger::State::Parked)]
    );
    rejected(
        check.settle(request_key(0, 1), &[&p_frame, &[0]]),
        "Malformed{framing}",
        1,
        None,
    );
    assert_eq!(
        check.settle(request_key(0, 2), &[&q_frame]),
        Settlement::Waiting {
            missing: vec![p.id]
        }
    );
    let receipt = committed(check.settle(request_key(0, 3), &[&p_frame, &x_frame]));
    assert_eq!(
        receipt.inline_ops,
        [
            codec::ReceiptOp {
                id: p.id,
                new: false
            },
            codec::ReceiptOp {
                id: world.id("t0"),
                new: true
            },
        ]
    );
    assert_eq!(check.model.received[&p.id], Some(100));
    assert_eq!(check.model.received[&world.id("t0")], None);
}

#[test]
fn wide_missing_list_is_complete_sorted_and_external() {
    let world = World::build();
    let mut check = Check::new();
    prepared(&mut check, &world);
    let missing: Vec<_> = (0..1_025u64)
        .map(|i| {
            let mut bytes = [0xab; 32];
            bytes[24..].copy_from_slice(&i.to_be_bytes());
            OpId(bytes)
        })
        .collect();
    let p = text_op(&world, "c0", insert(0, "P"), &[], &[missing[0]], 1812);
    let mut deps = missing.clone();
    deps.push(world.id("c0"));
    let q = text_op(&world, "c0", insert(0, "Q"), &[p.id], &deps, 1813);
    let (p_frame, q_frame) = (frame(&p), frame(&q));
    assert_eq!(
        check.settle(request_key(0, 1), &[&q_frame, &p_frame, &q_frame]),
        Settlement::Waiting { missing }
    );
}
