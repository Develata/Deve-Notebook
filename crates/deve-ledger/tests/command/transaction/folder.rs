//! Cross-check the request-free path against the in-memory ledger and
//! independently tracked local rows, including failed and interrupted jobs.
use super::*;
use deve_ledger::Ledger;
use deve_ledger::store::folder::*;

const ID: Token = [9; 16];

fn header(n: u8) -> Folder {
    Folder {
        attached: true,
        path: b"/notes".to_vec(),
        root: FileId {
            inode: 7,
            birth: None,
        },
        strategy: Strategy::Exchange,
        can_ask: true,
        identity: true,
        author: deve_model::ActorId([2; 32]),
        halt: None,
        answer: Answer::None,
        run: [n; 16],
        next: None,
    }
}

fn local(store: &Store) -> Option<Folder> {
    store
        .reader()
        .folder(|view| view.get::<Folder>(ID))
        .unwrap()
}

fn rows(store: &mut Store, n: u8) -> Result<Outcome<()>> {
    store.write_folder::<Plan<'_>, _>(CLOCK, |_, _, writes| {
        writes.set(ID, &header(n))?;
        Ok(Write::Rows(()))
    })
}

fn job(store: &mut Store, plan: Plan<'_>, n: u8, frame_budget: u64) -> Result<Outcome<()>> {
    store.write_folder(CLOCK, |_, view, writes| {
        assert!(view.exists());
        writes.set(ID, &header(n))?;
        Ok(Write::Entry {
            plan,
            frame_budget,
            value: (),
        })
    })
}

fn plan<'a>(frames: &'a [&'a Signed], count: &'a Cell<usize>) -> Plan<'a> {
    Plan {
        frames,
        count,
        fail: None,
        forge: None,
    }
}

#[test]
fn rows_are_optional_and_never_issue_receipts_or_delivery() {
    let (db, store) = Database::create();
    // The creation fixture has fixed entropy. Rebuild needs a fresh generation.
    let mut store = db.restart(store);
    store.rebuild_derived().unwrap();
    let mut store = db.restart(store);
    assert!(!store.reader().folder(|v| Ok(v.exists())).unwrap());
    let before = tables(&store);
    let result = store
        .write_folder::<Plan<'_>, _>(CLOCK, |_, view, writes| {
            assert_eq!(view.attached()?, None);
            writes.set(ID, &header(9))?;
            Ok(Write::Skip(()))
        })
        .unwrap();
    assert!(matches!(result, Outcome::Done((), None)));
    assert!(!store.reader().folder(|v| Ok(v.exists())).unwrap());
    assert!(matches!(
        rows(&mut store, 1).unwrap(),
        Outcome::Done((), None)
    ));
    let cut = store.test_read().unwrap();
    let at = cut.table_rows("folder").unwrap();
    assert_eq!(at.len(), 1);
    drop(cut);
    rows(&mut store, 2).unwrap();
    assert_ne!(at, store.table_rows("folder").unwrap());
    let store = db.restart(store);
    assert_eq!(local(&store), Some(header(2)));
    assert_eq!(tables(&store), before);
}

