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
