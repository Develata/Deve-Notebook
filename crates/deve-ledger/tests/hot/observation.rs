use crate::fixture::{doc_edit, first_doc, hot_options, open, request, seed, start};
use crate::harness::{frame, insert, node, text_op};
use crate::persistent::{Directory, NO_TIME};
use crate::support::{World, repo};
use deve_crdt::text::{TextReplica, VisibleChange};
use deve_ledger::store::{
    AdmittedChanges, CrashEvent, Limits, Options, ReceiptState, Settlement, Slice, StoreError,
    with_commit_failure, with_crash_observer,
};
use deve_ledger::{Hold, Response, State};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

#[test]
fn hot_observation_wake_replays_to_cold_visible_characters() {
    let world = World::build();
    let dir = Directory::new();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0", "m1", "t0", "tm"]);
    let a = first_doc(&world);
    let b = node(&world, "m1");
    let mut ropes: BTreeMap<_, _> = [a, b]
        .into_iter()
        .map(|doc| (doc, store.test_load_text(doc).unwrap().visible()))
        .collect();
    let trigger = world.get("tX");
    let wake = doc_edit(
        &world,
        b,
        insert(0, "β"),
        &[world.id("tm")],
        &[trigger.id],
        1000,
    );
    assert_eq!(
        store.deliver(&frame(&wake), NO_TIME).unwrap(),
        Response::New(State::Parked)
    );
    store.set_a3_counting(true);
    let (answer, changes) = store
        .deliver_observed(&frame(trigger), &[a, b, a], NO_TIME)
        .unwrap();
    assert_eq!(answer, Response::New(State::Admitted));
    assert_eq!(
        changes
            .iter()
            .map(|entry| (entry.doc, entry.op))
            .collect::<Vec<_>>(),
        [(a, trigger.id), (b, wake.id)]
    );
    for AdmittedChanges { doc, changes, .. } in changes {
        let rope = ropes.get_mut(&doc).unwrap();
        for change in changes {
            match change {
                VisibleChange::Insert { pos, chars } => {
                    rope.splice(pos as usize..pos as usize, chars);
                }
                VisibleChange::Delete { pos, len } => {
                    let end = pos
                        .checked_add(len)
                        .expect("observed deletion is in the viewer");
                    rope.drain(pos as usize..end as usize);
                }
            }
        }
        assert_eq!(store.test_load_text(doc).unwrap().visible(), *rope);
    }
    let (duplicate, changes) = store
        .deliver_observed(&frame(trigger), &[a, b], NO_TIME)
        .unwrap();
    assert_eq!(duplicate, Response::Duplicate(State::Admitted));
    assert!(changes.is_empty());
    let counters = store.take_a3_counters();
    assert_eq!(counters.judgment_kernel_walk_steps, 0);
    assert_eq!(counters.hot_hits, 2);
    store.test_check_hot().unwrap();
}

#[test]
fn hot_observation_discards_rejected_waiting_held_and_failed_commit() {
    let world = World::build();
    let dir = Directory::new();
    let options = Options {
        limits: Limits {
            chars: 4,
            ..Limits::default()
        },
        ..hot_options(u64::MAX)
    };
    let mut store = start(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    let doc = first_doc(&world);
    let trigger = frame(world.get("tX"));
    let (reject, changes) = store
        .settle_signed_entry_observed(
            request(1),
            repo("R1"),
            [1; 32],
            &[&trigger, b"refused"],
            &[doc],
            NO_TIME,
        )
        .unwrap();
    assert!(
        matches!(reject, Settlement::Receipt(r) if matches!(r.state, ReceiptState::Rejected { .. }))
    );
    assert!(changes.is_empty());
    let wait = frame(&text_op(
        &world,
        "c0",
        insert(0, "w"),
        &[deve_model::OpId([72; 32])],
        &[],
        1000,
    ));
    let (waiting, changes) = store
        .settle_signed_entry_observed(
            request(2),
            repo("R1"),
            [2; 32],
            &[&trigger, &wait],
            &[doc],
            NO_TIME,
        )
        .unwrap();
    assert!(matches!(waiting, Settlement::Waiting { .. }));
    assert!(changes.is_empty());

    let held = frame(&text_op(
        &world,
        "c0",
        insert(0, "xy"),
        &[world.id("t0")],
        &[],
        1001,
    ));
    let refusal = with_commit_failure(|| store.deliver_observed(&trigger, &[doc], NO_TIME));
    assert!(matches!(refusal, Err(StoreError::Commit(_))));
    assert!(store.test_hot().is_empty());
    store.close().unwrap();
    let mut store = open(&dir, options);
    assert_eq!(store.state(&world.id("tX")).unwrap(), None);
    let (answer, changes) = store.deliver_observed(&held, &[doc], NO_TIME).unwrap();
    assert_eq!(answer, Response::New(State::Held(Hold::CapacityExceeded)));
    assert!(changes.is_empty());
}

#[test]
fn hot_observation_refuses_a_document_with_a_branch() {
    let dir = Directory::new();
    let w = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &w, &["g1", "g2", "c0", "t0"]);
    let doc = first_doc(&w);
    assert!(
        matches!(store.deliver_observed(&frame(w.get("k1")), &[doc], NO_TIME),
        Err(StoreError::ObservationBranch(found)) if found == doc)
    );
    assert!(store.test_hot().is_empty());
    assert!(matches!(store.text(&doc), Err(StoreError::StoreStopped)));
}

