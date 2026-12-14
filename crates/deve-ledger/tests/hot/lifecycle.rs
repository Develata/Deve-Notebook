use crate::fixture::{
    admit, doc_edit, first_doc, hot_options, move_node, open, request, seed, start, tree,
};
use crate::harness::{descriptor, frame, insert, node, text_op};
use crate::persistent::{Directory, NO_TIME};
use crate::support::{World, repo};
use deve_ledger::store::{
    CrashEvent, Limits, Options, ReceiptState, Settlement, Store, StoreError, with_crash_observer,
};
use deve_ledger::{Hold, Ledger, Response, State};
use deve_model::DocId;
use std::cell::Cell;
use std::rc::Rc;

#[cfg(feature = "store-metrics")]
use crate::{fixture::make_doc, support::Signed};
#[cfg(feature = "store-metrics")]
use deve_model::{NodeId, OpId};

fn resident(store: &Store, expected: &[(DocId, u64)]) {
    assert_eq!(store.test_hot(), expected);
    store.test_check_hot().unwrap();
}

#[test]
fn hot_lru_a_b_a_and_read_does_not_promote() {
    let dir = Directory::new();
    let world = World::build();
    let options = hot_options(5_100);
    let mut store = start(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "m1"]);
    let a = first_doc(&world);
    let b = node(&world, "m1");
    resident(&store, &[]);
    admit(&mut store, world.get("t0"));
    resident(&store, &[(a, 4_762)]);
    admit(&mut store, world.get("tm"));
    resident(&store, &[(b, 4_757)]);
    store.set_a3_counting(true);
    assert_eq!(store.text(&a).unwrap().as_deref(), Some("ab"));
    resident(&store, &[(b, 4_757)]);
    assert_eq!(store.take_a3_counters().trusted_replay, 1);
    admit(&mut store, world.get("tX"));
    let c = store.take_a3_counters();
    assert_eq!(c.hot_hits, 0);
    assert_eq!(c.trusted_replay, 1);
    resident(&store, &[(a, 4_915)]);
    let too_large = text_op(&world, "c0", insert(0, "z"), &[world.id("tX")], &[], 1000);
    admit(&mut store, &too_large);
    let c = store.take_a3_counters();
    assert_eq!(c.hot_hits, 1);
    assert_eq!(c.trusted_replay, 0);
    resident(&store, &[(a, 5_068)]);
    let next = text_op(&world, "c0", insert(0, "y"), &[too_large.id], &[], 1001);
    admit(&mut store, &next);
    resident(&store, &[]);
    store.close().unwrap();
    let store = open(&dir, options);
    assert_eq!(store.text(&a).unwrap().as_deref(), Some("yzXab"));
}

#[test]
fn hot_rejected_trial_drops_applied_and_woken_then_held_replicas() {
    let dir = Directory::new();
    let world = World::build();
    let options = Options {
        limits: Limits {
            chars: 6,
            ..Limits::default()
        },
        ..hot_options(u64::MAX)
    };
    let mut store = start(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "m1", "t0", "tm"]);
    let a = first_doc(&world);
    let b = node(&world, "m1");
    resident(&store, &[(b, 4_757), (a, 4_762)]);
    let trigger = world.get("tX");
    let waiter = doc_edit(
        &world,
        b,
        insert(0, "12345"),
        &[world.id("tm")],
        &[trigger.id],
        1000,
    );
    assert_eq!(
        store.deliver(&frame(&waiter), NO_TIME).unwrap(),
        Response::New(State::Parked)
    );
    resident(&store, &[(b, 4_757), (a, 4_762)]);

    let held = Rc::new(Cell::new(0));
    let trace = held.clone();
    let answer = with_crash_observer(
        move |event| {
            if matches!(
                event,
                CrashEvent::Barrier {
                    site: "text_hold",
                    phase: "after",
                    ..
                }
            ) {
                trace.set(trace.get() + 1);
            }
        },
        false,
        || {
            store.settle_signed_entry(
                request(1),
                repo("R1"),
                [1; 32],
                &[&frame(trigger), b"refused"],
                NO_TIME,
            )
        },
    )
    .unwrap();
    assert_eq!(
        held.get(),
        1,
        "woken trial op reached stage 12 after kernel success"
    );
    assert!(
        matches!(answer, Settlement::Receipt(receipt) if matches!(receipt.state, ReceiptState::Rejected { .. }))
    );
    assert_eq!(store.state(&trigger.id).unwrap(), None);
    assert_eq!(store.state(&waiter.id).unwrap(), Some(State::Parked));
    assert!(!store.is_held(&b).unwrap());
    resident(&store, &[]);

    store.set_a3_counting(true);
    let aa = text_op(&world, "c0", insert(0, "a"), &[world.id("t0")], &[], 1001);
    let bb = doc_edit(&world, b, insert(0, "b"), &[world.id("tm")], &[], 1002);
    admit(&mut store, &aa);
    assert_eq!(store.take_a3_counters().trusted_replay, 1);
    resident(&store, &[(a, 4_915)]);
    admit(&mut store, &bb);
    assert_eq!(store.take_a3_counters().trusted_replay, 1);
    resident(&store, &[(b, 4_910), (a, 4_915)]);
    let snapshot = store.snapshot().unwrap();
    store.close().unwrap();
    assert_eq!(open(&dir, options).snapshot().unwrap(), snapshot);
}