#[test]
fn rolls_back_signing_refusal_bad_op_and_wakes() {
    let world = World::build();
    let (db, mut store) = Database::with(Options {
        replica_budget: 1 << 20,
        ..Default::default()
    });
    deliver(&mut store, &world, &["g1", "c0"]);
    rows(&mut store, 1).unwrap();
    let t0 = world.get("t0");
    let wake = text_op(&world, "c0", insert(0, "W"), &[t0.id], &[], 2605);
    let bad = text_op(&world, "c0", insert(99, "late"), &[t0.id], &[], 2606);
    assert_eq!(
        store.deliver(&frame(&wake), CLOCK).unwrap(),
        Response::New(State::Parked)
    );
    let before = tables(&store);
    let count = Cell::new(0);
    let size = frame(t0).len() as u64;
    assert!(matches!(
        job(&mut store, plan(&[t0], &count), 2, size - 1).unwrap(),
        Outcome::NoSpace
    ));
    assert_eq!(count.get(), 0);
    let frames = [t0, &bad];
    let mut refused = plan(&frames, &count);
    refused.fail = Some((1, DeviceSignError::SignRefused));
    assert!(matches!(
        job(&mut store, refused, 2, u64::MAX).unwrap(),
        Outcome::SignerFailed(_)
    ));
    assert_eq!(tables(&store), before);
    assert_eq!(local(&store), Some(header(1)));
    assert!(
        matches!(job(&mut store,plan(&frames,&count),2,u64::MAX).unwrap(),
        Outcome::Rejected(code) if code=="OutOfRange")
    );
    store.test_check_hot().unwrap();
    let mut store = db.restart(store);
    assert_eq!(tables(&store), before);
    assert_eq!(local(&store), Some(header(1)));
    let Outcome::Done((), Some(info)) = job(&mut store, plan(&[t0], &count), 2, size).unwrap()
    else {
        panic!("missing commit")
    };
    assert_eq!(
        info.admissions.iter().map(|a| a.id).collect::<Vec<_>>(),
        [t0.id, wake.id]
    );
    assert!(store.table_rows("requests").unwrap().is_empty());
    assert_eq!(local(&db.restart(store)), Some(header(2)));
}

#[test]
fn same_durability_for_record_and_operation() {
    let w = World::build();
    let op = w.get("t0");
    for (point, published) in [
        (SettlementFault::BeforeCommit, false),
        (SettlementFault::CorruptCommit, false),
        (SettlementFault::PublishedCommit, true),
        (SettlementFault::AfterCommit, true),
    ] {
        let (db, mut store) = Database::create();
        deliver(&mut store, &w, &["g1", "c0"]);
        rows(&mut store, 1).unwrap();
        store.fail_settlement_at(point);
        assert!(job(&mut store, plan(&[op], &Cell::new(0)), 2, u64::MAX).is_err());
        assert!(matches!(store.state(&op.id), Err(StoreError::StoreStopped)));
        drop(store);
        let store = Store::open(&db.0, repo("R1"), Options::default(), CLOCK).unwrap();
        assert_eq!(
            store.state(&op.id).unwrap(),
            published.then_some(State::Admitted),
            "{point:?}"
        );
        assert_eq!(
            local(&store),
            Some(header(if published { 2 } else { 1 })),
            "{point:?}"
        );
        assert_eq!(
            store.table_rows("delivery").unwrap().len(),
            2 + usize::from(published)
        );
    }
}