#[test]
fn hot_observation_precheck_refusal_keeps_the_handle_and_replicas_live() {
    let dir = Directory::new();
    let w = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &w, &["g1", "g2", "c0", "t0", "k1"]);
    let doc = first_doc(&w);
    let next = w.get("tX");
    let wire = frame(next);
    let hot = store.test_hot();
    assert!(!hot.is_empty());
    let tree = store.test_tree().clone();
    let held = store.is_held(&doc).unwrap();
    let delivery = store.table_rows("delivery").unwrap();
    let key = request(1);

    assert!(matches!(
        store.deliver_observed(&wire, &[doc], NO_TIME),
        Err(StoreError::ObservationBranch(found)) if found == doc
    ));
    assert!(matches!(
        store.settle_signed_entry_observed(key, repo("R1"), [1; 32], &[&wire], &[doc], NO_TIME),
        Err(StoreError::ObservationBranch(found)) if found == doc
    ));
    assert_eq!(store.test_tree(), &tree);
    assert_eq!(store.is_held(&doc).unwrap(), held);
    assert_eq!(store.test_hot(), hot);
    assert_eq!(store.table_rows("delivery").unwrap(), delivery);
    assert_eq!(store.state(&next.id).unwrap(), None);
    assert!(store.table_rows("requests").unwrap().is_empty());
    store.test_check_hot().unwrap();

    assert_eq!(
        store.deliver(&wire, NO_TIME).unwrap(),
        Response::New(State::Admitted)
    );
    assert!(store.text(&doc).unwrap().is_some());
    store.test_check_hot().unwrap();
}

#[test]
fn hot_slice_honors_bytes_time_and_first_frame() {
    let w = World::build();
    let dir = Directory::new();
    let mut store = start(&dir, hot_options(0));
    seed(&mut store, &w, &["g1", "c0"]);
    let a = frame(w.get("t0"));
    let b = frame(w.get("tX"));
    let c = frame(&text_op(&w, "c0", insert(0, "!"), &[w.id("tX")], &[], 1000));
    let time = Duration::from_millis(4);
    let commit_count = Rc::new(Cell::new(0));
    let observed = commit_count.clone();
    let (answers, consumed) = with_crash_observer(
        move |event| {
            if matches!(event, CrashEvent::Committed(_)) {
                observed.set(observed.get() + 1);
            }
        },
        false,
        || {
            store.test_deliver_slice(
                &[&a, &b, &c],
                Slice {
                    bytes: a.len() + b.len(),
                    time,
                },
                NO_TIME,
                || || Duration::ZERO,
            )
        },
    )
    .unwrap();
    assert_eq!(consumed, 2);
    assert_eq!(answers, [Response::New(State::Admitted); 2]);
    assert_eq!(commit_count.get(), 1);
    let sample = Cell::new(0);
    let (answers, consumed) = store
        .test_deliver_slice(
            &[&c, &a],
            Slice {
                bytes: usize::MAX,
                time,
            },
            NO_TIME,
            || {
                || {
                    sample.set(sample.get() + 1);
                    Duration::from_millis(4)
                }
            },
        )
        .unwrap();
    assert_eq!(sample.get(), 1);
    assert_eq!(consumed, 1);
    assert_eq!(answers, [Response::New(State::Admitted)]);
    let (answers, consumed) = store
        .test_deliver_slice(
            &[&a, &b],
            Slice {
                bytes: a.len() - 1,
                time,
            },
            NO_TIME,
            || || Duration::ZERO,
        )
        .unwrap();
    assert_eq!(consumed, 1);
    assert_eq!(answers, [Response::Duplicate(State::Admitted)]);
    let malformed = vec![0; 4 * 1024 * 1024 + 1];
    let (answers, consumed) = store
        .test_deliver_slice(
            &[&malformed, &a],
            Slice {
                bytes: usize::MAX,
                time,
            },
            NO_TIME,
            || || Duration::ZERO,
        )
        .unwrap();
    assert_eq!(consumed, 1);
    assert!(matches!(answers.as_slice(), [Response::CopyRefused(_)]));
}

#[test]
fn hot_slice_clock_starts_before_the_write_transaction() {
    let w = World::build();
    let dir = Directory::new();
    let mut store = start(&dir, hot_options(0));
    seed(&mut store, &w, &["g1", "c0"]);
    let elapsed = Rc::new(Cell::new(Duration::ZERO));
    let observed = elapsed.clone();
    let (answers, consumed) = with_crash_observer(
        move |event| {
            if matches!(event, CrashEvent::Begin(_)) {
                observed.set(observed.get() + Duration::from_millis(4));
            }
        },
        false,
        || {
            store.test_deliver_slice(
                &[&frame(w.get("t0")), &frame(w.get("tX"))],
                Slice {
                    bytes: usize::MAX,
                    time: Duration::from_millis(4),
                },
                NO_TIME,
                || {
                    let start = elapsed.get();
                    move || elapsed.get() - start
                },
            )
        },
    )
    .unwrap();
    assert_eq!(answers, [Response::New(State::Admitted)]);
    assert_eq!(consumed, 1);
}
