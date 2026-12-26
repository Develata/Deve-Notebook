//! P5-2 admission projections and the two recovery lifecycles.
#![cfg(all(feature = "store", feature = "testkit"))]

extern crate deve_ledger as reference_crate;

#[allow(dead_code)]
mod common;
mod harness;
mod persistent;
mod support;

use deve_ledger::store::{Limits, Options, Store, StoreError, inspect_store_copy};
use deve_ledger::{Hold, Response, State};
use deve_model::{OpId, Target};
use harness::{descriptor, frame, insert, node, text_op};
use persistent::{Directory, NO_TIME, table_value};
use redb::{Database, TableDefinition};
use std::fs;
use support::{Signed, World, repo};

const TABLES: [&str; 3] = ["heights", "history_order", "intents"];
const PRIMARY: [&str; 8] = [
    "meta",
    "ops",
    "dag_log",
    "pending_frames",
    "requests",
    "request_chunks",
    "rejected_seen",
    "aliases",
];
type TableRows = Vec<(Vec<u8>, Vec<u8>)>;

fn create(dir: &Directory, options: Options<'_>) -> Store {
    Store::create(&dir.0, &descriptor(), repo("R1"), options, NO_TIME).unwrap()
}

fn open(dir: &Directory, options: Options<'_>) -> Store {
    Store::open(&dir.0, repo("R1"), options, NO_TIME).unwrap()
}

fn assert_refuses(dir: &Directory) {
    assert!(matches!(
        Store::open(&dir.0, repo("R1"), Options::default(), NO_TIME),
        Err(StoreError::DerivedMissing)
    ));
}

fn deliver(store: &mut Store, op: &Signed, expected: State) {
    assert_eq!(
        store.deliver(&frame(op), NO_TIME).unwrap(),
        Response::New(expected),
        "{:?}",
        op.op
    );
}

fn seed(store: &mut Store, world: &World, names: &[&str]) {
    for name in names {
        deliver(store, world.get(name), State::Admitted);
    }
}

fn snapshot<const N: usize>(store: &Store, tables: [&str; N]) -> [TableRows; N] {
    let cut = store.test_read().unwrap();
    tables.map(|table| cut.table_rows(table).unwrap())
}

fn drop_tables(dir: &Directory, tables: &[&str]) {
    // This edit models what a writer could commit through redb alone.
    let sums = dir.0.join("ledger.sums");
    if sums.try_exists().unwrap() {
        std::fs::remove_file(sums).unwrap();
    }
    let raw = Database::open(dir.0.join("ledger.redb")).unwrap();
    let txn = raw.begin_write().unwrap();
    for name in tables {
        assert!(
            txn.delete_table(TableDefinition::<&[u8], &[u8]>::new(name))
                .unwrap()
        );
    }
    txn.commit().unwrap();
    raw.close().unwrap();
}

// Build the expected bytes independently of the store. The fixture's
// numerical heights are supplied explicitly from its dependency graph.
fn expected_rows(ops: &[(&Signed, u64)]) -> [TableRows; 3] {
    let [mut heights, mut history, mut intents] = [vec![], vec![], vec![]];
    for (signed, height) in ops {
        let op = &signed.op;
        let id = &signed.id.0;
        let dag = match op.target {
            Target::Repository => vec![0; 33],
            Target::Tree => [&[1], &[0; 32][..]].concat(),
            Target::Doc(doc) => [&[2], &doc.0[..]].concat(),
        };
        let height = height.to_be_bytes();
        heights.push((id.to_vec(), [&[1], height.as_slice()].concat()));
        history.push(([dag.as_slice(), &height, id].concat(), vec![]));
        intents.push((
            [op.author.0.as_slice(), &op.intent.0, &dag, id].concat(),
            vec![],
        ));
    }
    for rows in [&mut heights, &mut history, &mut intents] {
        rows.sort_unstable();
    }
    [heights, history, intents]
}

fn chain(store: &Store, id: OpId) -> u64 {
    let row = table_value(store, "reach_R_op", &id.0);
    u64::from_be_bytes(row[1..9].try_into().unwrap())
}