#[test]
fn ordered_edits_match_the_reference_and_every_table_of_immediate_delivery() {
    let w = World::build();
    // Exercise the sorted writer with an edit small enough for the oracle.
    let (db, mut folder) = Database::with(Options {
        cache_bytes: 128 << 10,
        ..Default::default()
    });
    let (_other, mut direct) = Database::create();
    let mut reference = Ledger::new(repo("R1"), &harness::descriptor(), &[1]).unwrap();
    let mut edits = Vec::new();
    let mut parent = w.id("t0");
    for i in 0..208 {
        let change = if i % 2 == 0 {
            insert(0, "字")
        } else {
            Payload::Delete { pos: 0, len: 1 }
        };
        let op = text_op(&w, "c0", change, &[parent], &[], 4242);
        parent = op.id;
        edits.push(op);
    }
    // Wake both a different intent and a row in the same sorted run.
    // The latter replaces a pending record. Repeat one admitted frame too.
    let wake = text_op(&w, "c0", insert(0, "W"), &[edits[63].id], &[], 4243);
    let same = text_op(&w, "c0", insert(0, "S"), &[edits[95].id], &[], 4242);
    for op in [w.get("g1"), w.get("c0"), w.get("t0"), &wake, &same] {
        let wire = frame(op);
        let expected = reference.deliver(&wire);
        assert_eq!(folder.deliver(&wire, CLOCK).unwrap(), expected);
        assert_eq!(direct.deliver(&wire, CLOCK).unwrap(), expected);
    }
    let mut frames: Vec<_> = edits.iter().collect();
    frames.insert(128, &edits[3]);
    rows(&mut folder, 0).unwrap();
    let count = Cell::new(0);
    let before = tables(&folder);
    let mut refused = plan(&frames, &count);
    refused.fail = Some((110, DeviceSignError::SignRefused));
    assert!(matches!(
        job(&mut folder, refused, 1, u64::MAX).unwrap(),
        Outcome::SignerFailed(_)
    ));
    assert_eq!(tables(&folder), before);
    assert_eq!(local(&folder), Some(header(0)));
    // Both parts exceed the 64-row trigger. The second adds 80 rows to
    // a larger table, exercising the sorted point writes between old IDs.
    let (first, rest) = frames.split_at(129);
    for (part, frames) in [(1, first), (2, rest)] {
        let wires: Vec<_> = frames.iter().map(|op| frame(op)).collect();
        let expected: Vec<_> = wires.iter().map(|wire| reference.deliver(wire)).collect();
        let batch: Vec<_> = wires.iter().map(Vec::as_slice).collect();
        assert_eq!(direct.deliver_batch(&batch, CLOCK).unwrap(), expected);
        let Outcome::Done((), Some(info)) =
            job(&mut folder, plan(frames, &count), part, u64::MAX).unwrap()
        else {
            panic!("missing edit")
        };
        if part == 1 {
            assert_eq!(info.admissions.len(), 130);
            assert_eq!(info.admissions[64].id, wake.id);
            assert_eq!(info.admissions[97].id, same.id);
        } else {
            assert_eq!(info.admissions.len(), rest.len());
        }
    }
    let folder = db.restart(folder);
    assert_eq!(folder.snapshot().unwrap(), reference.snapshot());
    for ((name, got), (_, want)) in tables(&folder).into_iter().zip(tables(&direct)) {
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn reference_ledger_and_local_state_move_together() {
    let w = World::build();
    let (db, mut store) = Database::create();
    let mut reference = Ledger::new(repo("R1"), &harness::descriptor(), &[1]).unwrap();
    for name in ["g1", "c0"] {
        let bytes = frame(w.get(name));
        assert_eq!(
            store.deliver(&bytes, CLOCK).unwrap(),
            reference.deliver(&bytes)
        );
    }
    let mut expected = header(0);
    rows(&mut store, 0).unwrap();
    let mut parents = vec![];
    let mut rng = Rng::new(0x6444b);
    for i in 1..=32u8 {
        let op = text_op(
            &w,
            "c0",
            insert(0, "记"),
            &parents,
            &[w.id("c0")],
            3000 + u64::from(i),
        );
        let frames = [&op];
        let count = Cell::new(0);
        let mut p = plan(&frames, &count);
        let refusal = rng.next().is_multiple_of(4);
        if refusal {
            p.fail = Some((0, DeviceSignError::SignRefused))
        }
        match job(&mut store, p, i, u64::MAX).unwrap() {
            Outcome::Done((), Some(_)) if !refusal => {
                assert_eq!(
                    reference.deliver(&frame(&op)),
                    Response::New(State::Admitted)
                );
                parents = vec![op.id];
                expected = header(i);
            }
            Outcome::SignerFailed(_) if refusal => {}
            other => panic!("{other:?}"),
        }
        if i % 5 == 0 {
            store = db.restart(store)
        }
        if i % 7 == 0 {
            store.rebuild_derived().unwrap()
        }
        assert_eq!(store.snapshot().unwrap(), reference.snapshot());
        assert_eq!(local(&store), Some(expected.clone()));
    }
}

fn node() -> deve_model::NodeId {
    deve_model::NodeId::from_u64(20)
}
fn directory() -> Record {
    Record {
        at: Place {
            parent: deve_model::NodeId::ROOT,
            name: "d".into(),
        },
        chosen_for: None,
        file: header(1).root,
        gone: false,
        missing: None,
        present: None,
        trashed: None,
        answer: Answer::None,
        doc: None,
    }
}
#[test]
fn reading_a_bad_record_does_not_stop_edits() {
    let (db, mut store) = Database::create();
    let w = World::build();
    deliver(&mut store, &w, &["g1", "c0"]);
    rows(&mut store, 1).unwrap();
    let key = [ID.as_slice(), &node().0].concat();
    store
        .test_edit_raw_row("folder_files", &key, Some(&[1]))
        .unwrap();
    assert!(
        store
            .reader()
            .folder(|v| v.get::<Record>((ID, node())))
            .is_err()
    );
    assert_eq!(store.state(&w.id("c0")).unwrap(), Some(State::Admitted));
    deliver(&mut store, &w, &["t0"]);
    let ops = store.table_rows("ops").unwrap();
    store.close().unwrap();
    Store::recover_derived(&db.0, repo("R1"), Options::default()).unwrap();
    let store = Store::open(&db.0, repo("R1"), Options::default(), CLOCK).unwrap();
    assert_eq!(store.table_rows("ops").unwrap(), ops);
}

#[test]
fn a_folder_cannot_be_removed_without_its_records() {
    let (_db, mut store) = Database::create();
    rows(&mut store, 1).unwrap();
    store
        .write_folder::<Plan<'_>, _>(CLOCK, |_, _, changes| {
            changes.set((ID, node()), &directory())?;
            Ok(Write::Rows(()))
        })
        .unwrap();
    let orphan = store.write_folder::<Plan<'_>, _>(CLOCK, |_, _, changes| {
        changes.remove::<Folder>(ID);
        Ok(Write::Rows(()))
    });
    assert!(matches!(orphan, Err(StoreError::FolderRefused(_))));
    assert_eq!(local(&store), Some(header(1)));
    store.test_audit_primary().unwrap();
}

