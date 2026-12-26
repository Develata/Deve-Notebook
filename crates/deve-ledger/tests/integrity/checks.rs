use crate::fixture::{admit, first_doc, hot_options, open, request, seed, start, undo_for};
use crate::harness::{frame, insert, text_op};
use crate::persistent::{Directory, NO_TIME, table_value};
use crate::support::{World, key, repo};
use deve_ledger::store::codec::Section;
use deve_ledger::store::identity::{Cut, Grants, IdentityError};
use deve_ledger::store::{
    CrashEvent, ErrorClass, Settlement, SettlementFault, Store, StoreError, with_commit_failure,
    with_crash_observer,
};
use deve_ledger::{Hold, Rejection, State};
use deve_model::{OpId, Target};
use std::cell::Cell;
use std::rc::Rc;

fn corrupt<T: std::fmt::Debug>(answer: Result<T, StoreError>, reason: &str) {
    assert!(
        matches!(answer, Err(StoreError::StoreCorrupt(found)) if found == reason),
        "{answer:?}"
    );
}

pub(super) fn stopped<T>(answer: Result<T, StoreError>) {
    assert!(matches!(answer, Err(StoreError::StoreStopped)));
}

#[test]
fn rebuild_propagates_a_counters_table_error_or_missing_frame_and_stops_all_handles() {
    let world = World::build();
    for wrong_table in [true, false] {
        let dir = Directory::new();
        let options = hot_options(u64::MAX);
        let mut store = start(&dir, options);
        seed(&mut store, &world, &["g1", "c0", "t0"]);
        let reader = store.reader();
        reader.initialized().unwrap();
        if wrong_table {
            store.test_retype_table("counters").unwrap();
        } else {
            store
                .test_remove_log(Target::Doc(first_doc(&world)), 0)
                .unwrap();
        }
        let refused = |result: Result<(), StoreError>| {
            if wrong_table {
                let found = result.unwrap_err();
                assert!(matches!(found, StoreError::Redb(_)), "{found:?}");
                assert_eq!(found.class(), ErrorClass::Corrupt);
            } else {
                corrupt(result, "dag_log");
            }
        };
        refused(store.rebuild_derived());
        stopped(store.initialized());
        stopped(reader.initialized());
        stopped(reader.at_cut(|_| Ok(())));
        assert!(matches!(
            store.identity_cut(&Cut::Tip, Grants::None),
            Err(IdentityError::Store(StoreError::StoreStopped))
        ));
        stopped(store.text(&first_doc(&world)));
        let wire = frame(world.get("tX"));
        stopped(store.deliver(&wire, NO_TIME));
        stopped(store.settle_entry(request(10), repo("R1"), [1; 32], &[&wire], NO_TIME));
        stopped(store.rebuild_derived());
        assert!(store.test_hot().is_empty());
        store.close().unwrap();
        // A logical error did not damage the physical image. A checksum
        // table is no substitute for the offline rebuild's own checks.
        assert!(dir.0.join("ledger.sums").exists());
        for _ in 0..2 {
            refused(Store::recover_derived(&dir.0, repo("R1"), options));
        }
    }
}

#[test]
fn integrity_i3_replay_candidate_requires_an_admitted_primary_record() {
    let world = World::build();
    for state in [
        None,
        Some(State::Parked),
        Some(State::Held(Hold::CapacityExceeded)),
        Some(State::Rejected(Rejection::DependsOnRejected)),
    ] {
        let dir = Directory::new();
        let mut store = start(&dir, hot_options(0));
        seed(&mut store, &world, &["g1", "c0", "t0"]);
        let first = world.get("t0");
        let other = text_op(&world, "c0", insert(0, "z"), &[], &[world.id("c0")], 1000);
        admit(&mut store, &other);
        let undo = text_op(&world, "c0", undo_for(first), &[first.id], &[], 1001);
        admit(&mut store, &undo);
        match state {
            Some(state) => store.test_set_op_state(first.id, state).unwrap(),
            None => store.test_edit_raw_row("ops", &first.id.0, None).unwrap(),
        }
        store.set_a3_counting(true);
        let view = store.test_read().unwrap();
        assert!(
            !view
                .test_membership(undo.id, &undo.op, first.id, true)
                .unwrap()
        );
        corrupt(view.text(&first_doc(&world)), "replay candidate");
        let counters = store.take_a3_counters();
        assert_eq!(counters.kernel_questions.len(), 1);
        assert_eq!(counters.kernel_questions[0].event, undo.id);
        assert_eq!(counters.kernel_questions[0].candidate, first.id);
        assert_eq!(counters.kernel_questions[0].work.primary_states, 1);
        assert_eq!(counters.kernel_questions[0].work.op_rows, 0);
        stopped(view.state(&undo.id));
        stopped(store.text(&first_doc(&world)));
    }
}

