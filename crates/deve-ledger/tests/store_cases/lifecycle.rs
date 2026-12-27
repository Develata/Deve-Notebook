use crate::harness::{descriptor, frame, insert, node, text_op};
use crate::persistent::{Directory, NO_TIME, table_value, versioned};
use crate::support::{World, repo};
use deve_ledger::store::{ErrorClass, Limits, Options, Store, StoreError};
use deve_ledger::{Descriptor, Hold, LedgerError, Response, State, repo_id};
use deve_model::SignerKey;
use redb::{Database, MultimapTableDefinition, TableDefinition};
use std::fs;
use std::path::Path;
use std::sync::Barrier;

const META: TableDefinition<&[u8], &[u8]> = TableDefinition::new("meta");

fn initialized(path: &Path, options: Options<'_>) -> Store {
    Store::create(path, &descriptor(), repo("R1"), options, NO_TIME).unwrap()
}

fn overwrite_meta(path: &Path, key: &[u8], value: &[u8]) {
    // This edit models what a writer could commit through redb alone.
    let sums = path.join("ledger.sums");
    if sums.try_exists().unwrap() {
        std::fs::remove_file(sums).unwrap();
    }
    let db = Database::open(path.join("ledger.redb")).unwrap();
    let txn = db.begin_write().unwrap();
    txn.open_table(META).unwrap().insert(key, value).unwrap();
    txn.commit().unwrap();
    db.close().unwrap();
}

#[test]
fn redelivery_with_a_missing_admitted_op_row_stops_the_store() {
    let directory = Directory::new();
    let world = World::build();
    let options = Options::default();
    let mut store = initialized(&directory.0, options);
    for name in ["g1", "c0", "t0"] {
        assert_eq!(
            store.deliver(&frame(world.get(name)), NO_TIME).unwrap(),
            Response::New(State::Admitted)
        );
    }
    assert!(
        store
            .table_rows("ops")
            .unwrap()
            .iter()
            .any(|(key, _)| key == &world.id("t0").0)
    );
    store
        .test_edit_raw_row("ops", &world.id("t0").0, None)
        .unwrap();
    let t0 = frame(world.get("t0"));
    assert!(matches!(
        store.deliver(&t0, NO_TIME),
        Err(StoreError::StoreCorrupt("replica disagrees with ops"))
    ));
    assert!(matches!(
        store.deliver(&t0, NO_TIME),
        Err(StoreError::StoreStopped)
    ));
}

#[test]
fn open_refusals_and_create_cleanup() {
    let directory = Directory::new();
    let path = &directory.0;
    let pin = repo("R1");
    let options = Options::default();
    // A directory with no store and no lock is left as it was.
    assert!(matches!(
        Store::open(path, pin, options, NO_TIME),
        Err(StoreError::StoreMissing)
    ));
    assert!(matches!(
        Store::recover_derived(path, pin, options),
        Err(StoreError::StoreMissing)
    ));
    assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    // A creator that stopped before publishing leaves its lock.
    fs::write(path.join(".ledger.redb.lock"), []).unwrap();

    let leftover = path.join(".ledger.redb.0123456789abcdef.tmp");
    let unrelated = path.join(".ledger.redb.0123456789abcdeg.tmp");
    fs::write(&leftover, b"abandoned data").unwrap();
    fs::write(&unrelated, b"other").unwrap();
    assert!(matches!(
        Store::open(path, pin, options, NO_TIME),
        Err(StoreError::StoreMissing)
    ));
    assert!(leftover.exists());
    let store = initialized(path, options);
    assert!(!leftover.exists());
    assert!(unrelated.exists());
    assert!(matches!(
        Store::open(path, pin, options, NO_TIME),
        Err(StoreError::StoreLocked)
    ));
    store.close().unwrap();
    assert!(matches!(
        Store::open(path, repo("R2"), options, NO_TIME),
        Err(StoreError::PinMismatch)
    ));

    overwrite_meta(path, b"schema", &versioned(&2u32.to_be_bytes()));
    assert!(matches!(
        Store::open(path, pin, options, NO_TIME),
        Err(StoreError::SchemaUnsupported(2))
    ));
    overwrite_meta(path, b"schema", &versioned(&1u32.to_be_bytes()));
    overwrite_meta(path, b"descriptor", &versioned(&[0; 48]));
    assert!(matches!(
        Store::open(path, pin, options, NO_TIME),
        Err(StoreError::StoreCorrupt(_))
    ));
    // A stored key of small order that hashes to the stored repository.
    let weak = repo_id(&SignerKey([0; 32]), &[0; 16]);
    overwrite_meta(path, b"repo", &versioned(&weak.0));
    assert!(matches!(
        Store::open(path, weak, options, NO_TIME),
        Err(StoreError::StoreCorrupt("descriptor root key"))
    ));
    let invalid = Descriptor {
        root_key: SignerKey([0; 32]),
        nonce: [0; 16],
    };
    let bad = Directory::new();
    assert!(matches!(
        Store::create(
            &bad.0,
            &invalid,
            repo_id(&invalid.root_key, &invalid.nonce),
            options,
            NO_TIME
        ),
        Err(StoreError::Descriptor(LedgerError::InvalidRootKey))
    ));
}