#[test]
fn counting_kept_only_reads_lengths() {
    let (_db, mut store) = Database::create();
    let kept = Kept(vec![10; 32768]);
    let key = (node(), Fingerprint::of(&kept.0).hash);
    store
        .write_folder::<Plan<'_>, _>(CLOCK, |_, _, changes| {
            changes.set(ID, &header(1))?;
            changes.set(key, &kept)?;
            Ok(Write::Rows(()))
        })
        .unwrap();
    let values = store.table_rows("folder_kept").unwrap();
    assert_eq!(values[0].1.len(), 5);
    let raw = store.table_rows("folder_kept_bytes").unwrap();
    assert_eq!(raw[0].0, values[0].0);
    assert_eq!(&raw[0].1[5..], kept.0);
    // Even a bad payload must be invisible to the quota read, but
    // never to a full audit.
    store
        .test_edit_raw_row("folder_kept_bytes", &raw[0].0, Some(&[1]))
        .unwrap();
    assert_eq!(
        store.reader().folder(View::kept).unwrap(),
        [(key.0, key.1, 32768)]
    );
    assert!(store.test_audit_primary().is_err());
    assert_eq!(local(&store), Some(header(1)));
}

fn every_table(store: &mut Store) {
    let doc = node();
    let text = Fingerprint::of(b"x");
    let version = Version {
        heads: Frontier::root(),
        text,
    };
    let history = History {
        witness: None,
        visits: vec![Visit {
            version: version.clone(),
            save: true,
        }],
    };
    store
        .write_folder::<Plan<'_>, _>(CLOCK, |_, _, rows| {
            rows.set(ID, &header(1))?;
            rows.set((ID, doc), &directory())?;
            rows.set((ID, doc), &Publish::RemoveDir)?;
            rows.set(
                (ID, [7; 16]),
                &Old {
                    doc,
                    history,
                    expected: text,
                    also: None,
                    since: None,
                },
            )?;
            rows.set(
                BranchId([5; 16]),
                &Candidate {
                    doc,
                    base: Frontier::root(),
                    version,
                    reason: Reason::Conflict,
                    time: None,
                },
            )?;
            rows.set(
                (doc, 1),
                &Mark {
                    kind: Kind::TakenBack,
                    intent: None,
                    heads: Frontier::root(),
                    range: 0..0,
                },
            )?;
            rows.set((doc, text.hash), &Kept(b"x".to_vec()))?;
            Ok(Write::Rows(()))
        })
        .unwrap();
}

