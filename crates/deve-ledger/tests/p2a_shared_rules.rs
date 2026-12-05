//! Regression cases from P2a-0's cross-model review.

mod common;
mod harness;
mod support;

use common::fixtures::FIXTURES;
use deve_ledger::{Ledger, Rejection, Response, State};
use deve_model::IntentId;
use harness::{frame, ledger, signed, text_op};
use support::World;

fn deliver_prefix(ledger: &mut Ledger, world: &World, stop: &str) {
    for row in FIXTURES.iter().take_while(|r| r.id != stop) {
        ledger.deliver(&frame(world.get(row.id)));
    }
}

#[test]
fn wrong_parent_dag_precedes_an_earlier_invisible_parent() {
    let world = World::build();
    let mut ledger = ledger(&[1]);
    deliver_prefix(&mut ledger, &world, "r3");
    assert_eq!(ledger.state(&world.id("k1")), Some(State::Admitted));

    let invisible = world.id("k1");
    let wrong_dag = (8000..)
        .map(|intent| {
            let mut op = world.get("g1").op.clone();
            op.intent = IntentId::from_u64(intent);
            signed(op, "R")
        })
        .find(|g| g.id > invisible)
        .unwrap();
    assert_eq!(
        ledger.deliver(&frame(&wrong_dag)),
        Response::New(State::Admitted)
    );
    let child = text_op(
        &world,
        "c0",
        harness::insert(0, "faults"),
        &[invisible, wrong_dag.id],
        &[],
        8800,
    );
    assert_eq!(child.op.parents.iter().next(), Some(&invisible));
    assert_eq!(
        ledger.deliver(&frame(&child)),
        Response::New(State::Rejected(Rejection::WrongParentDag))
    );
}

#[test]
fn past_walks_for_revert_anchor_revocation_and_existing_move() {
    let world = World::build();
    for (row, verdict, walks) in [
        ("v1", "new:admitted", 2),
        ("AN1", "new:InvalidAnchor:NotVisible", 2),
        ("r1", "new:admitted", 1),
        ("m5", "new:admitted", 2),
    ] {
        let mut ledger = ledger(&[1]);
        deliver_prefix(&mut ledger, &world, row);
        let before = ledger.past_walks();
        assert_eq!(
            ledger.deliver(&frame(world.get(row))).to_string(),
            verdict,
            "{row}"
        );
        assert_eq!(ledger.past_walks() - before, walks, "{row}");
    }
}
