//! D: a second write on the same handle exposes leaked trial state.

use super::rules::{chain, prepared, rejected};
use super::*;
use crate::harness::{frame, insert, node, signed, text_op};
use crate::support::World;
use deve_ledger::{Response, State};
use deve_model::{IntentId, NodeRef, Payload};

#[test]
fn creating_move_is_replayed_after_rejection_on_the_same_handle() {
    let world = World::build();
    let mut check = Check::new();
    let [g, m] = ["g1", "c0"].map(|name| frame(world.get(name)));
    check.batch(&[&g], None);
    rejected(
        check.settle_live(request_key(0, 1), repo("R1"), &[&m, &[0]], None),
        "Malformed{framing}",
        1,
        None,
    );
    assert_eq!(
        check.batch_live(&[&m], None),
        [Response::New(State::Admitted)]
    );
    check.reopen();
}

#[test]
fn terminal_lookup_skips_creating_move_on_the_same_handle() {
    let world = World::build();
    let mut check = Check::new();
    let [g, m] = ["g1", "c0"].map(|name| frame(world.get(name)));
    check.batch(&[&g], None);
    let key = request_key(0, 1);
    let pin = repo("R1");
    let frames: &[&[u8]] = &[&m, &[0]];
    let first = check.settle_live(key, pin, frames, Some(100));
    rejected(first.clone(), "Malformed{framing}", 1, None);
    assert_eq!(check.settle_live(key, pin, frames, Some(200)), first);
    assert_eq!(
        check.settle_live(key, pin, &[&m], Some(300)),
        Settlement::RequestConflict
    );
    assert_eq!(
        check.batch_live(&[&m], None),
        [Response::New(State::Admitted)]
    );
    check.reopen();
}

#[test]
fn invisible_move_is_replayed_after_waiting_on_the_same_handle() {
    let world = World::build();
    let mut check = Check::new();
    prepared(&mut check, &world);
    let mut op = world.get("c0").op.clone();
    op.intent = IntentId::from_u64(2100);
    op.parents = [world.id("c0")].into_iter().collect();
    op.auth_deps = Default::default();
    let Payload::Move(m) = &mut op.payload else {
        panic!("creating move")
    };
    m.child = NodeRef::Existing(node(&world, "c0"));
    let m = signed(op, "D1");
    let (p, _) = chain(&world);
    let (m_frame, p_frame) = (frame(&m), frame(&p));
    let before = check.store().snapshot().unwrap();
    assert_eq!(
        check.settle_live(request_key(0, 1), repo("R1"), &[&m_frame, &p_frame], None),
        Settlement::Waiting {
            missing: vec![world.id("t0")]
        }
    );
    assert_eq!(check.store().snapshot().unwrap(), before);
    assert_eq!(
        check.batch_live(&[&m_frame], None),
        [Response::New(State::Admitted)]
    );
    check.reopen();
}

#[test]
fn capacity_hold_does_not_leak_on_the_same_handle() {
    let world = World::build();
    let mut check = Check::with_options(Limits::uniform(3), 10_000);
    prepared(&mut check, &world);
    let big = text_op(&world, "c0", insert(0, "abc"), &[], &[world.id("c0")], 2101);
    rejected(
        check.settle_live(request_key(0, 1), repo("R1"), &[&frame(&big)], None),
        "CapacityExceeded",
        0,
        Some(big.id),
    );
    let small = text_op(&world, "c0", insert(0, "a"), &[], &[world.id("c0")], 2102);
    assert_eq!(
        check.batch_live(&[&frame(&small)], None),
        [Response::New(State::Admitted)]
    );
    check.reopen();
}

#[test]
fn terminal_lookup_skips_capacity_hold_on_the_same_handle() {
    let world = World::build();
    let mut check = Check::with_options(Limits::uniform(3), 10_000);
    prepared(&mut check, &world);
    let big = text_op(&world, "c0", insert(0, "abc"), &[], &[world.id("c0")], 2101);
    let big_frame = frame(&big);
    let key = request_key(0, 1);
    let pin = repo("R1");
    let first = check.settle_live(key, pin, &[&big_frame], Some(100));
    rejected(first.clone(), "CapacityExceeded", 0, Some(big.id));
    assert_eq!(check.settle_live(key, pin, &[&big_frame], Some(200)), first);
    let small = text_op(&world, "c0", insert(0, "a"), &[], &[world.id("c0")], 2102);
    assert_eq!(
        check.batch_live(&[&frame(&small)], None),
        [Response::New(State::Admitted)]
    );
    check.reopen();
}

#[test]
fn late_range_failure_rolls_back_text_and_woken_ops_on_the_same_handle() {
    let world = World::build();
    let mut check = Check::new();
    prepared(&mut check, &world);
    let (p, _) = chain(&world);
    let p_frame = frame(&p);
    let x = world.get("t0");
    let x_frame = frame(x);
    let bad = text_op(&world, "c0", insert(99, "bad"), &[x.id], &[], 2103);
    let bad_frame = frame(&bad);
    assert_eq!(
        check.batch(&[&p_frame], Some(100)),
        [Response::New(State::Parked)]
    );
    let old = ledger_tables(check.store());
    rejected(
        check.settle_live(request_key(0, 1), repo("R1"), &[&x_frame, &bad_frame], None),
        "OutOfRange",
        1,
        Some(bad.id),
    );
    assert_eq!(
        check.store().pending_usage().unwrap(),
        deve_ledger::store::Pending {
            rows: 1,
            bytes: p_frame.len() as u64
        }
    );
    assert_eq!(ledger_tables(check.store()), old);
    assert_eq!(check.store().state(&p.id).unwrap(), Some(State::Parked));
    assert_eq!(check.store().text(&node(&world, "c0")).unwrap(), None);
    assert_eq!(
        check.batch_live(&[&x_frame], None),
        [Response::New(State::Admitted)]
    );
    assert_eq!(check.store().state(&p.id).unwrap(), Some(State::Admitted));
    check.reopen();
}
