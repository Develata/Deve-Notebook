use crate::fixture::{
    admit, doc_edit, first_doc, hot_options, move_node, open, request, seed, start, tree,
};
use crate::harness::{descriptor, frame, insert, node, text_op};
use crate::persistent::{Directory, NO_TIME};
use crate::support::{Signed, World, repo};
use deve_ledger::store::{
    CrashEvent, Limits, Options, ReceiptState, Settlement, Store, StoreError, with_crash_observer,
};
use deve_ledger::{Hold, Ledger, Response, State};
use deve_model::DocId;
use std::cell::Cell;
use std::rc::Rc;

#[cfg(feature = "store-metrics")]
use crate::fixture::make_doc;
#[cfg(feature = "store-metrics")]
use deve_model::{NodeId, OpId};

/// The resident documents, most recent first, each charged what it holds.
fn resident(store: &Store, expected: &[DocId]) {
    let docs: Vec<_> = store.test_hot().into_iter().map(|(doc, _)| doc).collect();
    assert_eq!(docs, expected);
    store.test_check_hot().unwrap();
}

/// The charge of each op's document after the op, with every replica kept,
/// after the ops of `names`. A charge follows the containers' layout, so
/// budgets are taken from here and not written down.
fn charges(world: &World, names: &[&str], ops: &[&Signed]) -> Vec<u64> {
    let dir = Directory::new();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, world, names);
    let charge = |op: &&Signed| {
        admit(&mut store, op);
        store.test_hot()[0].1
    };
    ops.iter().map(charge).collect()
}

#[test]
fn hot_lru_a_b_a_and_read_does_not_promote() {
    let dir = Directory::new();
    let world = World::build();
    let too_large = text_op(&world, "c0", insert(0, "z"), &[world.id("tX")], &[], 1000);
    let next = text_op(&world, "c0", insert(0, "y"), &[too_large.id], &[], 1001);
    let [t0, x, y] = ["t0", "tX", "tm"].map(|name| world.get(name));
    let of = charges(&world, &["g1", "c0", "m1"], &[t0, x, &too_large, &next, y]);
    // Room for A with three ops, and neither for both nor for A with four.
    let budget = of[2];
    assert!(budget < of[3] && budget >= of[4] && budget < of[0] + of[4]);
    let options = hot_options(budget);
    let mut store = start(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "m1"]);
    let a = first_doc(&world);
    let b = node(&world, "m1");
    resident(&store, &[]);
    admit(&mut store, world.get("t0"));
    resident(&store, &[a]);
    admit(&mut store, world.get("tm"));
    resident(&store, &[b]);
    store.set_a3_counting(true);
    assert_eq!(store.text(&a).unwrap().as_deref(), Some("ab"));
    resident(&store, &[b]);
    assert_eq!(store.take_a3_counters().trusted_replay, 1);
    admit(&mut store, world.get("tX"));
    let c = store.take_a3_counters();
    assert_eq!(c.hot_hits, 0);
    assert_eq!(c.trusted_replay, 1);
    resident(&store, &[a]);
    admit(&mut store, &too_large);
    let c = store.take_a3_counters();
    assert_eq!(c.hot_hits, 1);
    assert_eq!(c.trusted_replay, 0);
    resident(&store, &[a]);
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
    resident(&store, &[b, a]);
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
    resident(&store, &[b, a]);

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
    resident(&store, &[a]);
    admit(&mut store, &bb);
    assert_eq!(store.take_a3_counters().trusted_replay, 1);
    resident(&store, &[b, a]);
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
    resident(&store, &[b, a]);
    assert_eq!(
        settle(&mut store),
        Settlement::Waiting {
            missing: vec![unblock.id]
        }
    );
    resident(&store, &[b]);
    admit(&mut store, &unblock);
    resident(&store, &[b]);
    let receipt = settle(&mut store);
    assert!(matches!(&receipt, Settlement::Receipt(r) if r.state == ReceiptState::Committed));
    resident(&store, &[b, a]);
    assert_eq!(settle(&mut store), receipt);
    assert_eq!(
        store.deliver(&frame(append), NO_TIME).unwrap(),
        Response::Duplicate(State::Admitted)
    );
    resident(&store, &[b, a]);
    store.fail_rebuild_before_commit();
    assert!(matches!(
        store.rebuild_derived(),
        Err(StoreError::InjectedRebuildFault)
    ));
    resident(&store, &[b, a]);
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
    // Room for one of the two documents at a time.
    let one = charges(
        &world,
        &["g1", "c0", "m1"],
        &[world.get("t0"), world.get("tm")],
    );
    for budget in [0, one[0] + one[1] - 1, u64::MAX] {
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
    let dir = Directory::new();
    let world = World::build();
    // Three documents of one op, and one of two.
    let append = text_op(&world, "c0", insert(1, "y"), &[world.id("t0")], &[], 2_005);
    let of = charges(&world, &["g1", "c0"], &[world.get("t0"), &append]);
    let budget = 3 * of[0] + of[1];
    let mut store = start(&dir, hot_options(budget));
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
    assert!(before <= budget && before + incoming > budget);
    println!(
        "budget={} B, MRU to LRU [A,D,C,B] ({before} B) + E ({incoming} B) -> [E,A,D,C] ({} B); evicted B",
        budget,
        after.iter().map(|(_, charge)| charge).sum::<u64>(),
    );
}

#[cfg(feature = "store-metrics")]
#[test]
fn hot_budget_below_the_smallest_replica_drops_each_between_transactions() {
    let dir = Directory::new();
    let world = World::build();
    let smallest = charges(&world, &["g1", "c0"], &[world.get("t0")])[0];
    let mut store = start(&dir, hot_options(smallest - 1));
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

/// The shared suites at `SMALL_BUDGET` keep two small replicas and evict
/// for a third.
#[cfg(feature = "store-metrics")]
#[test]
fn hot_budget_small_is_between_two_and_three_replicas() {
    let world = World::build();
    let one = charges(&world, &["g1", "c0"], &[world.get("t0")])[0];
    assert!((2 * one..3 * one).contains(&super::SMALL_BUDGET), "{one} B");
}