#[test]
fn a_full_disk_during_initialization_retains_the_cause() {
    use deve_ledger::store::damage::{Damage, trace};
    let attempt = |plan: &[(usize, Damage)]| {
        let dir = Directory::new();
        let (result, seen) = trace(plan, || {
            Store::create(
                &dir.0,
                &descriptor(),
                repo("R1"),
                Options::default(),
                NO_TIME,
            )
        });
        if plan.is_empty() {
            result.unwrap().close().unwrap();
        } else {
            assert_eq!(seen.hits, 1);
            let error = result.err().expect("a failed write cannot open the store");
            let cause = match &error {
                StoreError::Io(e)
                | StoreError::Redb(redb::Error::Io(e))
                | StoreError::Commit(redb::CommitError::Storage(redb::StorageError::Io(e))) => e,
                _ => panic!("first cause lost at write {}: {error:?}", plan[0].0),
            };
            assert_eq!(cause.kind(), std::io::ErrorKind::StorageFull);
            assert!(!dir.0.join("ledger.sums").exists());
            // A failure after publication must leave a complete store.
            initialized(&dir.0, Options::default()).close().unwrap();
        }
        seen.reread
    };
    let mut ordinals = attempt(&[]);
    ordinals.insert(1);
    assert!(ordinals.len() > 1);
    for ordinal in ordinals {
        attempt(&[(ordinal, Damage::Full)]);
    }
}

/// D138. `deve check` locks the ledger for reading, and may do so after an
/// opener has tried the lock and before redb takes it. The opener has then
/// consumed the table. It fails, and the table comes back.
#[test]
fn a_reader_that_takes_the_lock_during_an_open_costs_no_table() {
    use deve_ledger::store::{Point, with_point_observer};
    use redb::{StorageBackend, backends::FileBackend};
    use std::{cell::Cell, ops::Bound::Unbounded, rc::Rc};
    for recover in [false, true] {
        let dir = Directory::new();
        let path = dir.0.join("ledger.redb");
        initialized(&dir.0, Options::default()).close().unwrap();
        // All checksums but the last. That one says that the next open is to
        // compare the file.
        let sums = || {
            let mut table = fs::read(dir.0.join("ledger.sums")).unwrap();
            let seal = table.split_off(table.len() - 16);
            (table, seal)
        };
        let before = sums();
        let ledger = fs::read(&path).unwrap();
        let reader = Rc::new(FileBackend::new(fs::File::open(&path).unwrap()));
        let consumed = Rc::new(Cell::new(false));
        let (lock, seen) = (reader.clone(), consumed.clone());
        let result = with_point_observer(
            move |point, _| match point {
                Point::LockProbeAfter => {
                    assert!(lock.try_lock_shared_range(Unbounded, Unbounded).unwrap());
                }
                Point::SumsRemovalSyncAfter => seen.set(true),
                _ => {}
            },
            || match recover {
                false => Store::open(&dir.0, repo("R1"), Options::default(), NO_TIME).map(drop),
                true => Store::recover_derived(&dir.0, repo("R1"), Options::default()),
            },
        );
        assert!(matches!(result, Err(StoreError::StoreLocked)), "{result:?}");
        assert!(consumed.get());
        let after = sums();
        assert!(after.0 == before.0 && after.1 != before.1);
        assert_eq!(fs::read(&path).unwrap(), ledger);
        reader.unlock_range(Unbounded, Unbounded).unwrap();
        initialized(&dir.0, Options::default()).close().unwrap();
    }
}

