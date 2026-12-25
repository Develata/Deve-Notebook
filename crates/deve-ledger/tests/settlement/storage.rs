//! C: transaction faults, page reads, claim replacement and rebuild.

use super::rules::{chain, committed, prepared, refs};
use super::*;
use crate::harness::{frame, insert, signed, text_op};
use crate::support::World;
use deve_ledger::store::{SettlementFault, StoreError};
use deve_model::{IntentId, NodeId, OpId};
use redb::{Database, TableDefinition, WriteTransaction};
use std::{fs, path::Path, time::Instant};

const CHUNKS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("request_chunks");
const CLAIMS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("claim_ops");
const COUNTERS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("counters");

fn edit_store(path: &Path, edit: impl FnOnce(&WriteTransaction)) {
    // This edit models what a writer could commit through redb alone.
    let sums = path.join("ledger.sums");
    if sums.try_exists().unwrap() {
        std::fs::remove_file(sums).unwrap();
    }
    let db = Database::open(path.join("ledger.redb")).unwrap();
    let txn = db.begin_write().unwrap();
    edit(&txn);
    txn.commit().unwrap();
    db.close().unwrap();
}

fn assert_stopped(check: &mut Check, key: RequestKey, digest: [u8; 32], frames: &[&[u8]]) {
    let store = check.store_mut();
    assert_eq!(store.repo(), repo("R1"));
    assert_eq!(store.root_key(), descriptor().root_key);
    assert_eq!(store.supported_versions(), &[1]);
    for answer in [
        store
            .settle_signed_entry(key, repo("R2"), digest, frames, NO_TIME)
            .err(),
        store.request_status(key, digest).err(),
        store
            .request_page(key, digest, [0; 32], Section::Ops, 0)
            .err(),
        store.deliver(frames[0], NO_TIME).err(),
        store.deliver_batch(frames, NO_TIME).err(),
        store.deliver_queued(frames, NO_TIME).err(),
        store.rebuild_derived().err(),
        store.ops().err(),
        store.state(&OpId([0; 32])).err(),
        store.table_rows("requests").err(),
    ] {
        assert!(
            matches!(answer, Some(StoreError::StoreStopped)),
            "{answer:?}"
        );
    }
}

fn fail(check: &mut Check, point: SettlementFault, key: RequestKey, frames: &[&[u8]]) {
    let pin = repo("R1");
    let digest = digest_entry(pin, frames);
    check.store_mut().fail_settlement_at(point);
    let result = check
        .store_mut()
        .settle_signed_entry(key, pin, digest, frames, &|| Some(200));
    assert!(
        matches!(result, Err(StoreError::InjectedSettlementFault(p)) if p == point),
        "{result:?}"
    );
    assert_stopped(check, key, digest, frames);
    check.close();
    check.open();
}

#[test]
fn fault_at_requests_insert_never_publishes_the_ledger_first() {
    let world = World::build();
    let g = frame(world.get("g1"));
    let mut check = Check::new();
    let before = ledger_tables(check.store());
    let requests = request_tables(check.store());
    fail(
        &mut check,
        SettlementFault::RequestsInsert,
        request_key(0, 1),
        &[&g],
    );
    assert_eq!(
        ledger_tables(check.store()),
        before,
        "admission escaped the request transaction"
    );
    assert_eq!(request_tables(check.store()), requests);
    check.compare();
}

#[test]
fn faults_before_commit_preserve_existing_claim_and_pages() {
    let world = World::build();
    let (p, _) = chain(&world);
    let p_frame = frame(&p);
    let x_frame = frame(world.get("t0"));
    for point in [
        SettlementFault::BeforeRestore,
        SettlementFault::AfterRestore,
        SettlementFault::BeforeCommit,
    ] {
        let mut check = Check::new();
        prepared(&mut check, &world);
        let key = request_key(0, 1);
        assert_eq!(
            check.settle_at(key, repo("R1"), &[&p_frame], Some(100)),
            Settlement::Waiting {
                missing: vec![world.id("t0")]
            }
        );
        let before = ledger_tables(check.store());
        let requests = request_tables(check.store());
        fail(&mut check, point, key, &[&p_frame]);
        assert_eq!(ledger_tables(check.store()), before);
        assert_eq!(request_tables(check.store()), requests);
        check.compare();
        if point == SettlementFault::BeforeCommit {
            check.batch(&[&x_frame], Some(150));
            let before = ledger_tables(check.store());
            fail(&mut check, point, key, &[&p_frame]);
            assert_eq!(ledger_tables(check.store()), before);
            assert_eq!(request_tables(check.store()), requests);
            check.compare();
        }
    }
}

