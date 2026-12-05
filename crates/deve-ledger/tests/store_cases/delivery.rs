use crate::harness::{descriptor, frame};
use crate::persistent::{Directory, NO_TIME, fingerprint, table_value, versioned};
use crate::support::{World, repo, unhex_array};
use deve_ledger::store::{DeliveryBudget, Limits, Options, Store, StoreError};
use deve_ledger::{Hold, Response, State};
use sha2::{Digest, Sha256};

// Version, admitted state, absent reason, header, and present seq.
const ADMITTED_RECEIVED: usize = 1 + 1 + 1 + 2 + 1 + 1 + 33 + 16 + 1 + 8;

// Frozen fixture OpIds. The expected commit sequences below do not depend
// on the reference's admissions or on the order returned by the store.
const G1: &str = "60ae65669adf69cac73e2b59e3bc9230c5c2da64f6dc51b95e96ca231478f67e";
const C0: &str = "978ba57a1dd07380ceed222116e47541eb75b83bb1c74173c6cb9bab06cc429d";
const M1: &str = "6b7ff212eb3e91ccbee006141aed7593bc53ccf459c78891a9df3632df424c72";
const T0: &str = "0aac3d8f8b127b8b6f0cbb7f352c5aaa0e6d104a77efdf3ea7278f5b7a3eb9b4";
const TM: &str = "612e8ce362d08f16a3945fb43662f85d681fcb22fc6c0c32eea530b6d5367a66";

type ExpectedCommit = (u64, &'static [&'static str]);
const TWO_DOC_SETUP: &[ExpectedCommit] = &[(1, &[G1]), (2, &[C0]), (3, &[M1])];

#[track_caller]
fn assert_commit_rows(store: &Store, expected: &[ExpectedCommit]) {
    let rows = store.table_rows("delivery").unwrap();
    assert_eq!(rows.len(), expected.len());
    for ((key, value), &(number, ids)) in rows.iter().zip(expected) {
        assert_eq!(key, &number.to_be_bytes());
        let ops_at = match value[34] {
            0 => 35,
            1 => 43,
            other => panic!("delivery {number}: invalid timestamp flag {other}"),
        };
        if ids.is_empty() {
            assert_eq!(&value[..2], &[1, 2], "delivery {number}");
            assert_eq!(value.len(), ops_at, "delivery {number}");
        } else {
            assert_eq!(&value[..2], &[1, 1], "delivery {number}");
            let count = u32::from_be_bytes(value[ops_at..ops_at + 4].try_into().unwrap());
            assert_eq!(count as usize, ids.len(), "delivery {number} OpId count");
            for (i, id) in ids.iter().enumerate() {
                let start = ops_at + 4 + i * 32;
                assert_eq!(
                    &value[start..start + 32],
                    &unhex_array::<32>(id),
                    "delivery {number} OpId {i}"
                );
            }
        }
    }
}

#[test]
fn queued_deliveries_bound_frames_and_bytes() {
    let world = World::build();
    for malformed in [vec![vec![]; 255], vec![vec![0; 2 * 1024 * 1024]; 2]] {
        let dir = Directory::new();
        let pin = repo("R1");
        let mut store =
            Store::create(&dir.0, &descriptor(), pin, Options::default(), NO_TIME).unwrap();
        let g = frame(world.get("g1"));
        let c = frame(world.get("c0"));
        let frames = std::iter::once(g.as_slice())
            .chain(malformed.iter().map(Vec::as_slice))
            .chain(std::iter::once(c.as_slice()))
            .collect::<Vec<_>>();
        assert!(matches!(
            store.deliver_batch(&frames, NO_TIME),
            Err(StoreError::BatchTooLarge)
        ));
        let replies = store.deliver_queued(&frames, NO_TIME).unwrap();
        assert_eq!(replies[0], Response::New(State::Admitted));
        assert_eq!(replies[replies.len() - 1], Response::New(State::Admitted));
        assert!(
            replies[1..replies.len() - 1]
                .iter()
                .all(|r| matches!(r, Response::CopyRefused(_)))
        );
        store.close().unwrap();
        let store = Store::open(&dir.0, pin, Options::default(), NO_TIME).unwrap();
        assert_eq!(store.table_rows("delivery").unwrap().len(), 2);
    }
}