/// Every table definition is fixed, so a stored table of other types or of
/// another kind is damage, at an open and at a recovery.
#[test]
fn a_table_of_another_definition_is_corruption() {
    const ALIASES: TableDefinition<&[u8], &[u8]> = TableDefinition::new("aliases");
    let pin = repo("R1");
    for multimap in [false, true] {
        let directory = Directory::new();
        let path = &directory.0;
        initialized(path, Options::default()).close().unwrap();
        // This edit models what a writer could commit through redb alone.
        let sums = path.join("ledger.sums");
        if sums.try_exists().unwrap() {
            std::fs::remove_file(sums).unwrap();
        }
        let db = Database::open(path.join("ledger.redb")).unwrap();
        let txn = db.begin_write().unwrap();
        assert!(txn.delete_table(ALIASES).unwrap());
        if multimap {
            let other = MultimapTableDefinition::<&[u8], &[u8]>::new("aliases");
            txn.open_multimap_table(other).unwrap();
        } else {
            let other = TableDefinition::<u64, u64>::new("aliases");
            txn.open_table(other).unwrap();
        }
        txn.commit().unwrap();
        db.close().unwrap();
        let opened = Store::open(path, pin, Options::default(), NO_TIME).err();
        let recovered = Store::recover_derived(path, pin, Options::default()).err();
        for found in [opened, recovered] {
            let found = found.unwrap();
            assert_eq!(found.class(), ErrorClass::Corrupt, "{multimap} {found:?}");
        }
    }
}

/// A file that is no database is corruption, at an open and at a recovery.
#[test]
fn a_file_that_is_no_database_is_corruption() {
    let directory = Directory::new();
    let path = &directory.0;
    fs::write(path.join("ledger.redb"), [7; 4096]).unwrap();
    assert!(matches!(
        Store::open(path, repo("R1"), Options::default(), NO_TIME),
        Err(StoreError::StoreCorrupt("redb"))
    ));
    assert!(matches!(
        Store::recover_derived(path, repo("R1"), Options::default()),
        Err(StoreError::StoreCorrupt("redb"))
    ));
}

#[test]
fn empty_and_missing_meta_are_refused() {
    let empty = Directory::new();
    let file = empty.0.join("ledger.redb");
    fs::write(&file, []).unwrap();
    assert!(matches!(
        Store::open(&empty.0, repo("R1"), Options::default(), NO_TIME),
        Err(StoreError::StoreCorrupt(_))
    ));
    assert!(matches!(
        Store::create(
            &empty.0,
            &descriptor(),
            repo("R1"),
            Options::default(),
            NO_TIME
        ),
        Err(StoreError::StoreCorrupt(_))
    ));
    assert_eq!(fs::metadata(&file).unwrap().len(), 0);

    Database::create(&file).unwrap().close().unwrap();
    assert!(fs::metadata(&file).unwrap().len() > 0);
    assert!(matches!(
        Store::open(&empty.0, repo("R1"), Options::default(), NO_TIME),
        Err(StoreError::StoreCorrupt("meta"))
    ));
}