#[test]
fn all_local_table_failures_leave_primary_edits_and_recovery_available() {
    let w = World::build();
    for name in [
        "folder",
        "folder_files",
        "folder_publish",
        "folder_old",
        "folder_candidates",
        "folder_marks",
        "folder_kept",
        "folder_kept_bytes",
    ] {
        for damage in ["short", "version", "missing"] {
            let (db, mut store) = Database::create();
            deliver(&mut store, &w, &["g1", "c0"]);
            every_table(&mut store);
            // The creation fixture supplies fixed entropy. Rebuilding
            // requires a new delivery generation.
            let mut store = db.restart(store);
            store.test_audit_primary().unwrap();
            let (key, mut value) = store.table_rows(name).unwrap().pop().unwrap();
            if damage == "missing" {
                store.test_drop_folder_table(name).unwrap();
            } else {
                if damage == "version" {
                    value[0] = 2
                } else {
                    value.pop();
                }
                store.test_edit_raw_row(name, &key, Some(&value)).unwrap();
            }
            let error = store.test_audit_primary().unwrap_err();
            assert!(
                match damage {
                    "version" => matches!(error, StoreError::FolderVersionUnsupported(2)),
                    _ => matches!(error, StoreError::FolderCorrupt(_)),
                },
                "{name}/{damage}: {error}"
            );
            let attempt = store.write_folder::<Plan<'_>, _>(CLOCK, |_, view, _| {
                view.attached()?;
                Ok(Write::Skip(()))
            });
            if name == "folder" || damage == "missing" {
                assert!(attempt.unwrap_err().is_folder_error())
            }
            assert_eq!(store.state(&w.id("c0")).unwrap(), Some(State::Admitted));
            deliver(&mut store, &w, &["t0"]);
            let before = store.table_rows("ops").unwrap();
            store.rebuild_derived().unwrap();
            assert_eq!(store.table_rows("ops").unwrap(), before);
            let store = db.restart(store);
            assert_eq!(store.state(&w.id("t0")).unwrap(), Some(State::Admitted));
            store.close().unwrap();
            Store::recover_derived(&db.0, repo("R1"), Options::default()).unwrap();
            let store = Store::open(&db.0, repo("R1"), Options::default(), CLOCK).unwrap();
            assert_eq!(store.state(&w.id("t0")).unwrap(), Some(State::Admitted));
            assert_eq!(store.table_rows("ops").unwrap(), before, "{name}/{damage}");
            assert!(store.test_audit_primary().unwrap_err().is_folder_error());
        }
    }
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(10))]
    #[test]
    fn only_consistent_jobs_commit(batches in proptest::collection::vec(proptest::collection::vec(0u8..12,1..7),1..13)){
        let (_db,mut store)=Database::create();
        rows(&mut store,1).unwrap();
        let kept=Kept(vec![255]);
        let key=(node(),Fingerprint::of(&kept.0).hash);
        for batch in batches{
            let result=store.write_folder::<Plan<'_>,_>(CLOCK,|_,_,writes|{
                for op in batch{
                    let id=if op<6{ID}else{[8;16]};
                    match op%6{
                        0=>writes.remove::<Folder>(id),
                        1=>writes.set(id,&header(4))?,
                        2=>writes.set((id,node()),&directory())?,
                        3=>writes.remove::<Record>((id,node())),
                        4=>writes.set(key,&kept)?,
                        _=>writes.remove::<Kept>(key),
                    }
                }
                Ok(Write::Rows(()))
            });
            if let Err(e)=result{proptest::prop_assert!(e.is_folder_error());}
            store.test_audit_primary().unwrap();
        }
    }
}