#[test]
fn indeterminate_commit_reopens_as_receipt_or_live_claim() {
    let world = World::build();
    let g = frame(world.get("g1"));
    let (p, _) = chain(&world);
    let (p_frame, x_frame) = (frame(&p), frame(world.get("t0")));
    for waiting in [false, true] {
        let mut check = Check::new();
        let f = if waiting {
            prepared(&mut check, &world);
            &p_frame
        } else {
            &g
        };
        let key = request_key(0, 1);
        let answer = check.model.settle(key, repo("R1"), &[f], Some(200));
        fail(&mut check, SettlementFault::AfterCommit, key, &[f]);
        check.compare();
        let status = check
            .store()
            .request_status(key, digest_entry(repo("R1"), &[f]))
            .unwrap();
        if waiting {
            assert_eq!(status, RequestStatus::Waiting);
            check.batch(&[&x_frame], Some(250));
            committed(check.settle(key, &[f]));
        } else {
            assert_eq!(status, RequestStatus::Receipt(committed(answer.clone())));
            assert_eq!(check.settle(key, &[f]), answer);
        }
    }
}

#[test]
fn counter_overflow_stops_the_handle_without_partial_record() {
    let world = World::build();
    let g = frame(world.get("g1"));
    let mut check = Check::new();
    check.close();
    edit_store(&check.dir.0, |txn| {
        let mut counters = txn.open_table(COUNTERS).unwrap();
        counters
            .insert(
                &b"next_commit"[..],
                crate::persistent::versioned(&u64::MAX.to_be_bytes()).as_slice(),
            )
            .unwrap();
    });
    check.open();
    let before = ledger_tables(check.store());
    let key = request_key(0, 1);
    let pin = repo("R1");
    let digest = digest_entry(pin, &[&g]);
    assert!(matches!(
        check
            .store_mut()
            .settle_signed_entry(key, pin, digest, &[&g], NO_TIME),
        Err(StoreError::CounterOverflow)
    ));
    assert_stopped(&mut check, key, digest, &[&g]);
    check.close();
    check.open();
    assert_eq!(ledger_tables(check.store()), before);
    assert_eq!(
        request_tables(check.store()),
        [vec![], vec![], vec![], vec![]]
    );
}

