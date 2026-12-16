use super::queries::edit_file;
use super::*;
use deve_ledger::store::codec::{self, Section};
use deve_ledger::store::{PageAnswer, RequestStatus, StoreError};
use deve_model::IntentId;
use redb::TableDefinition;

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
const OTHER_DERIVED: [&str; 12] = [
    "docs",
    "waiting",
    "grants_by_grantee",
    "revocations_by_grant",
    "control_levels",
    "heads",
    "counters",
    "delivery",
    "claim_ops",
    "heights",
    "history_order",
    "intents",
];

type Table = Vec<(Vec<u8>, Vec<u8>)>;
fn snapshot(store: &Store, tables: impl IntoIterator<Item = &'static str>) -> Vec<Table> {
    tables
        .into_iter()
        .map(|name| store.table_rows(name).unwrap())
        .collect()
}

type ReceiptAnswers = Vec<(RequestStatus, Vec<PageAnswer>)>;
fn receipts(db: &Store, records: &[u64]) -> ReceiptAnswers {
    records
        .iter()
        .map(|&n| {
            let (key, digest) = request(n);
            let status = db.request_status(key, digest).unwrap();
            let mut pages = Vec::new();
            if let RequestStatus::Receipt(r) = &status {
                for (section, count, width) in [
                    (Section::Ops, r.op_count, codec::OPS_PER_PAGE as u64),
                    (
                        Section::Detail,
                        r.detail_bytes,
                        codec::DETAIL_PAGE_BYTES as u64,
                    ),
                ] {
                    let total = count.div_ceil(width);
                    for page in 0..total {
                        let a = db
                            .request_page(key, digest, r.fingerprint, section, page)
                            .unwrap();
                        assert!(matches!(a, PageAnswer::Page(_)), "{a:?}");
                        pages.push(a);
                    }
                    assert_eq!(
                        db.request_page(key, digest, r.fingerprint, section, total)
                            .unwrap(),
                        PageAnswer::NoSuchPage
                    );
                }
            }
            (status, pages)
        })
        .collect()
}

fn claims(db: &Store) -> Table {
    let mut expected = Vec::new();
    for (key, value) in db.table_rows("request_chunks").unwrap() {
        // Request key (32+16), section tag, page number, then a
        // versioned payload consisting of a run of 32-byte IDs.
        if key[48] != Section::Claim as u8 {
            continue;
        }
        assert_eq!(value[0], 1);
        assert_eq!((value.len() - 1) % 32, 0);
        for id in value[1..].chunks_exact(32) {
            let index_key = [&key[..32], id, &key[32..48]].concat();
            expected.push((index_key, Vec::new()));
        }
    }
    expected.sort_unstable();
    assert!(!expected.is_empty());
    assert_eq!(db.table_rows("claim_ops").unwrap(), expected);
    expected
}

fn all_heads(db: &Store, branches: &BTreeSet<BranchId>) -> Vec<Vec<OpId>> {
    let cut = db.test_read().unwrap();
    let mut targets = vec![Target::Tree, Target::Repository];
    for (id, state) in cut.ops().unwrap() {
        let t = cut.op(&id).unwrap().unwrap().target;
        if state == State::Admitted && !targets.contains(&t) {
            targets.push(t);
        }
    }
    let mut result = Vec::new();
    for t in targets {
        for &b in branches {
            let heads = cut.heads(t, b).unwrap();
            assert_eq!(heads, expected_heads(&cut, t, b));
            result.push(heads);
        }
    }
    result
}

fn generation(db: &Store) -> Vec<u8> {
    db.table_rows("counters")
        .unwrap()
        .into_iter()
        .find(|(k, _)| k == b"generation")
        .unwrap()
        .1
}

#[derive(Clone, Copy, Debug)]
enum Damage {
    WrongRows,
    MissingAll,
    MissingNodeTable,
}