#[test]
fn orphaned_entry_cannot_touch_the_signer_or_the_resident_replicas() {
    let w = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &w, &["g1", "c0"]);
    rows(&mut store, 1).unwrap();
    let count = Cell::new(0);
    let frames = [w.get("t0")];
    let before = tables(&store);
    let entry = store.write_folder(CLOCK, |_, _, changes| {
        changes.set(([6; 16], node()), &directory())?;
        Ok(Write::Entry {
            plan: plan(&frames, &count),
            frame_budget: u64::MAX,
            value: (),
        })
    });
    assert!(matches!(entry, Err(StoreError::FolderRefused(_))));
    assert_eq!(count.get(), 0);
    assert_eq!(tables(&store), before);
    store.test_check_hot().unwrap();
    deliver(&mut store, &w, &["t0"]);
}

#[test]
fn raw_forget_retains_neighbours_and_global_evidence() {
    let (db, mut store) = Database::create();
    every_table(&mut store);
    for other in [[8; 16], [10; 16], [255; 16]] {
        let mut row = header(4);
        row.attached = false;
        store
            .write_folder::<Plan<'_>, _>(CLOCK, |_, _, changes| {
                changes.set(other, &row)?;
                changes.set((other, node()), &directory())?;
                Ok(Write::Rows(()))
            })
            .unwrap();
        store
            .test_edit_raw_row(
                "folder_files",
                &[other.as_slice(), &[8]].concat(),
                Some(&[2]),
            )
            .unwrap();
        store
            .forget_folder(other, |keys| {
                assert!(keys.present);
                (true, ())
            })
            .unwrap();
        assert_eq!(local(&store), Some(header(1)));
        store.test_audit_primary().unwrap();
    }
    let kept = store.table_rows("folder_kept_bytes").unwrap();
    store
        .write_folder::<Plan<'_>, _>(CLOCK, |_, _, changes| {
            let mut row = header(2);
            row.attached = false;
            changes.set(ID, &row)?;
            Ok(Write::Rows(()))
        })
        .unwrap();
    store.test_drop_folder_table("folder_files").unwrap();
    store
        .forget_folder(ID, |keys| {
            assert!(keys.incomplete && keys.present);
            assert_eq!(keys.publishes, [node().0]);
            assert_eq!(keys.old, [[7u8; 16]]);
            (true, ())
        })
        .unwrap();
    let store = db.restart(store);
    assert!(local(&store).is_none());
    store.test_audit_primary().unwrap();
    assert_eq!(store.table_rows("folder_kept_bytes").unwrap(), kept);
    for global in ["folder_candidates", "folder_marks"] {
        assert_eq!(store.table_rows(global).unwrap().len(), 1)
    }
}

#[test]
fn every_readable_active_id_is_protected_on_a_bad_cut() {
    for missing in [false, true] {
        let (_db, mut store) = Database::create();
        rows(&mut store, 1).unwrap();
        let mut expected = vec![ID];
        if missing {
            store.test_drop_folder_table("folder_old").unwrap();
        } else {
            let second = [10; 16];
            let bytes = store.table_rows("folder").unwrap().pop().unwrap().1;
            store
                .test_edit_raw_row("folder", &second, Some(&bytes))
                .unwrap();
            expected.push(second);
        }
        let mut active = Vec::new();
        let result = store.reader().active_folders(|id| active.push(id));
        assert!(matches!(result, Err(StoreError::FolderCorrupt(_))));
        assert_eq!(active, expected);
    }
}

#[test]
fn redb_table_type_failures_still_stop_the_writer() {
    let (_db, mut store) = Database::create();
    rows(&mut store, 1).unwrap();
    store.test_retype_table("folder_files").unwrap();
    let error = store.reader().folder(View::attached).unwrap_err();
    assert_eq!(error.class(), ErrorClass::Corrupt);
    assert!(matches!(
        store.state(&OpId([0; 32])),
        Err(StoreError::StoreStopped)
    ));
}

