use super::*;
use deve_ledger::store::{SettlementFault, StoreError};

fn interrupt(e: &mut Engine, r: &RequestV1<'_>, fault: SettlementFault) {
    let session = e.open_session(key("K")).unwrap();
    e.fail_settlement_at(fault);
    assert!(
        matches!(e.command(&session, [1;16], r), Err(CommandError::Store(StoreError::InjectedSettlementFault(f))) if f == fault)
    );
}

#[test]
fn resend_after_commit_before_reply() {
    let db = Db::host();
    let mut e = db.engine();
    let r = create("stop");
    interrupt(&mut e, &r, SettlementFault::AfterCommit);
    let mut e = db.reopen(e);
    let RequestStatus::Receipt(original) = e.request_status(req("K", 1), r.digest()).unwrap()
    else {
        panic!("missing receipt")
    };
    let stream = e.subscribe(MAIN, Scope::Tree).unwrap();
    let tip = e.test_reader().live_tip(&[]).unwrap();
    let signed = signatures();
    assert_eq!(committed(&mut e, 1, &r), original);
    assert_eq!(e.test_reader().live_tip(&[]).unwrap(), tip);
    assert!(stream.try_recv().is_err());
    assert_eq!(signatures(), signed);
    let mut e = db.reopen(e);
    assert_eq!(
        root_named(&mut e, "stop"),
        [deve_core::Node {
            id: NodeId(original.inline_ops[0].id.0),
            kind: NodeKind::Doc,
            name: "stop".into(),
            parent: NodeId::ROOT,
        }]
    );
    e.close().unwrap();
    assert_eq!(db.open().ops().unwrap().len(), 6);
}

#[test]
fn request_id_conflict() {
    let db = Db::host();
    let mut e = db.engine();
    let r = create("one");
    let first = committed(&mut e, 1, &r);
    let other = request(Command::DocCreate {
        parent: NodeId(world().id("c0").0),
        base: base(6),
        name: "one",
    });
    for changed in [create("two"), other] {
        assert_eq!(
            run(&mut e, req("K", 1), &changed),
            CommandSettlement::Settled {
                settlement: Settlement::RequestConflict,
                commit: None
            }
        );
    }
    let mut e = db.reopen(e);
    persisted(&e, &first);
    assert_eq!(
        root_named(&mut e, "one"),
        [deve_core::Node {
            id: NodeId(first.inline_ops[0].id.0),
            kind: NodeKind::Doc,
            name: "one".into(),
            parent: NodeId::ROOT,
        }]
    );
    assert!(root_named(&mut e, "two").is_empty());
    e.close().unwrap();
    assert_eq!(db.open().ops().unwrap().len(), 6);
}

#[test]
fn refused_resend_after_reopen() {
    let db = Db::host();
    let mut e = db.engine();
    let r = create("a.md");
    let first = receipt(run(&mut e, req("K", 1), &r));
    assert!(matches!(&first.state, ReceiptState::Rejected {code, ..} if code == "NameExists"));
    let mut e = db.reopen(e);
    persisted(&e, &first);
    e.test_set_signer(Box::new(Signer("D2")));
    assert_eq!(receipt(run(&mut e, req("K", 1), &r)), first);
    e.close().unwrap();
    assert_eq!(db.open().ops().unwrap().len(), 5);
}

#[test]
fn failed_entry_with_revocation_then_command_signs() {
    let db = Db::host();
    let mut e = db.engine();
    let revoked = signed(&revoke(id(&fixture("gH"))), "R");
    let stream = e.subscribe(MAIN, Scope::Tree).unwrap();
    let Settlement::Receipt(bad) = entry(&mut e, req("K", 4), &[&revoked, b"bad"]) else {
        panic!("entry")
    };
    assert!(matches!(&bad.state,ReceiptState::Rejected { failing:Some(f),.. } if f.index==1));
    assert!(stream.try_recv().is_err());
    let ok = committed(&mut e, 1, &create("after"));
    let event = stream.try_recv().unwrap();
    assert_eq!(event.admissions.len(), 1);
    assert_eq!(event.admissions[0].id, ok.inline_ops[0].id);
    let e = db.reopen(e);
    persisted(&e, &ok);
    persisted(&e, &bad);
    e.close().unwrap();
    assert_eq!(db.open().state(&id(&revoked)).unwrap(), None);
}

#[test]
fn commit_failure_publishes_no_event() {
    let db = Db::host();
    let mut e = db.engine();
    let stream = e.subscribe(MAIN, Scope::Tree).unwrap();
    let r = create("before");
    interrupt(&mut e, &r, SettlementFault::BeforeCommit);
    assert_eq!(
        stream.try_recv().unwrap_err(),
        std::sync::mpsc::TryRecvError::Empty
    );
    let e = db.reopen(e);
    absent(&e, req("K", 1), &r);
    e.close().unwrap();
    assert_eq!(db.open().ops().unwrap().len(), 5);
}