#[test]
fn integrity_i4_open_count_lost_extra_and_compensating_rows() {
    let world = World::build();
    let options = hot_options(0);
    for (lose, add) in [(true, false), (false, true), (true, true)] {
        let dir = Directory::new();
        let mut store = start(&dir, options);
        seed(&mut store, &world, &["g1", "c0", "t0"]);
        store.test_audit_primary().unwrap();
        let record = table_value(&store, "ops", &world.id("t0").0);
        if lose {
            store
                .test_edit_raw_row("ops", &world.id("t0").0, None)
                .unwrap();
        }
        if add {
            store
                .test_edit_raw_row("ops", &[0x99; 32], Some(&record))
                .unwrap();
        }
        store.close().unwrap();
        if lose == add {
            let store = open(&dir, options);
            corrupt(store.test_audit_primary(), "op header disagrees with frame");
            stopped(store.ops());
        } else {
            assert!(matches!(
                Store::open(&dir.0, repo("R1"), options, NO_TIME),
                Err(StoreError::StoreCorrupt("ops frame count"))
            ));
        }
    }
}

#[test]
fn integrity_i4_missing_dependency_uses_either_index() {
    let world = World::build();
    for other_side in ["reach_R_op", "reach_L_op"] {
        let dir = Directory::new();
        let mut store = start(&dir, hot_options(u64::MAX));
        seed(&mut store, &world, &["g1", "c0", "t0"]);
        let missing = world.id("t0");
        store.test_edit_raw_row("ops", &missing.0, None).unwrap();
        store
            .test_edit_raw_row(other_side, &missing.0, None)
            .unwrap();
        let wire = frame(world.get("tX"));
        corrupt(store.deliver(&wire, NO_TIME), "ops record");
        assert!(store.test_hot().is_empty());
        stopped(store.deliver(&wire, NO_TIME));
    }
}

fn shift_zero_to_one(store: &mut Store, id: OpId, target: Target) {
    let mut record = table_value(store, "ops", &id.0);
    // The fixture has no received timestamp. The sequence payload is
    // the eight bytes immediately preceding its final absent flag.
    let len = record.len();
    assert_eq!(record[len - 10..], [1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    record[len - 2] = 1;
    let body = store.kept_body(&id).unwrap().unwrap();
    let signature = store.kept_signature(&id).unwrap().unwrap();
    store
        .test_write_log(target, 1, &deve_ledger::encode_frame(&body, &signature))
        .unwrap();
    store.test_remove_log(target, 0).unwrap();
    store
        .test_edit_raw_row("ops", &id.0, Some(&record))
        .unwrap();
}

#[test]
fn integrity_i4_audit_requires_zero_based_dag_sequences() {
    let world = World::build();
    let dir = Directory::new();
    let options = hot_options(0);
    let mut store = start(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    store.test_audit_primary().unwrap();
    shift_zero_to_one(&mut store, world.id("t0"), Target::Doc(first_doc(&world)));
    store.rebuild_derived().unwrap();
    store.close().unwrap();
    let store = open(&dir, options);
    corrupt(store.test_audit_primary(), "DAG audit sequence");
    stopped(store.test_audit_primary());
}

#[test]
fn integrity_i5_store_read_stops_an_obtained_cut() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    store
        .test_remove_log(Target::Doc(first_doc(&world)), 0)
        .unwrap();
    let cut = store.test_read().unwrap();
    corrupt(store.kept_body(&world.id("t0")), "dag_log");
    stopped(cut.ops());
    stopped(cut.heads(Target::Tree, deve_model::BranchId::MAIN));
    stopped(store.state(&world.id("t0")));
    drop(cut);
    stopped(store.deliver(&[], NO_TIME));
    assert!(store.test_hot().is_empty());
    assert_eq!(store.repo(), repo("R1"));
    assert_eq!(store.root_key(), key("R"));
    assert_eq!(store.supported_versions(), &[1]);
    assert!(matches!(
        store.deliver_batch(&[&[][..]; 257], NO_TIME),
        Err(StoreError::BatchTooLarge)
    ));
    store.close().unwrap();
}

#[test]
fn integrity_i5_identity_request_status_and_page_stop() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(0));
    seed(&mut store, &world, &["g1"]);
    store
        .test_edit_raw_row("grants_by_grantee", &[0; 64], Some(&[]))
        .unwrap();
    assert!(matches!(
        store.identity_cut(&Cut::Tip, Grants::None),
        Err(IdentityError::Store(StoreError::StoreCorrupt(_)))
    ));
    assert!(matches!(
        store.identity_closure(&Cut::Tip),
        Err(IdentityError::Store(StoreError::StoreStopped))
    ));
    stopped(store.identity_empty());

    for status in [true, false] {
        let dir = Directory::new();
        let mut store = start(&dir, hot_options(0));
        let key = request(10);
        let answer = store
            .settle_signed_entry(
                key,
                repo("R1"),
                [1; 32],
                &[&frame(world.get("g1"))],
                NO_TIME,
            )
            .unwrap();
        let Settlement::Receipt(receipt) = answer else {
            panic!("terminal fixture")
        };
        store
            .test_edit_raw_row("request_chunks", &key.chunk_key(Section::Ops, 0), None)
            .unwrap();
        if status {
            assert!(matches!(
                store.request_status(key, [1; 32]),
                Err(StoreError::StoreCorrupt(_))
            ));
        } else {
            assert!(matches!(
                store.request_page(key, [1; 32], receipt.fingerprint, Section::Ops, 0),
                Err(StoreError::StoreCorrupt(_))
            ));
        }
        stopped(store.request_status(key, [1; 32]));
        stopped(store.request_page(key, [1; 32], receipt.fingerprint, Section::Ops, 0));
    }
}

