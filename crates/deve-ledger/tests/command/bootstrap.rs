use super::harness::{forged, frame, frame_with, insert, signed, text_op};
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

/// Paired writer trials. Without any repository operation the bootstrap
/// predicate must not decode bodies on top of the trial, or save work in it.
#[test]
fn bootstrap_leaves_non_repository_bodies_to_the_trial() {
    use deve_ledger::store::with_hook_counts;

    let world = World::build();
    let mut data = vec![frame(world.get("c0")), frame(world.get("t0"))];
    let mut parent = world.id("t0");
    for i in 2..64 {
        let op = text_op(&world, "c0", insert(0, "x"), &[parent], &[], 1000 + i);
        data.push(frame(&op));
        parent = op.id;
    }
    let frames: Vec<_> = data.iter().map(Vec::as_slice).collect();
    for n in [2, 64] {
        let (_a, mut product) = Database::create();
        let (_b, mut control) = Database::create();
        for store in [&mut product, &mut control] {
            store.set_shadow_oracle(false);
            committed(entry(store, request("R", 0), &[&frame(world.get("g1"))]));
        }
        let frames = &frames[..n];
        let key = request("D1", 1);
        let (actual, observed) = with_hook_counts(|| entry(&mut product, key, frames));
        let (want, trial) = with_hook_counts(|| {
            control
                .settle_signed_entry(key, repo("R1"), digest(frames), frames, CLOCK)
                .unwrap()
        });
        assert_eq!(actual, want);
        assert_eq!(committed(want).op_count, n as u64);
        assert_eq!(tables(&product), tables(&control));
        assert_eq!(observed.verifications, n as u64);
        assert_eq!(observed.verifications, trial.verifications);
        assert_eq!(observed.stored_grants, trial.stored_grants);
        assert_eq!(observed.trie_nodes, trial.trie_nodes);
        assert_eq!(observed.request_lookups, trial.request_lookups);
        assert_eq!(observed.op_id_hashes, trial.op_id_hashes);
        assert_eq!(observed.key_checks, trial.key_checks);
        let (resend, counts) = with_hook_counts(|| entry(&mut product, key, frames));
        assert_eq!(resend, actual);
        assert_eq!(counts.verifications, 0);
    }
}

#[test]
fn bootstrap_finds_a_late_genesis_even_after_invalid_frames() {
    let world = World::build();
    let genesis = frame(world.get("g1"));
    let template = &world.get("g1").op;
    let mut zero = template.clone();
    zero.rules = 0;
    let mut unknown = template.clone();
    unknown.rules = 2;
    let doc = world.get("t0");
    assert!(matches!(doc.op.target, deve_model::Target::Doc(_)));
    // A framed body cut halfway through the document ID (§A.3).
    let cut = 2 + doc.op.repo.0.len() + 1 + 16;
    let mut oversized = doc.body.clone();
    oversized.resize(deve_ledger::MAX_BODY_LEN + 1, 0);
    let mut wrong_target = template.clone();
    wrong_target.target = deve_model::Target::Tree;
    let mut not_root = template.clone();
    not_root.signer = key("D1");
    let mut parent = template.clone();
    parent.parents = [world.id("t0")].into();
    let mut depends = template.clone();
    depends.auth_deps = [world.id("c0")].into();
    let pool = [
        vec![],
        vec![0],
        deve_ledger::encode_frame(&[0, 1], &[0; 64]),
        deve_ledger::encode_frame(&doc.body[..cut], &[0; 64]),
        deve_ledger::encode_frame(&oversized, &[0; 64]),
        frame(&signed(zero, "R")),
        frame(&signed(unknown, "R")),
        frame(&signed(wrong_target, "R")),
        frame(&signed(not_root, "D1")),
        frame(&signed(parent, "R")),
        frame(&signed(depends, "R")),
        frame_with(world.get("g1"), &forged(world.get("g1"))),
        frame(world.get("c0")),
        frame(world.get("t0")),
    ];
    let (db, mut store) = Database::create();
    let key = request("D1", 1);
    let before = tables(&store);
    for wire in &pool {
        for frames in [[wire.as_slice(), &genesis], [&genesis, wire.as_slice()]] {
            assert_eq!(entry(&mut store, key, &frames), Settlement::NotInitialized);
        }
    }
    assert_eq!(tables(&store), before);
    committed(entry(&mut store, request("R", 0), &[&genesis]));
    store = db.restart(store);
    let before = tables(&store);
    for wire in &pool {
        for frames in [[wire.as_slice(), &genesis], [&genesis, wire.as_slice()]] {
            assert_eq!(
                entry(&mut store, key, &frames),
                Settlement::InitLedgerNotEmpty
            );
        }
    }
    assert_eq!(tables(&store), before);
}
