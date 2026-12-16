use super::harness::{forged, frame, frame_with, insert, text_op};
use super::support::World;
use super::*;
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

#[test]
fn command_entry_fresh_waiting_and_parked() {
    let world = World::build();
    let [g1, t0] = ["g1", "t0"].map(|name| frame(world.get(name)));
    let (db, mut store) = Database::create();
    let key = request("D1", 1);
    let before = tables(&store);
    assert_eq!(
        entry(&mut store, key, &[&g1, &t0]),
        Settlement::NotInitialized
    );
    assert_eq!(tables(&store), before);
    store = db.restart(store);
    assert!(!store.initialized().unwrap());
    assert_eq!(tables(&store), before);
    store.deliver(&t0, CLOCK).unwrap();
    store = db.restart(store);
    let before = tables(&store);
    assert!(!store.initialized().unwrap());
    assert_eq!(entry(&mut store, key, &[&t0]), Settlement::NotInitialized);
    store = db.restart(store);
    assert_eq!(tables(&store), before);
    committed(entry(&mut store, key, &[&g1]));
    store = db.restart(store);
    assert!(store.initialized().unwrap());
}

#[test]
fn command_genesis_commit_then_commit() {
    let world = World::build();
    let [g1, g2] = ["g1", "g2"].map(|name| frame(world.get(name)));
    let (db, mut store) = Database::create();
    committed(entry(&mut store, request("R", 1), &[&g1]));
    store = db.restart(store);
    let before = tables(&store);
    assert_eq!(
        entry(&mut store, request("R", 2), &[&g2]),
        Settlement::InitLedgerNotEmpty
    );
    store = db.restart(store);
    assert_eq!(tables(&store), before);
}

#[test]
fn command_genesis_reject_then_commit() {
    let world = World::build();
    let [root, g1] = ["gRoot", "g1"].map(|name| frame(world.get(name)));
    let (db, mut store) = Database::create();
    let first = request("R", 1);
    let refused = rejected(entry(&mut store, first, &[&root]), "Malformed{grantee}");
    store = db.restart(store);
    assert!(!store.initialized().unwrap());
    committed(entry(&mut store, request("R", 2), &[&g1]));
    store = db.restart(store);
    assert!(store.initialized().unwrap());
    assert_eq!(receipt(entry(&mut store, first, &[&root])), refused);
    store = db.restart(store);
    assert_eq!(receipt(entry(&mut store, first, &[&root])), refused);
}

#[test]
fn command_genesis_resend_and_conflict_precede_bootstrap() {
    let world = World::build();
    let [g1, g2] = ["g1", "g2"].map(|name| frame(world.get(name)));
    let (db, mut store) = Database::create();
    let key = request("R", 1);
    let answer = committed(entry(&mut store, key, &[&g1, &g2]));
    store = db.restart(store);
    let before = tables(&store);
    let wrong_repo = store.settle_entry(key, repo("R2"), digest(&[&g1, &g2]), &[&g1, &g2], CLOCK);
    assert_eq!(wrong_repo.unwrap(), Settlement::RepositoryMismatch);
    assert_eq!(
        entry(&mut store, key, &[&g1, &g2]),
        Settlement::Receipt(answer)
    );
    store = db.restart(store);
    assert_eq!(entry(&mut store, key, &[&g2]), Settlement::RequestConflict);
    store = db.restart(store);
    assert_eq!(tables(&store), before);
}

#[test]
fn command_historical_claim_d51_survives_bootstrap_restart_and_rebuild() {
    let world = World::build();
    let [g1, c0, t0] = ["g1", "c0", "t0"].map(|name| frame(world.get(name)));
    let child = frame(&text_op(
        &world,
        "c0",
        insert(0, "after"),
        &[world.id("t0")],
        &[],
        1800,
    ));
    let (db, mut store) = Database::create();
    let claim = request("D1", 1);
    let original: &[&[u8]] = &[&g1, &t0];
    assert_eq!(
        store
            .settle_signed_entry(claim, repo("R1"), digest(original), original, CLOCK)
            .unwrap(),
        Settlement::Waiting {
            missing: vec![world.id("c0")]
        },
    );
    store = db.restart(store);
    let before = tables(&store);
    assert_eq!(
        entry(&mut store, claim, original),
        Settlement::NotInitialized
    );
    store = db.restart(store);
    assert_eq!(tables(&store), before);
    committed(entry(&mut store, request("R", 2), &[&g1]));
    store = db.restart(store);
    assert_eq!(
        entry(&mut store, claim, original),
        Settlement::InitLedgerNotEmpty
    );
    store = db.restart(store);
    assert!(matches!(
        store.request_status(claim, digest(original)).unwrap(),
        deve_ledger::store::RequestStatus::Waiting
    ));
    committed(entry(&mut store, request("D1", 3), &[&c0]));
    store = db.restart(store);
    for author in ["D1", "D2"] {
        rejected(
            entry(&mut store, request(author, 4), &[&t0, &[0]]),
            "Malformed{framing}",
        );
        store = db.restart(store);
    }
    for id in 5..8 {
        if id == 7 {
            store.rebuild_derived().unwrap();
            store = db.restart(store);
        }
        assert_eq!(
            entry(&mut store, request("D1", id), &[&child]),
            Settlement::Waiting {
                missing: vec![world.id("t0")]
            }
        );
        store = db.restart(store);
        rejected(
            entry(&mut store, request("D2", id), &[&child]),
            "DependsOnRejectedRequest",
        );
        store = db.restart(store);
    }
}

#[test]
fn command_initialized_entries_match_legacy_differential() {
    let world = World::build();
    let mut pool: Vec<_> = ["c0", "t0", "m1", "tX", "g7", "e1", "x8", "x8d", "rv1"]
        .into_iter()
        .map(|name| frame(world.get(name)))
        .collect();
    pool.extend([
        vec![0],
        frame_with(world.get("g7"), &forged(world.get("g7"))),
    ]);
    let genesis = frame(world.get("g1"));
    let config = ProptestConfig {
        cases: 16,
        rng_seed: RngSeed::Fixed(0x5035_0401),
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let steps = prop::collection::vec(
        (0u8..9, prop::collection::vec(0usize..pool.len(), 1..7)),
        12..22,
    );
    proptest!(config, |(steps in steps)| {
        let (_left, mut left) = Database::create();
        let (_right, mut right) = Database::create();
        committed(entry(&mut left, request("R", 0), &[&genesis]));
        committed(entry(&mut right, request("R", 0), &[&genesis]));
        for (id, indices) in steps {
            let frames: Vec<_> = indices.into_iter().map(|i| pool[i].as_slice()).collect();
            let key = request("D1", id);
            let product = entry(&mut left, key, &frames);
            let legacy = right.settle_signed_entry(key, repo("R1"), digest(&frames), &frames, CLOCK).unwrap();
            prop_assert_eq!(product, legacy);
            for ((table, a), (_, b)) in tables(&left).into_iter().zip(tables(&right)) {
                prop_assert_eq!(a, b, "table {}", table);
            }
        }
    });
}