#[test]
fn integrity_i5_identity_author_stops_on_corruption() {
    let dir = Directory::new();
    let mut store = start(&dir, hot_options(0));
    let signer = key("R");
    store
        .test_edit_raw_row("grants_by_grantee", &signer.0, Some(&[]))
        .unwrap();
    corrupt(store.identity_author(signer), "field width");
    stopped(store.identity_author(signer));
}

#[test]
fn a_misindexed_grant_stops_the_agent_binding() {
    let world = World::build();
    let wrong = key("D2");
    for (target, why) in [("g1", "identity grant grantee"), ("c0", "identity grant")] {
        let dir = Directory::new();
        let mut store = start(&dir, hot_options(0));
        seed(&mut store, &world, &["g1", "c0"]);
        let index = [wrong.0, world.id(target).0].concat();
        store
            .test_edit_raw_row("grants_by_grantee", &index, Some(&[]))
            .unwrap();
        corrupt(store.agent_author(wrong), why);
        stopped(store.agent_author(wrong));
        stopped(store.identity_author(key("D1")));
    }
}

#[test]
fn integrity_i5_identity_closure_stops_on_corruption() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(0));
    seed(&mut store, &world, &["g1"]);
    store
        .test_edit_raw_row("ops", &world.id("g1").0, Some(&[0]))
        .unwrap();
    assert!(matches!(
        store.identity_closure(&Cut::Tip),
        Err(IdentityError::Store(StoreError::StoreCorrupt(
            "record version"
        )))
    ));
    assert!(matches!(
        store.identity_closure(&Cut::Tip),
        Err(IdentityError::Store(StoreError::StoreStopped))
    ));
    stopped(store.identity_empty());
}

#[test]
fn integrity_i5_settlement_stops_on_corruption() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    let key = request(1);
    let digest = [1; 32];
    let wire = frame(world.get("tX"));
    let settle =
        |store: &mut Store| store.settle_signed_entry(key, repo("R1"), digest, &[&wire], NO_TIME);
    assert!(matches!(
        settle(&mut store).unwrap(),
        Settlement::Receipt(_)
    ));
    store
        .test_edit_raw_row("request_chunks", &key.chunk_key(Section::Ops, 0), None)
        .unwrap();
    corrupt(settle(&mut store), "missing request page");
    stopped(settle(&mut store));
}