#[test]
fn shared_writer_persists_large_command_records_and_exact_pages() {
    use codec::{
        Detail, Form, Overlap, Position, RangeReason, ReceiptOp, RequestRecord, TreePositions,
    };
    let mut check = Check::new();
    let records = [
        RequestRecord {
            digest: [0x31; 32],
            form: Form::Command,
            received: Some(101),
            outcome: Outcome::Committed {
                ops: (0..1025u64)
                    .map(|n| ReceiptOp {
                        id: numbered_op(n),
                        new: n % 2 == 0,
                    })
                    .collect(),
                detail: Detail::Overlaps(
                    (0..6000)
                        .map(|i| Overlap {
                            splice_index: i,
                            lo: i,
                            hi: i + 1,
                            reason: RangeReason::RunBroken,
                        })
                        .collect(),
                ),
            },
        },
        RequestRecord {
            digest: [0x32; 32],
            form: Form::Command,
            received: None,
            outcome: Outcome::Rejected {
                code: "NameExists".to_owned(),
                failing: None,
                detail: Detail::TreePositions(
                    (0..300)
                        .map(|n| TreePositions {
                            node: NodeId(numbered_op(n).0),
                            base: None,
                            current: Some(Position {
                                parent: NodeId::ROOT,
                                name: "a".repeat(250),
                            }),
                        })
                        .collect(),
                ),
            },
        },
        RequestRecord {
            digest: [0x33; 32],
            form: Form::Command,
            received: None,
            outcome: Outcome::Committed {
                ops: vec![ReceiptOp {
                    id: numbered_op(1),
                    new: true,
                }],
                detail: Detail::Created(NodeId(numbered_op(1).0)),
            },
        },
    ];
    let mut expected_headers = Vec::new();
    let mut expected_pages = Vec::new();
    for (number, record) in records.iter().enumerate() {
        let key = request_key(0, number as u64);
        let encoded = codec::encode(record).unwrap();
        expected_headers.push((key.bytes().to_vec(), encoded.value.clone()));
        expected_pages.extend(
            encoded
                .pages
                .iter()
                .map(|p| (key.chunk_key(p.section, p.number).to_vec(), p.value.clone())),
        );
        check.store_mut().write_test_record(key, record).unwrap();
        check.close();
        check.open();
        let store = check.store();
        assert_eq!(store.table_rows("requests").unwrap(), expected_headers);
        assert_eq!(store.table_rows("request_chunks").unwrap(), expected_pages);
        assert_eq!(
            codec::decode(&encoded.value, &encoded.pages).unwrap(),
            *record
        );
        let fp = encoded.fingerprint.unwrap();
        Store::take_chunk_accesses();
        let RequestStatus::Receipt(receipt) = store.request_status(key, record.digest).unwrap()
        else {
            panic!("command receipt");
        };
        assert_eq!(Store::take_chunk_accesses(), [1, 0, 2][number]);
        assert_eq!(receipt.fingerprint, fp);
        assert_eq!(receipt.op_count, [1025, 0, 1][number]);
        assert_eq!(receipt.inline_ops.len(), [1024, 0, 1][number]);
        if number < 2 {
            assert!(receipt.detail_bytes > 65_536);
            assert!(receipt.inline_detail.is_none());
        } else {
            assert_eq!(receipt.inline_detail, Some(numbered_op(1).0.to_vec()));
        }
        if number == 0 {
            for section in [Section::Ops, Section::Detail] {
                let last = encoded
                    .pages
                    .iter()
                    .filter(|page| page.section == section)
                    .map(|page| page.number)
                    .max()
                    .unwrap();
                assert!(last > 0, "expected multiple {section:?} pages");
                assert_eq!(
                    store
                        .request_page(key, record.digest, fp, section, last + 1)
                        .unwrap(),
                    PageAnswer::NoSuchPage
                );
            }
        }
        if number == 1 {
            assert_eq!(
                store
                    .request_page(key, record.digest, fp, Section::Ops, 0)
                    .unwrap(),
                PageAnswer::NoSuchPage
            );
        }
        assert_eq!(Store::take_chunk_accesses(), 0);
        for page in encoded.pages {
            assert_eq!(
                store
                    .request_page(key, record.digest, fp, page.section, page.number)
                    .unwrap(),
                PageAnswer::Page(page.value[1..].to_vec())
            );
            assert_eq!(Store::take_chunk_accesses(), 1);
        }
    }
}