#[test]
fn derived_online_and_two_causal_rebuild_orders() {
    let options = Options {
        replica_budget: u64::MAX,
        ..Options::default()
    };
    let dir = Directory::new();
    let world = World::build();
    let mut store = create(&dir, options);
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    // Same author and intent, same DAG and height, different OpIds.
    let [a, b] =
        ["x", "y"].map(|s| text_op(&world, "c0", insert(0, s), &[world.id("t0")], &[], 9000));
    let [lo, hi] = if a.id < b.id { [a, b] } else { [b, a] };
    for sibling in [&hi, &lo] {
        deliver(&mut store, sibling, State::Admitted);
    }
    assert_eq!(chain(&store, world.id("t0")), chain(&store, hi.id));
    assert_ne!(chain(&store, world.id("t0")), chain(&store, lo.id));

    let pristine = snapshot(&store, TABLES);
    assert_eq!(
        pristine,
        expected_rows(&[
            (world.get("g1"), 0),
            (world.get("c0"), 1),
            (world.get("t0"), 2),
            (&lo, 3),
            (&hi, 3),
        ])
    );
    let primary = snapshot(&store, PRIMARY);
    let answers = store.snapshot().unwrap();
    let generation = table_value(&store, "counters", b"generation");
    assert!(!store.test_hot().is_empty());
    for table in TABLES {
        store.test_replace_derived(table, b"bad", b"wrong").unwrap();
    }
    for rows in snapshot(&store, TABLES) {
        assert_eq!(rows, [(b"bad".to_vec(), b"wrong".to_vec())]);
    }

    store.rebuild_derived().unwrap();
    assert!(
        store.test_hot().is_empty(),
        "online rebuild must clear hot replicas"
    );
    assert_ne!(generation, table_value(&store, "counters", b"generation"));
    assert!(store.table_rows("delivery").unwrap().is_empty());
    assert_eq!(store.snapshot().unwrap(), answers);
    assert_eq!(snapshot(&store, TABLES), pristine);
    assert_eq!(chain(&store, world.id("t0")), chain(&store, lo.id));
    assert_ne!(chain(&store, world.id("t0")), chain(&store, hi.id));

    store.test_rebuild_derived_reverse_ready().unwrap();
    assert_eq!(snapshot(&store, TABLES), pristine);
    assert_eq!(chain(&store, world.id("t0")), chain(&store, hi.id));
    assert_ne!(chain(&store, world.id("t0")), chain(&store, lo.id));
    assert_eq!(snapshot(&store, PRIMARY), primary);

    store.close().unwrap();
    drop_tables(&dir, &TABLES);
    assert_refuses(&dir);
    Store::recover_derived(&dir.0, repo("R1"), options).unwrap();
    let store = open(&dir, options);
    assert_eq!(snapshot(&store, TABLES), pristine);
    assert_eq!(snapshot(&store, PRIMARY), primary);
    assert_eq!(store.snapshot().unwrap(), answers);
}

// A readable generation is excluded (group_e_recovery_rejects_repeated_generation).
// A row whose *value* no longer decodes has no say in the new delivery history.
#[test]
fn derived_replaces_unreadable_delivery_generations() {
    let world = World::build();
    let mut bad_version = [7; 17];
    bad_version[0] = 2;
    let options = Options {
        // A malformed tag followed by this draw is still unreadable.
        entropy: |bytes| {
            bytes.fill(7);
            Ok(())
        },
        ..Options::default()
    };
    for offline in [true, false] {
        for value in [
            Some(&[1, 2][..]),
            Some(&bad_version),
            Some(&[]),
            Some(&[1; 16]),
            Some(&[1; 18]),
            None,
        ] {
            let dir = Directory::new();
            let mut store = create(&dir, options);
            seed(&mut store, &world, &["g1", "c0", "t0"]);
            let primary = snapshot(&store, PRIMARY);
            let answers = store.snapshot().unwrap();
            let projections = snapshot(&store, TABLES);
            store
                .test_edit_raw_row("counters", b"generation", value)
                .unwrap();
            if offline {
                store.close().unwrap();
                Store::recover_derived(&dir.0, repo("R1"), options).unwrap();
            } else {
                store.rebuild_derived().unwrap();
                assert_eq!(store.snapshot().unwrap(), answers);
                store.close().unwrap();
            }

            let store = open(&dir, options);
            let tip = store.reader().live_tip(&[]).unwrap();
            assert_eq!(tip.position.generation, [7; 16]);
            assert_eq!(tip.position.number, 0);
            assert!(store.table_rows("delivery").unwrap().is_empty());
            assert_eq!(snapshot(&store, PRIMARY), primary);
            assert_eq!(snapshot(&store, TABLES), projections);
            assert_eq!(store.snapshot().unwrap(), answers);
        }
    }
}