#[test]
fn independent_documents_differ_only_in_their_commit_histories() {
    let world = World::build();
    let (a, b) = (frame(world.get("t0")), frame(world.get("tm")));
    let mut snapshot = None;
    let mut delivery = Vec::new();
    let a = a.as_slice();
    let b = b.as_slice();
    let cases: [(_, &[ExpectedCommit]); 3] = [
        (vec![vec![a], vec![b]], &[(4, &[T0]), (5, &[TM])]),
        (vec![vec![b], vec![a]], &[(4, &[TM]), (5, &[T0])]),
        (vec![vec![a, b]], &[(4, &[T0, TM])]),
    ];
    for (commits, expected_tail) in cases {
        let mut pair = super::paired();
        super::deliver_rows(&mut pair, &world, &["g1", "c0", "m1"]);
        for frames in commits {
            pair.batch(&frames);
        }
        let mut expected = TWO_DOC_SETUP.to_vec();
        expected.extend_from_slice(expected_tail);
        assert_commit_rows(pair.store(), &expected);
        assert_eq!(
            pair.store().state(&world.id("tm")).unwrap(),
            Some(State::Admitted)
        );
        let primary: Vec<_> = [
            "meta",
            "ops",
            "dag_log",
            "pending_frames",
            "requests",
            "request_chunks",
            "rejected_seen",
            "aliases",
        ]
        .into_iter()
        .map(|name| pair.store().table_rows(name).unwrap())
        .collect();
        if let Some(expected) = &snapshot {
            assert_eq!(&primary, expected);
        } else {
            snapshot = Some(primary);
        }
        let tail = pair.store().table_rows("delivery").unwrap().split_off(3);
        delivery.push(tail);
        pair.rebuild();
    }
    assert_ne!(delivery[0], delivery[1]);
    assert_ne!(delivery[0], delivery[2]);
}

#[test]
fn one_raise_commits_both_held_ops_in_fixpoint_order() {
    let world = World::build();
    let mut pair = super::paired();
    pair.set_capacity_limit(1);
    super::deliver_rows(&mut pair, &world, &["g1", "c0", "m1"]);
    for name in ["tm", "t0"] {
        assert_eq!(
            pair.deliver(&frame(world.get(name))),
            Response::New(State::Held(Hold::CapacityExceeded))
        );
    }
    assert_commit_rows(pair.store(), TWO_DOC_SETUP);
    pair.set_capacity_limit(3);
    pair.raise_limits();
    assert_commit_rows(
        pair.store(),
        &[(1, &[G1]), (2, &[C0]), (3, &[M1]), (4, &[T0, TM])],
    );
}

#[test]
fn batch_park_then_wake_then_duplicate_has_one_admitting_commit() {
    let world = World::build();
    let mut pair = super::paired();
    super::deliver_rows(&mut pair, &world, &["g1"]);
    let p = frame(world.get("t0"));
    let x = frame(world.get("c0"));
    assert_eq!(
        pair.batch(&[&p, &x, &p]),
        [
            Response::New(State::Parked),
            Response::New(State::Admitted),
            Response::Duplicate(State::Admitted),
        ]
    );
    assert_eq!(
        &pair.admissions()[1..]
            .iter()
            .map(|(_, id)| *id)
            .collect::<Vec<_>>(),
        &[world.id("c0"), world.id("t0")]
    );
    assert_commit_rows(pair.store(), &[(1, &[G1]), (2, &[C0, T0])]);
}

#[test]
fn abbreviation_moves_the_boundary_and_the_next_commit_continues_the_chain() {
    let world = World::build();
    let dir = Directory::new();
    let pin = repo("R1");
    let mut store = Store::create(&dir.0, &descriptor(), pin, Options::default(), NO_TIME).unwrap();
    store.deliver(&frame(world.get("g1")), NO_TIME).unwrap();
    assert_commit_rows(&store, &[(1, &[G1])]);
    let predecessor = table_value(&store, "delivery", &1u64.to_be_bytes())[2..34]
        .try_into()
        .unwrap();
    store.close().unwrap();
    let budget = DeliveryBudget {
        row_bytes: 42,
        total_bytes: 43,
        max_age_ms: None,
    };
    let options = Options {
        delivery: budget,
        ..Options::default()
    };
    let mut store = Store::open(&dir.0, pin, options, NO_TIME).unwrap();
    store
        .deliver(&frame(world.get("c0")), &|| Some(77))
        .unwrap();
    let hash = fingerprint(predecessor, 2, [world.id("c0")].into_iter());
    let abbreviated = [&[1, 2][..], &hash, &[1], &77u64.to_be_bytes()].concat();
    assert_eq!(
        store.table_rows("delivery").unwrap(),
        vec![(2u64.to_be_bytes().to_vec(), abbreviated)]
    );
    assert_commit_rows(&store, &[(2, &[])]);
    assert_eq!(
        table_value(&store, "counters", b"evicted_through"),
        versioned(&2u64.to_be_bytes())
    );
    assert_eq!(
        table_value(&store, "counters", b"fp_evicted"),
        versioned(&hash)
    );
    store.close().unwrap();

    let options = Options {
        delivery: DeliveryBudget {
            total_bytes: 0,
            ..budget
        },
        ..options
    };
    let mut store = Store::open(&dir.0, pin, options, NO_TIME).unwrap();
    store.deliver(&frame(world.get("t0")), NO_TIME).unwrap();
    assert!(store.table_rows("delivery").unwrap().is_empty());
    let hash = fingerprint(hash, 3, [world.id("t0")].into_iter());
    assert_eq!(
        table_value(&store, "counters", b"fp_evicted"),
        versioned(&hash)
    );
    assert_eq!(
        table_value(&store, "counters", b"evicted_through"),
        versioned(&3u64.to_be_bytes())
    );
    store.close().unwrap();
    let mut store = Store::open(&dir.0, pin, Options::default(), NO_TIME).unwrap();
    store.deliver(&frame(world.get("m1")), NO_TIME).unwrap();
    assert_commit_rows(&store, &[(4, &[M1])]);
    let hash = fingerprint(hash, 4, [world.id("m1")].into_iter());
    assert_eq!(
        &table_value(&store, "delivery", &4u64.to_be_bytes())[2..34],
        hash
    );
    let received = table_value(&store, "ops", &world.id("m1").0);
    assert_eq!(&received[ADMITTED_RECEIVED..], &[0]);
}