fn check_rebuild(damage: Damage) {
    let w = World::build();
    let options = Options::default();
    let dir = Directory::new();
    let mut db = store(&dir, options);
    let mut reference = Reference::new(repo("R1"), &descriptor(), &[1]).unwrap();
    let branches = [BranchId::MAIN, w.get("k1").op.branch].into();
    let mut received = BTreeMap::new();
    let a = text_op(&w, "m1", insert(0, "x"), &[w.id("tm")], &[w.id("g1")], 9501);
    let b = text_op(&w, "m1", insert(0, "y"), &[w.id("tm")], &[w.id("g1")], 9502);
    let [x, y] = if a.id > b.id { [a, b] } else { [b, a] };
    let control = text_op(
        &w,
        "c0",
        Payload::Revert {
            targets: vec![w.id("uP")],
        },
        &[w.id("uP")],
        &[],
        9503,
    );
    let after = text_op(
        &w,
        "c0",
        Payload::Revert {
            targets: vec![control.id],
        },
        &[control.id],
        &[],
        9504,
    );
    let parked = edit(&w, 9505, &[OpId([0xcc; 32])], &[]);
    let mut after_revocation = w.get("g2").op.clone();
    after_revocation.intent = IntentId::from_u64(9508);
    after_revocation.auth_deps = [w.id("rv1"), w.id("g2")].into();
    let after_revocation = signed(after_revocation, "R");
    for f in [
        w.get("g1"),
        w.get("g2"),
        w.get("c0"),
        w.get("uP"),
        w.get("t0"),
        w.get("m1"),
        w.get("tm"),
        &x,
        &y,
        w.get("k1"),
        w.get("rv1"),
        &after_revocation,
        &control,
        &after,
        &parked,
    ] {
        let time = 200 + received.len() as u64;
        let wire = frame(f);
        let response = db.deliver(&wire, &|| Some(time)).unwrap();
        assert_eq!(response, reference.deliver(&wire));
        if f.id == after_revocation.id {
            assert_eq!(response, Response::New(State::Admitted));
        }
        received.insert(f.id, Some(time));
    }
    let existing = frame(w.get("t0"));
    let paged = vec![existing.as_slice(); codec::OPS_PER_PAGE + 1];
    assert!(
        matches!(settle(&mut db, 60, &paged), Settlement::Receipt(r) if r.op_count == paged.len() as u64)
    );
    let claim = edit(&w, 9506, &[OpId([0xdd; 32])], &[w.id("c0")]);
    assert!(matches!(
        settle(&mut db, 61, &[&frame(&claim)]),
        Settlement::Waiting { .. }
    ));
    let bad = text_op(&w, "c0", insert(500, "bad"), &[w.id("t0")], &[], 9507);
    assert!(matches!(
        settle(&mut db, 62, &[&frame(&bad)]),
        Settlement::Receipt(_)
    ));
    db.test_put_alias("proposal", w.get("k1").op.branch)
        .unwrap();

    let compare = |store: &Store| {
        crate::persistent::compare_ledger(store, &reference, &branches, &received);
        crate::persistent::compare_derived(store, &reference);
    };
    compare(&db);
    let primary = snapshot(&db, PRIMARY);
    assert!(!primary[7].is_empty());
    let status = receipts(&db, &[60, 61, 62]);
    assert!(status[0].1.len() >= 2);
    let claim_rows = claims(&db);
    let got = answers(&db, 541);
    assert!(got.1 > 0, "no positive revocation answer before rebuild");
    let heads = all_heads(&db, &branches);
    let old_generation = generation(&db);
    let derived = || OTHER_DERIVED.into_iter().chain(INDEX);
    for side in [0, 1] {
        let r = rows(&db, side);
        assert_eq!(r[&w.id("tm")].chain, r[&x.id].chain);
        assert_ne!(r[&w.id("tm")].chain, r[&y.id].chain);
    }

    match damage {
        Damage::WrongRows => {
            db.fail_rebuild_before_commit();
            let old = snapshot(&db, derived());
            assert!(matches!(
                db.rebuild_derived(),
                Err(StoreError::InjectedRebuildFault)
            ));
            assert_eq!(snapshot(&db, derived()), old);
            assert_eq!(snapshot(&db, PRIMARY), primary);
            // Both governance roots are in after_revocation's past. The stale
            // chain key still matches one of them if rebuild swaps their labels.
            let g2 = w.id("g2");
            let Reach { chain, pos, .. } = rows(&db, 0)[&g2];
            let (key, value) = revoke_row(g2, chain, pos);
            for table in derived() {
                let (key, value): (&[u8], &[u8]) = match table {
                    "counters" => (b"generation", &old_generation),
                    "reach_L_revoke" => (&key, &value),
                    _ => (&[0xf0; 7], &[1, 255]),
                };
                db.test_replace_derived(table, key, value).unwrap();
            }
            db.rebuild_derived().unwrap();
        }
        Damage::MissingAll | Damage::MissingNodeTable => {
            db.close().unwrap();
            let only_node = matches!(damage, Damage::MissingNodeTable);
            edit_file(&dir, |txn| {
                for name in derived().filter(|&name| !only_node || name == "reach_L_node") {
                    assert!(
                        txn.delete_table(TableDefinition::<&[u8], &[u8]>::new(name))
                            .unwrap()
                    );
                }
            });
            let refused = Store::open(&dir.0, repo("R1"), options, NO_TIME);
            if only_node {
                assert!(matches!(
                    refused,
                    Err(StoreError::StoreCorrupt("reach_L_node"))
                ));
            } else {
                assert!(matches!(refused, Err(StoreError::DerivedMissing)));
            }
            assert!(matches!(
                Store::recover_derived(&dir.0, repo("R2"), options),
                Err(StoreError::PinMismatch)
            ));
            Store::recover_derived(&dir.0, repo("R1"), options).unwrap();
            db = open(&dir, options);
        }
    }

    let next_gen = generation(&db);
    assert_ne!(next_gen, old_generation);
    assert_eq!(db.table_rows("delivery").unwrap().len(), 0);
    assert_eq!(snapshot(&db, PRIMARY), primary);
    assert_eq!(receipts(&db, &[60, 61, 62]), status);
    assert_eq!(claims(&db), claim_rows);
    assert_eq!(all_heads(&db, &branches), heads);
    assert_eq!(answers(&db, 541), got);
    for side in [0, 1] {
        let r = rows(&db, side);
        assert_eq!(r[&w.id("tm")].chain, r[&y.id].chain);
        assert_ne!(r[&w.id("tm")].chain, r[&x.id].chain);
    }
    compare(&db);
    invariants(&db);
}