#[test]
fn forty_five_thousand_copies_have_bounded_reads_and_isolated_page_damage() {
    let world = World::build();
    let g = frame(world.get("g1"));
    let frames = vec![g.as_slice(); 45_000];
    let mut check = Check::new();
    let key = request_key(0, 1);
    let pin = repo("R1");
    let digest = digest_entry(pin, &frames);
    check
        .lookups
        .insert(key.bytes(), (key, BTreeSet::from([digest])));
    let expected = check.model.settle(key, pin, &frames, None);
    let start = Instant::now();
    let got = check
        .store_mut()
        .settle_signed_entry(key, pin, digest, &frames, NO_TIME)
        .unwrap();
    eprintln!(
        "45,000-copy settlement (store call, debug): {:.3}s",
        start.elapsed().as_secs_f64()
    );
    assert_eq!(got, expected);
    let receipt = committed(got);
    assert_eq!(receipt.op_count, 45_000);
    assert_eq!(receipt.inline_ops.len(), 1024);
    assert!(receipt.inline_ops[0].new);
    assert!(receipt.inline_ops[1..].iter().all(|op| !op.new));
    check.compare();
    check.reopen();
    let got = check
        .store_mut()
        .settle_signed_entry(key, pin, digest, &frames, &|| Some(20))
        .unwrap();
    assert_eq!(got, Settlement::Receipt(receipt.clone()));
    check.compare();
    check.reopen();

    let encoded = codec::encode(&check.model.records[&key.bytes()]).unwrap();
    assert_eq!(encoded.pages.len(), 44);
    Store::take_chunk_accesses();
    assert_eq!(
        check.store().request_status(key, digest).unwrap(),
        RequestStatus::Receipt(receipt.clone())
    );
    assert_eq!(Store::take_chunk_accesses(), 1);
    assert_eq!(receipt.detail_bytes, 0);
    assert_eq!(
        check
            .store()
            .request_page(key, digest, receipt.fingerprint, Section::Detail, 0)
            .unwrap(),
        PageAnswer::NoSuchPage
    );
    assert_eq!(Store::take_chunk_accesses(), 0);
    for page in &encoded.pages {
        assert_eq!(
            check
                .store()
                .request_page(key, digest, receipt.fingerprint, page.section, page.number)
                .unwrap(),
            PageAnswer::Page(page.value[1..].to_vec())
        );
        assert_eq!(Store::take_chunk_accesses(), 1);
    }

    check.close();
    let damaged = &encoded.pages[20];
    edit_store(&check.dir.0, |txn| {
        let mut chunks = txn.open_table(CHUNKS).unwrap();
        let mut bytes = damaged.value.clone();
        bytes[0] = 0xff;
        chunks
            .insert(
                key.chunk_key(damaged.section, damaged.number).as_slice(),
                bytes.as_slice(),
            )
            .unwrap();
    });
    check.open();
    assert_eq!(
        check.store().request_status(key, digest).unwrap(),
        RequestStatus::Receipt(receipt.clone())
    );
    assert_eq!(Store::take_chunk_accesses(), 1);
    for page in encoded
        .pages
        .iter()
        .filter(|page| page.number != damaged.number)
        .chain([damaged])
    {
        let observed =
            check
                .store()
                .request_page(key, digest, receipt.fingerprint, page.section, page.number);
        if page.number == damaged.number {
            assert!(matches!(observed, Err(StoreError::StoreCorrupt(_))));
        } else {
            assert_eq!(
                observed.unwrap(),
                PageAnswer::Page(page.value[1..].to_vec())
            );
        }
        assert_eq!(Store::take_chunk_accesses(), 1);
    }
}

#[test]
fn restored_content_change_invalidates_old_page_cursor() {
    let world = World::build();
    let g = frame(world.get("g1"));
    let original = Directory::new();
    let same = Directory::new();
    let changed = Directory::new();
    let pin = repo("R1");
    let options = Options::default();
    let key = request_key(0, 1);
    let frames = [g.as_slice()];
    let digest = digest_entry(pin, &frames);
    Store::create(&original.0, &descriptor(), pin, options, NO_TIME)
        .unwrap()
        .close()
        .unwrap();
    for copy in [&same, &changed] {
        fs::copy(original.0.join("ledger.redb"), copy.0.join("ledger.redb")).unwrap();
    }
    let mut source = Store::open(&original.0, pin, options, NO_TIME).unwrap();
    let receipt = committed(
        source
            .settle_signed_entry(key, pin, digest, &frames, &|| Some(1))
            .unwrap(),
    );
    let read = |s: &Store| {
        s.request_page(key, digest, receipt.fingerprint, Section::Ops, 0)
            .unwrap()
    };
    let old_page = read(&source);
    source.close().unwrap();
    for (path, alter) in [(same, false), (changed, true)] {
        let mut restored = Store::open(&path.0, pin, options, NO_TIME).unwrap();
        assert_eq!(read(&restored), PageAnswer::Unknown);
        if alter {
            restored.deliver(&g, NO_TIME).unwrap();
        }
        let fresh = committed(
            restored
                .settle_signed_entry(key, pin, digest, &frames, &|| Some(2))
                .unwrap(),
        );
        assert_eq!(
            read(&restored),
            if alter {
                PageAnswer::ReceiptChanged
            } else {
                old_page.clone()
            }
        );
        assert_eq!(fresh.fingerprint == receipt.fingerprint, !alter);
        assert_eq!(fresh.inline_ops[0].new, !alter);
    }
}