#[test]
fn age_is_counted_from_the_raise_and_untimed_rows_stop_age_eviction() {
    let world = World::build();
    let old = Directory::new();
    let recent = Directory::new();
    let pin = repo("R1");
    let low = Options {
        limits: Limits::uniform(2),
        ..Options::default()
    };
    let mut pre = Store::create(&old.0, &descriptor(), pin, low, &|| Some(1)).unwrap();
    let frames: Vec<_> = ["g1", "c0", "t0"]
        .iter()
        .map(|name| frame(world.get(name)))
        .collect();
    let frames: Vec<_> = frames.iter().map(Vec::as_slice).collect();
    assert_eq!(
        pre.deliver_batch(&frames, &|| Some(1)).unwrap()[2],
        Response::New(State::Held(Hold::CapacityExceeded))
    );
    assert_commit_rows(&pre, &[(1, &[G1, C0])]);
    pre.close().unwrap();
    std::fs::copy(old.0.join("ledger.redb"), recent.0.join("ledger.redb")).unwrap();
    let high = Options {
        limits: Limits::uniform(3),
        ..low
    };
    for (path, time) in [(&old.0, 20u64), (&recent.0, 60)] {
        let store = Store::open(path, pin, high, &|| Some(time)).unwrap();
        assert_eq!(store.state(&world.id("t0")).unwrap(), Some(State::Admitted));
        assert_commit_rows(&store, &[(1, &[G1, C0]), (2, &[T0])]);
        let row = table_value(&store, "delivery", &2u64.to_be_bytes());
        assert_eq!(&row[34..43], [&[1][..], &time.to_be_bytes()].concat());
        let received = table_value(&store, "ops", &world.id("t0").0);
        assert_eq!(
            &received[ADMITTED_RECEIVED..],
            [&[1][..], &1u64.to_be_bytes()].concat()
        );
        store.close().unwrap();
    }
    let by_age = Options {
        delivery: DeliveryBudget {
            max_age_ms: Some(50),
            ..high.delivery
        },
        ..high
    };
    for (path, raise_retained) in [(&old.0, false), (&recent.0, true)] {
        let mut store = Store::open(path, pin, by_age, &|| Some(100)).unwrap();
        store
            .deliver(&frame(world.get("m1")), &|| Some(100))
            .unwrap();
        if raise_retained {
            assert_commit_rows(&store, &[(2, &[T0]), (3, &[M1])]);
        } else {
            assert_commit_rows(&store, &[(3, &[M1])]);
        }
        let rows = store.table_rows("delivery").unwrap();
        store.close().unwrap();
        let store = Store::open(path, pin, by_age, NO_TIME).unwrap();
        assert_eq!(store.table_rows("delivery").unwrap(), rows);
    }

    let untimed = Directory::new();
    let mut store = Store::create(&untimed.0, &descriptor(), pin, by_age, NO_TIME).unwrap();
    for (name, t) in [("g1", None), ("c0", Some(1)), ("m1", Some(1000))] {
        store.deliver(&frame(world.get(name)), &|| t).unwrap();
    }
    assert_commit_rows(&store, &[(1, &[G1]), (2, &[C0]), (3, &[M1])]);
    store.close().unwrap();
    let by_bytes = Options {
        delivery: DeliveryBudget {
            total_bytes: 200,
            ..by_age.delivery
        },
        ..by_age
    };
    let mut store = Store::open(&untimed.0, pin, by_bytes, NO_TIME).unwrap();
    store.deliver(&frame(world.get("tm")), NO_TIME).unwrap();
    assert_commit_rows(&store, &[(4, &[TM])]);
    let generation = table_value(&store, "counters", b"generation");
    let mut fp = Sha256::new()
        .chain_update(b"deve-notebook.delivery\0")
        .chain_update(&generation[1..])
        .finalize()
        .into();
    for (n, name) in ["g1", "c0", "m1"].into_iter().enumerate() {
        fp = fingerprint(fp, n as u64 + 1, [world.id(name)].into_iter());
    }
    assert_eq!(
        table_value(&store, "counters", b"fp_evicted"),
        versioned(&fp)
    );
}