#[test]
fn group_e_wrong_derived_rows_and_fault_before_commit() {
    check_rebuild(Damage::WrongRows);
}
#[test]
fn group_e_all_derived_tables_missing() {
    check_rebuild(Damage::MissingAll);
}
#[test]
fn group_e_one_reach_table_missing() {
    check_rebuild(Damage::MissingNodeTable);
}

#[test]
fn group_e_recovery_rejects_repeated_generation() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    fn entropy(out: &mut [u8]) -> std::io::Result<()> {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        // Publication suffix, creation generation, repeated recovery draw,
        // then the fresh generation.
        out.fill(if CALLS.fetch_add(1, Ordering::Relaxed) < 3 {
            7
        } else {
            9
        });
        Ok(())
    }
    let dir = Directory::new();
    let options = Options {
        entropy,
        ..Options::default()
    };
    let db = store(&dir, options);
    assert_eq!(generation(&db), [&[1u8][..], &[7; 16]].concat());
    db.close().unwrap();
    edit_file(&dir, |txn| {
        assert!(
            txn.delete_table(TableDefinition::<&[u8], &[u8]>::new("reach_L_node"))
                .unwrap()
        );
    });
    Store::recover_derived(&dir.0, repo("R1"), options).unwrap();
    let db = open(&dir, options);
    assert_eq!(generation(&db), [&[1u8][..], &[9; 16]].concat());
}