#[test]
fn publication_races_create_one_bound_store() {
    for both_create in [true, false] {
        let directory = Directory::new();
        let path = &directory.0;
        let barrier = Barrier::new(2);
        std::thread::scope(|s| {
            let first = s.spawn(|| {
                barrier.wait();
                Store::create(path, &descriptor(), repo("R1"), Options::default(), NO_TIME)
            });
            let second = s.spawn(|| {
                barrier.wait();
                if both_create {
                    Store::create(path, &descriptor(), repo("R1"), Options::default(), NO_TIME)
                } else {
                    Store::open(path, repo("R1"), Options::default(), NO_TIME)
                }
            });
            let a = first.join().unwrap();
            let b = second.join().unwrap();
            let winner = match (a, b) {
                (Ok(store), Err(StoreError::StoreLocked)) => store,
                (Ok(store), Err(StoreError::StoreMissing)) if !both_create => store,
                (Err(StoreError::StoreLocked), Ok(store)) if both_create => store,
                _ => panic!("the race did not produce one open store"),
            };
            assert_eq!(winner.table_rows("meta").unwrap().len(), 4);
            winner.close().unwrap();
        });
        Store::open(path, repo("R1"), Options::default(), NO_TIME)
            .unwrap()
            .close()
            .unwrap();
        let mut files: Vec<_> = fs::read_dir(path)
            .unwrap()
            .map(|f| f.unwrap().file_name())
            .collect();
        files.sort();
        assert_eq!(files, [".ledger.redb.lock", "ledger.redb", "ledger.sums"]);
    }
}

#[test]
fn configured_limits_compare_every_component_and_raise_atomically() {
    let directory = Directory::new();
    let path = &directory.0;
    let options = Options {
        limits: Limits {
            events: 10,
            chars: 3,
            parent_links: 10,
        },
        ..Options::default()
    };
    let mut store = initialized(path, options);
    let world = World::build();
    let big = text_op(&world, "c0", insert(0, "abc"), &[], &[world.id("c0")], 3030);
    for name in ["g1", "c0"] {
        store.deliver(&frame(world.get(name)), NO_TIME).unwrap();
    }
    assert_eq!(
        store.deliver(&frame(&big), NO_TIME).unwrap(),
        Response::New(State::Held(Hold::CapacityExceeded))
    );
    assert!(store.is_held(&node(&world, "c0")).unwrap());
    let before = store.snapshot().unwrap();
    let counters = store.table_rows("counters").unwrap();
    store.close().unwrap();

    let equal = Store::open(path, repo("R1"), options, NO_TIME).unwrap();
    assert_eq!(equal.snapshot().unwrap(), before);
    assert_eq!(equal.table_rows("counters").unwrap(), counters);
    equal.close().unwrap();
    for limits in [
        Limits {
            chars: 2,
            ..options.limits
        },
        Limits {
            events: 9,
            chars: 4,
            ..options.limits
        },
        Limits {
            parent_links: 9,
            ..options.limits
        },
        // One lower component refuses, whatever the others gain.
        Limits {
            events: 11,
            chars: 2,
            ..options.limits
        },
        Limits {
            chars: 4,
            parent_links: 9,
            ..options.limits
        },
    ] {
        assert!(matches!(
            Store::open(path, repo("R1"), Options { limits, ..options }, NO_TIME),
            Err(StoreError::LimitsLowered)
        ));
    }
    let limits = Limits {
        chars: 4,
        ..options.limits
    };
    let store = Store::open(path, repo("R1"), Options { limits, ..options }, NO_TIME).unwrap();
    assert_eq!(store.state(&big.id).unwrap(), Some(State::Admitted));
    store.close().unwrap();

    // Check the old limits before a second open could apply the raise again.
    assert!(matches!(
        Store::open(path, repo("R1"), options, NO_TIME),
        Err(StoreError::LimitsLowered)
    ));
    let store = Store::open(path, repo("R1"), Options { limits, ..options }, NO_TIME).unwrap();
    assert_eq!(store.state(&big.id).unwrap(), Some(State::Admitted));
    assert_eq!(
        table_value(&store, "meta", b"limits"),
        versioned(&[10u64.to_be_bytes(), 4u64.to_be_bytes(), 10u64.to_be_bytes()].concat())
    );
}