#[test]
fn hot_waiting_trial_claim_replacement_terminal_and_rebuild() {
    let dir = Directory::new();
    let world = World::build();
    let options = hot_options(u64::MAX);
    let mut store = start(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "m1", "t0", "tm"]);
    let a = first_doc(&world);
    let b = node(&world, "m1");
    let append = world.get("tX");
    let unblock = doc_edit(&world, b, insert(0, "b"), &[world.id("tm")], &[], 1000);
    let blocked = doc_edit(&world, b, insert(0, "c"), &[unblock.id], &[], 1001);
    let frames = [&frame(append)[..], &frame(&blocked)[..]];
    let settle = |store: &mut Store| {
        store
            .settle_signed_entry(request(2), repo("R1"), [2; 32], &frames, NO_TIME)
            .unwrap()
    };
    resident(&store, &[(b, 4_757), (a, 4_762)]);
    assert_eq!(
        settle(&mut store),
        Settlement::Waiting {
            missing: vec![unblock.id]
        }
    );
    resident(&store, &[(b, 4_757)]);
    admit(&mut store, &unblock);
    resident(&store, &[(b, 4_910)]);
    let receipt = settle(&mut store);
    assert!(matches!(&receipt, Settlement::Receipt(r) if r.state == ReceiptState::Committed));
    resident(&store, &[(b, 5_063), (a, 4_915)]);
    assert_eq!(settle(&mut store), receipt);
    assert_eq!(
        store.deliver(&frame(append), NO_TIME).unwrap(),
        Response::Duplicate(State::Admitted)
    );
    resident(&store, &[(b, 5_063), (a, 4_915)]);
    store.fail_rebuild_before_commit();
    assert!(matches!(
        store.rebuild_derived(),
        Err(StoreError::InjectedRebuildFault)
    ));
    resident(&store, &[(b, 5_063), (a, 4_915)]);
    store.rebuild_derived().unwrap();
    resident(&store, &[]);
    let snapshot = store.snapshot().unwrap();
    store.close().unwrap();
    let mut store = open(&dir, options);
    assert_eq!(store.snapshot().unwrap(), snapshot);
    assert_eq!(settle(&mut store), receipt);
    resident(&store, &[]);
}

#[test]
fn hot_differential_three_budgets_and_raise_after_hold() {
    let world = World::build();
    let a = first_doc(&world);
    for budget in [0, 5_100, u64::MAX] {
        let dir = Directory::new();
        let options = Options {
            limits: Limits::uniform(5),
            ..hot_options(budget)
        };
        let mut store = start(&dir, options);
        let mut ledger = Ledger::new(repo("R1"), &descriptor(), &[1]).unwrap();
        ledger.set_capacity_limit(5);
        for name in ["g1", "c0", "tX", "m1", "tm", "t0", "m2", "t0"] {
            let wire = frame(world.get(name));
            assert_eq!(
                store.deliver(&wire, NO_TIME).unwrap(),
                ledger.deliver(&wire),
                "budget={budget} {name}"
            );
            assert_eq!(store.snapshot().unwrap(), ledger.snapshot());
            store.test_check_hot().unwrap();
        }
        let before = store.snapshot().unwrap();
        let unchanged = tree(
            &world,
            &[world.id("m2")],
            move_node(node(&world, "m1"), "b.md"),
            999,
        );
        let wire = frame(&unchanged);
        assert_eq!(ledger.deliver(&wire), Response::New(State::Admitted));
        assert_eq!(
            store.deliver(&wire, NO_TIME).unwrap(),
            Response::New(State::Admitted)
        );
        let after = store.snapshot().unwrap();
        assert_eq!(after.tree.nodes, before.tree.nodes);
        assert_eq!(after, ledger.snapshot());
        store.test_check_hot().unwrap();
        let held = text_op(&world, "c0", insert(0, "XY"), &[world.id("tX")], &[], 1000);
        assert_eq!(
            store.deliver(&frame(&held), NO_TIME).unwrap(),
            ledger.deliver(&frame(&held))
        );
        assert_eq!(
            store.state(&held.id).unwrap(),
            Some(State::Held(Hold::CapacityExceeded))
        );
        assert!(store.test_hot().iter().all(|(doc, _)| *doc != a));
        store.test_check_hot().unwrap();
        store.close().unwrap();
        let options = Options {
            limits: Limits::uniform(10),
            ..options
        };
        store = open(&dir, options);
        ledger.set_capacity_limit(10);
        ledger.raise_limits();
        assert_eq!(store.snapshot().unwrap(), ledger.snapshot());
        store.test_check_hot().unwrap();
        let next = text_op(&world, "c0", insert(0, "!"), &[held.id], &[], 1001);
        assert_eq!(
            store.deliver(&frame(&next), NO_TIME).unwrap(),
            ledger.deliver(&frame(&next))
        );
        assert_eq!(store.snapshot().unwrap(), ledger.snapshot());
        store.test_check_hot().unwrap();
        store.close().unwrap();
        assert_eq!(open(&dir, options).snapshot().unwrap(), ledger.snapshot());
    }
}