#[test]
fn derived_recovers_pre_p5_store() {
    let dir = Directory::new();
    let file = dir.0.join("ledger.redb");
    fs::write(&file, include_bytes!("fixtures/pre-p5-store.redb.fixture")).unwrap();
    // A writable redb inspection changes the header. Keep the inspection
    // separate from the store and the checksums it will leave on close.
    let inspect = || {
        let copy = Directory::new();
        let path = copy.0.join("ledger.redb");
        fs::copy(&file, &path).unwrap();
        inspect_store_copy(&path, repo("R1")).unwrap()
    };
    let before = inspect();
    let schema = before.tables["meta"]
        .iter()
        .find(|(key, _)| key == b"schema")
        .unwrap();
    assert_eq!(schema.1, [1, 0, 0, 0, 1]);
    assert_eq!(before.tables["dag_log"].len(), 3);
    for table in TABLES {
        assert!(!before.tables.contains_key(table));
    }
    assert_refuses(&dir);
    assert_eq!(inspect(), before);

    let options = Options::default();
    Store::recover_derived(&dir.0, repo("R1"), options).unwrap();
    let store = open(&dir, options);
    let world = World::build();
    assert_eq!(
        store.text(&node(&world, "c0")).unwrap().as_deref(),
        Some("ab")
    );
    assert_eq!(
        snapshot(&store, TABLES),
        expected_rows(&[
            (world.get("g1"), 0),
            (world.get("c0"), 1),
            (world.get("t0"), 2)
        ])
    );
    for table in PRIMARY {
        assert_eq!(
            store.table_rows(table).unwrap(),
            before.tables[table],
            "{table}"
        );
    }
}

#[test]
fn derived_open_refuses_each_short_table() {
    let options = Options::default();
    let world = World::build();
    for table in TABLES {
        let dir = Directory::new();
        let mut store = create(&dir, options);
        seed(&mut store, &world, &["g1", "c0", "t0"]);
        let (key, _) = &store.table_rows(table).unwrap()[0];
        store.test_edit_raw_row(table, key, None).unwrap();
        let lengths = snapshot(&store, TABLES).map(|rows| rows.len());
        assert_eq!(lengths.iter().filter(|&&len| len == 2).count(), 1);
        store.close().unwrap();
        assert!(
            matches!(
                Store::open(&dir.0, repo("R1"), options, NO_TIME),
                Err(StoreError::DerivedMissing)
            ),
            "missed short {table}"
        );
    }
}

#[test]
fn derived_open_refuses_each_long_table() {
    let options = Options::default();
    let world = World::build();
    for table in TABLES {
        let dir = Directory::new();
        let mut store = create(&dir, options);
        seed(&mut store, &world, &["g1", "c0", "t0"]);
        let (key, value) = store.table_rows(table).unwrap().remove(0);
        // A row for an OpId no op has, with a well-formed key and value.
        let mut extra = key.clone();
        let id = extra.len() - 32;
        extra[id..].fill(0xfe);
        assert_ne!(extra, key);
        store
            .test_edit_raw_row(table, &extra, Some(&value))
            .unwrap();
        let lengths = snapshot(&store, TABLES).map(|rows| rows.len());
        assert_eq!(lengths.iter().filter(|&&len| len == 4).count(), 1);
        store.close().unwrap();
        assert!(
            matches!(
                Store::open(&dir.0, repo("R1"), options, NO_TIME),
                Err(StoreError::DerivedMissing)
            ),
            "missed long {table}"
        );
    }
}