#[test]
fn two_claim_pages_are_rebuilt_and_replaced_by_two_receipt_pages() {
    let world = World::build();
    let g = world.get("g1");
    let frames: Vec<_> = (0..1025)
        .map(|i| {
            let mut op = g.op.clone();
            op.intent = IntentId::from_u64(50_000 + i);
            op.parents = [g.id].into_iter().collect();
            frame(&signed(op, "R"))
        })
        .collect();
    let frames = refs(&frames);
    let mut check = Check::new();
    let key = request_key(0, 1);
    let pin = repo("R1");
    let digest = digest_entry(pin, &frames);
    assert_eq!(
        check.settle(key, &frames),
        Settlement::Waiting {
            missing: vec![g.id]
        }
    );
    let good = check.store().table_rows("claim_ops").unwrap();
    assert_eq!(good.len(), 1025);
    assert_eq!(check.store().table_rows("request_chunks").unwrap().len(), 2);
    assert_eq!(
        check
            .store()
            .request_page(key, [0; 32], [0; 32], Section::Claim, 0)
            .unwrap(),
        PageAnswer::RequestConflict
    );
    assert_eq!(
        check
            .store()
            .request_page(key, digest, [0; 32], Section::Claim, 0)
            .unwrap(),
        PageAnswer::Waiting
    );
    check.close();
    edit_store(&check.dir.0, |txn| {
        let mut claims = txn.open_table(CLAIMS).unwrap();
        assert!(claims.remove(good[0].0.as_slice()).unwrap().is_some());
        claims.insert([0xff; 80].as_slice(), &[][..]).unwrap();
    });
    check.open();
    assert_ne!(check.store().table_rows("claim_ops").unwrap(), good);
    check.rebuild();
    assert_eq!(check.store().table_rows("claim_ops").unwrap(), good);
    check.batch(&[&frame(g)], None);
    assert_eq!(committed(check.settle(key, &frames)).op_count, 1025);
    assert!(check.store().table_rows("claim_ops").unwrap().is_empty());
    let pages = check.store().table_rows("request_chunks").unwrap();
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|(key, _)| key[48] == Section::Ops as u8));
}

#[test]
fn claim_replaced_by_rejection_removes_only_its_own_index_rows() {
    let world = World::build();
    let mut check = Check::new();
    prepared(&mut check, &world);
    let x = world.get("t0");
    let bad = text_op(&world, "c0", insert(100, "X"), &[x.id], &[], 49_991);
    let bad_frame = frame(&bad);
    let other = text_op(
        &world,
        "c0",
        insert(0, "P"),
        &[OpId([0xff; 32])],
        &[],
        49_992,
    );
    let other_frame = frame(&other);
    let first = request_key(0, 1);
    assert_eq!(
        check.settle(first, &[&bad_frame]),
        Settlement::Waiting {
            missing: vec![x.id]
        }
    );
    check.settle(request_key(0, 2), &[&bad_frame, &other_frame]);
    check.batch(&[&frame(x)], None);
    super::rules::rejected(
        check.settle(first, &[&bad_frame]),
        "OutOfRange",
        0,
        Some(bad.id),
    );
    assert_eq!(check.store().table_rows("claim_ops").unwrap().len(), 2);
    assert!(
        check
            .store()
            .table_rows("request_chunks")
            .unwrap()
            .iter()
            .all(|(key, _)| !key.starts_with(&first.bytes()))
    );
}

#[test]
fn open_refuses_a_store_without_claim_ops() {
    let mut check = Check::new();
    check.close();
    edit_store(&check.dir.0, |txn| {
        assert!(txn.delete_table(CLAIMS).unwrap());
    });
    assert!(matches!(
        Store::open(&check.dir.0, repo("R1"), check.options, NO_TIME),
        Err(StoreError::StoreCorrupt("claim_ops"))
    ));
}

fn numbered_op(n: u64) -> OpId {
    let mut bytes = [0x21; 32];
    bytes[24..].copy_from_slice(&n.to_be_bytes());
    OpId(bytes)
}