#[cfg(feature = "store-metrics")]
#[test]
fn hot_budget_four_replicas_differential_evicts_least_recently_used_replica() {
    const FOUR_REPLICA_BUDGET: u64 = 20_000;
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(FOUR_REPLICA_BUDGET));
    let mut ledger = Ledger::new(repo("R1"), &descriptor(), &[1]).unwrap();
    let mut deliver = |store: &mut Store, op: &Signed| {
        let wire = frame(op);
        let expected = ledger.deliver(&wire);
        assert_eq!(expected, Response::New(State::Admitted), "{:?}", op.op);
        assert_eq!(store.deliver(&wire, NO_TIME).unwrap(), expected);
        assert_eq!(store.snapshot().unwrap(), ledger.snapshot());
        store.test_check_hot().unwrap();
    };

    for name in ["g1", "c0"] {
        deliver(&mut store, world.get(name));
    }
    let a = first_doc(&world);
    let mut previous = world.id("c0");
    let [b, c, d, e] = [
        (1_000, "b.md"),
        (1_001, "c.md"),
        (1_002, "d.md"),
        (1_003, "e.md"),
    ]
    .map(|(intent, name)| {
        let create = tree(&world, &[previous], make_doc(name), intent);
        deliver(&mut store, &create);
        previous = create.id;
        NodeId(create.id.0)
    });
    let resident_docs = |store: &Store| {
        store
            .test_hot()
            .into_iter()
            .map(|(doc, _)| doc)
            .collect::<Vec<_>>()
    };
    let inserts = [(2_000, a), (2_001, b), (2_002, c), (2_003, d), (2_004, e)]
        .map(|(intent, doc)| doc_edit(&world, doc, insert(0, "x"), &[], &[OpId(doc.0)], intent));
    for op in &inserts[..4] {
        deliver(&mut store, op);
    }
    assert_eq!(resident_docs(&store), [d, c, b, a]);

    let refresh_a = doc_edit(&world, a, insert(1, "y"), &[inserts[0].id], &[], 2_005);
    deliver(&mut store, &refresh_a);
    assert_eq!(resident_docs(&store), [a, d, c, b]);
    let before: u64 = store.test_hot().iter().map(|(_, charge)| charge).sum();
    deliver(&mut store, &inserts[4]);
    assert_eq!(resident_docs(&store), [e, a, d, c]);
    let after = store.test_hot();
    let incoming = after[0].1;
    assert!(before + incoming > FOUR_REPLICA_BUDGET);
    println!(
        "budget={} B, MRU to LRU [A,D,C,B] ({before} B) + E ({incoming} B) -> [E,A,D,C] ({} B); evicted B",
        FOUR_REPLICA_BUDGET,
        after.iter().map(|(_, charge)| charge).sum::<u64>(),
    );
}

#[cfg(feature = "store-metrics")]
#[test]
fn hot_budget_below_fixed_term_drops_each_judging_replica_between_transactions() {
    const SUB_FIXED_TERM_BUDGET: u64 = deve_ledger::store::JudgingReplica::COEFFICIENTS[3] - 1;
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(SUB_FIXED_TERM_BUDGET));
    seed(&mut store, &world, &["g1", "c0"]);
    store.set_a3_counting(true);
    admit(&mut store, world.get("t0"));
    resident(&store, &[]);
    store.take_a3_counters();

    let mut tip = world.id("t0");
    for intent in 1000..1005 {
        let append = text_op(&world, "c0", insert(0, "z"), &[tip], &[], intent);
        admit(&mut store, &append);
        resident(&store, &[]);
        let work = store.take_a3_counters();
        assert_eq!(work.hot_hits, 0);
        assert_eq!(work.trusted_replay, intent - 999);
        tip = append.id;
    }
}