#[test]
fn bad_local_arguments_do_not_diagnose_a_damaged_store() {
    let (_db, mut store) = Database::create();
    let mistake = |result: Result<Outcome<()>>| {
        let error = result.unwrap_err();
        assert!(error.is_folder_error());
        assert!(error.to_string().starts_with("FolderRefused"), "{error}");
    };
    mistake(store.write_folder::<Plan<'_>, _>(CLOCK, |_, _, pending| {
        pending.remove::<Record>((ID, node()));
        Ok(Write::Rows(()))
    }));
    assert!(!store.reader().folder(|v| Ok(v.exists())).unwrap());
    rows(&mut store, 1).unwrap();
    mistake(store.write_folder::<Plan<'_>, _>(CLOCK, |_, _, pending| {
        let mut rec = directory();
        rec.at.name = ".hidden".into();
        pending.set((ID, node()), &rec)?;
        Ok(Write::Rows(()))
    }));
    mistake(store.write_folder::<Plan<'_>, _>(CLOCK, |_, _, pending| {
        pending.set([2; 16], &header(2))?;
        Ok(Write::Rows(()))
    }));
    assert_eq!(local(&store), Some(header(1)));
    store.test_audit_primary().unwrap();
    let w = World::build();
    deliver(&mut store, &w, &["g1", "c0", "t0"]);
}

#[test]
fn one_job_inserts_and_removes_across_the_entire_table_set() {
    let w = World::build();
    let (db, mut store) = Database::create();
    deliver(&mut store, &w, &["g1", "c0"]);
    every_table(&mut store);
    let a = w.get("t0");
    let b = text_op(&w, "c0", insert(0, "second"), &[a.id], &[], 7319);
    let frames = [a, &b];
    let count = Cell::new(0);
    let tables = [
        "folder",
        "folder_files",
        "folder_publish",
        "folder_old",
        "folder_candidates",
        "folder_marks",
        "folder_kept",
        "folder_kept_bytes",
    ];
    for name in tables {
        assert_eq!(store.table_rows(name).unwrap().len(), 1, "{name}");
    }
    let result = store
        .write_folder(CLOCK, |_, _, changes| {
            changes.set(ID, &header(2))?;
            changes.remove::<Publish>((ID, node()));
            changes.remove::<Record>((ID, node()));
            changes.remove::<Old>((ID, [7; 16]));
            changes.remove::<Candidate>(BranchId([5; 16]));
            changes.remove::<Mark>((node(), 1));
            changes.remove::<Kept>((node(), Fingerprint::of(b"x").hash));
            Ok(Write::Entry {
                plan: plan(&frames, &count),
                frame_budget: u64::MAX,
                value: (),
            })
        })
        .unwrap();
    let Outcome::Done((), Some(commit)) = result else {
        panic!("{result:?}")
    };
    assert_eq!(count.get(), 2);
    assert_eq!(
        commit
            .admissions
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        [a.id, b.id]
    );
    let store = db.restart(store);
    for op in frames {
        assert_eq!(store.state(&op.id).unwrap(), Some(State::Admitted));
    }
    assert_eq!(local(&store), Some(header(2)));
    for &name in &tables[1..] {
        assert_eq!(store.table_rows(name).unwrap().len(), 0, "{name}");
    }
    store.test_audit_primary().unwrap();
}
#[test]
fn an_empty_or_premature_entry_is_a_local_refusal() {
    let (_db, mut store) = Database::create();
    let w = World::build();
    let count = Cell::new(0);
    rows(&mut store, 1).unwrap();
    let early = job(&mut store, plan(&[w.get("c0")], &count), 2, u64::MAX);
    assert!(
        matches!(early, Err(ref e) if e.is_folder_error()),
        "{early:?}"
    );
    deliver(&mut store, &w, &["g1"]);
    let empty = job(&mut store, plan(&[], &count), 2, u64::MAX);
    assert!(
        matches!(empty, Err(ref e) if e.is_folder_error()),
        "{empty:?}"
    );
    assert_eq!(count.get(), 0);
    assert_eq!(local(&store), Some(header(1)));
    store.test_audit_primary().unwrap();
}