#[test]
fn derived_open_reports_missing_table_even_at_zero_rows() {
    for table in TABLES {
        let dir = Directory::new();
        let store = create(&dir, Options::default());
        assert_eq!(snapshot(&store, TABLES), expected_rows(&[]));
        store.close().unwrap();
        drop_tables(&dir, &[table]);
        assert_refuses(&dir);
    }
}

#[test]
fn derived_open_count_allows_compensating_faults() {
    let options = Options::default();
    let world = World::build();
    let dir = Directory::new();
    let mut store = create(&dir, options);
    seed(&mut store, &world, &["g1"]);
    let before = store.table_rows("heights").unwrap();
    let (id, height) = &before[0];
    assert_ne!(id, &[0xfe; 32]);
    store.test_edit_raw_row("heights", id, None).unwrap();
    store
        .test_edit_raw_row("heights", &[0xfe; 32], Some(height))
        .unwrap();
    store.close().unwrap();
    let mut store = open(&dir, options);
    assert_eq!(
        store.table_rows("heights").unwrap(),
        [(vec![0xfe; 32], height.clone())]
    );
    assert!(matches!(
        store.deliver(&frame(world.get("c0")), NO_TIME),
        Err(StoreError::StoreCorrupt("heights")),
    ));
    store.close().unwrap();
    let raw = inspect_store_copy(&dir.0.join("ledger.redb"), repo("R1")).unwrap();
    assert_eq!(raw.tables["dag_log"].len(), 1);
    for table in TABLES {
        assert_eq!(raw.tables[table].len(), 1);
    }
}

#[test]
fn derived_height_overflow_aborts_admission() {
    let options = Options::default();
    let world = World::build();
    let dir = Directory::new();
    let mut store = create(&dir, options);
    seed(&mut store, &world, &["g1"]);
    let max_height = [&[1], u64::MAX.to_be_bytes().as_slice()].concat();
    store
        .test_edit_raw_row("heights", &world.id("g1").0, Some(&max_height))
        .unwrap();
    let before = snapshot(&store, TABLES);
    assert!(matches!(
        store.deliver(&frame(world.get("c0")), NO_TIME),
        Err(StoreError::CounterOverflow)
    ));
    store.close().unwrap();
    let store = open(&dir, options);
    assert_eq!(store.state(&world.id("c0")).unwrap(), None);
    assert_eq!(snapshot(&store, TABLES), before);
}

#[test]
fn derived_height_crosses_dags_on_wake_and_limit_raise() {
    let world = World::build();
    let limited = Options {
        limits: Limits {
            chars: 3,
            ..Limits::default()
        },
        ..Options::default()
    };
    let dir = Directory::new();
    let mut store = create(&dir, limited);
    deliver(&mut store, world.get("t0"), State::Parked);
    assert_eq!(snapshot(&store, TABLES), expected_rows(&[]));
    seed(&mut store, &world, &["g1", "c0", "m1", "tm"]);
    assert_eq!(store.state(&world.id("t0")).unwrap(), Some(State::Admitted));
    let high = text_op(
        &world,
        "c0",
        insert(0, "z"),
        &[world.id("t0")],
        &[world.id("tm")],
        9001,
    );
    deliver(&mut store, &high, State::Held(Hold::CapacityExceeded));
    let mut expected = vec![
        (world.get("g1"), 0),
        (world.get("c0"), 1),
        (world.get("t0"), 2),
        (world.get("m1"), 2),
        (world.get("tm"), 3),
    ];
    assert_eq!(snapshot(&store, TABLES), expected_rows(&expected));
    store.close().unwrap();

    let mut store = open(&dir, Options::default());
    assert_eq!(store.state(&high.id).unwrap(), Some(State::Admitted));
    assert_eq!(
        store.text(&node(&world, "c0")).unwrap().as_deref(),
        Some("zab")
    );
    expected.push((&high, 4));
    assert_eq!(snapshot(&store, TABLES), expected_rows(&expected));
    store.rebuild_derived().unwrap();
    assert_eq!(snapshot(&store, TABLES), expected_rows(&expected));
}