#[test]
fn integrity_i5_write_errors_stop_and_retry_after_reopen() {
    let world = World::build();
    let options = hot_options(u64::MAX);
    for settlement in [false, true] {
        let dir = Directory::new();
        let mut store = start(&dir, options);
        seed(&mut store, &world, &["g1", "c0", "t0"]);
        let wire = frame(world.get("tX"));
        if settlement {
            store.fail_settlement_at(SettlementFault::BeforeCommit);
            assert!(matches!(
                store.settle_signed_entry(request(1), repo("R1"), [1; 32], &[&wire], NO_TIME),
                Err(StoreError::InjectedSettlementFault(
                    SettlementFault::BeforeCommit
                ))
            ));
        } else {
            assert!(matches!(
                with_commit_failure(|| store.deliver(&wire, NO_TIME)),
                Err(StoreError::Commit(_))
            ));
        }
        stopped(store.state(&world.id("tX")));
        assert!(store.test_hot().is_empty());
        store.close().unwrap();
        let mut store = open(&dir, options);
        assert_eq!(store.state(&world.id("tX")).unwrap(), None);
        admit(&mut store, world.get("tX"));
        store.test_check_hot().unwrap();
    }
}

#[test]
fn integrity_i5_rebuild_ordinary_commit_and_reload_errors() {
    let world = World::build();
    let options = hot_options(u64::MAX);
    let dir = Directory::new();
    let mut store = start(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    let generation = table_value(&store, "counters", b"generation");
    store.fail_rebuild_before_commit();
    assert!(matches!(
        store.rebuild_derived(),
        Err(StoreError::InjectedRebuildFault)
    ));
    assert_eq!(table_value(&store, "counters", b"generation"), generation);
    assert_eq!(store.state(&world.id("t0")).unwrap(), Some(State::Admitted));
    store.test_check_hot().unwrap();
    assert!(matches!(
        with_commit_failure(|| store.rebuild_derived()),
        Err(StoreError::Commit(_))
    ));
    stopped(store.rebuild_derived());
    store.close().unwrap();
    let mut store = open(&dir, options);
    assert_eq!(table_value(&store, "counters", b"generation"), generation);
    shift_zero_to_one(&mut store, world.id("c0"), Target::Tree);
    let committed = Rc::new(Cell::new(false));
    let seen = committed.clone();
    let answer = with_crash_observer(
        move |event| {
            if matches!(event, CrashEvent::Committed(_)) {
                seen.set(true);
            }
        },
        false,
        || store.rebuild_derived(),
    );
    assert!(committed.get(), "rebuild failed before publishing");
    corrupt(answer, "DAG replay sequence");
    stopped(store.rebuild_derived());
}

/// Corruption that redb finds in a rebuild stops the store before anything of
/// the rebuild is kept.
#[test]
fn corruption_redb_finds_stops_a_rebuild() {
    let world = World::build();
    let options = hot_options(u64::MAX);
    let dir = Directory::new();
    let mut store = start(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    let generation = table_value(&store, "counters", b"generation");
    store.fail_rebuild_with_redb_corruption();
    let found = store.rebuild_derived().unwrap_err();
    assert!(matches!(found, StoreError::Redb(_)), "{found:?}");
    assert_eq!(found.class(), ErrorClass::Corrupt);
    stopped(store.state(&world.id("t0")));
    store.close().unwrap();
    let store = open(&dir, options);
    assert_eq!(table_value(&store, "counters", b"generation"), generation);
}

/// Corruption redb finds while identity state is read stops the store.
#[test]
fn corruption_redb_finds_stops_an_identity_read() {
    let world = World::build();
    let dir = Directory::new();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    store.test_retype_table("aliases").unwrap();
    let found = store.identity_closure(&Cut::Tip).unwrap_err();
    assert!(
        matches!(&found, IdentityError::Store(e) if e.class() == ErrorClass::Corrupt),
        "{found:?}"
    );
    stopped(store.identity_empty());
}

#[test]
fn integrity_i5_recovery_accepts_only_derived_damage() {
    let world = World::build();
    let dir = Directory::new();
    let options = hot_options(0);
    let mut store = start(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    store
        .test_replace_derived("docs", &first_doc(&world).0, &[255])
        .unwrap();
    assert!(matches!(
        store.text(&first_doc(&world)),
        Err(StoreError::StoreCorrupt(_))
    ));
    stopped(store.text(&first_doc(&world)));
    store.close().unwrap();
    Store::recover_derived(&dir.0, repo("R1"), options).unwrap();
    let mut store = open(&dir, options);
    assert_eq!(
        store.text(&first_doc(&world)).unwrap().as_deref(),
        Some("ab")
    );
    store
        .test_edit_raw_row("ops", &world.id("t0").0, None)
        .unwrap();
    corrupt(store.rebuild_derived(), "orphaned frame");
    stopped(store.rebuild_derived());
    store.close().unwrap();
    corrupt(
        Store::recover_derived(&dir.0, repo("R1"), options),
        "orphaned frame",
    );
}
