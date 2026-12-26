use super::*;
use codec::{Candidate, SigningReason};

#[test]
fn signer_failure_is_retryable() {
    struct Failing(DeviceSignError);
    impl DeviceSigner for Failing {
        fn public_key(&self) -> SignerKey {
            key("K")
        }
        fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
            assert_eq!(deve_ledger::decode_body(body).unwrap().op.signer, key("K"));
            Err(self.0)
        }
    }
    let db = Db::host();
    let mut e = db.engine();
    let r = create("retry");
    let sub = e.subscribe(MAIN, Scope::Tree).unwrap();
    for error in [
        DeviceSignError::DeviceKeyUnavailable,
        DeviceSignError::SignRefused,
    ] {
        e.test_set_signer(Box::new(Failing(error)));
        assert_eq!(
            run(&mut e, req("K", 1), &r),
            CommandSettlement::SignerFailed(error)
        );
        absent(&e, req("K", 1), &r);
        assert!(sub.try_recv().is_err());
    }
    let mut e = db.reopen(e);
    absent(&e, req("K", 1), &r);
    let ok = committed(&mut e, 1, &r);
    persisted(&db.reopen(e), &ok);
}

#[test]
fn session_checks() {
    let db = Db::host();
    let mut e = db.engine();
    let r = create("one");
    let request::RequestForm::Command(c) = r.clone().form else {
        unreachable!()
    };
    let bad = RequestV1::command(r.repo, actor("E"), c.into_command()).unwrap();
    assert_eq!(
        run(&mut e, req("D2", 1), &r),
        CommandSettlement::Unrecorded(Code::CommandNeedsHostSession)
    );
    assert_eq!(
        run(&mut e, req("K", 2), &bad),
        CommandSettlement::Unrecorded(Code::AuthorNotBound)
    );
    assert_eq!(signatures(), 0);
    let mut e = db.reopen(e);
    absent(&e, req("D2", 1), &r);
    absent(&e, req("K", 2), &bad);
    let ok = committed(&mut e, 1, &r);
    assert_eq!(signatures(), 1);
    // A matching host receipt under the same ID cannot cross namespaces.
    assert_eq!(
        run(&mut e, req("D2", 1), &r),
        CommandSettlement::Unrecorded(Code::CommandNeedsHostSession)
    );
    assert_eq!(signatures(), 1);
    let e = db.reopen(e);
    persisted(&e, &ok);
    absent(&e, req("D2", 1), &r);
    // D1 for two persons, then for one beside an external editor (D121).
    for (name, bound) in [("NB1", false), ("DA1", true)] {
        let v = &vectors()["commands"][name];
        let db = Db::vector(v["store"].as_str().unwrap());
        let mut e = db.engine();
        e.test_set_signer(Box::new(Signer("D1")));
        let raw = unhex(v["request"].as_str().unwrap());
        let r = RequestV1::decode_command(&raw).unwrap();
        assert_eq!(r.digest(), unhex_array(v["digest"].as_str().unwrap()));
        let got = run(&mut e, req("D1", 1), &r);
        if bound {
            let receipt = receipt(got);
            assert_eq!(receipt.state, ReceiptState::Committed);
            let made = op(&e, receipt.inline_ops[0].id);
            assert_eq!((made.signer, made.author), (key("D1"), actor("P")));
            assert_eq!(made.grant, Some(id(&fixture("g1"))));
            assert_eq!(signatures(), 2);
        } else {
            assert_eq!(got, CommandSettlement::Unrecorded(Code::AuthorNotBound));
            assert_eq!(signatures(), 1);
            absent(&db.reopen(e), req("D1", 1), &r);
        }
    }
}

#[test]
fn grant_selection_least_not_dominated() {
    let first = fixture("gH");
    let old = id(&first);
    let later = (1..100)
        .map(|n| signed(&grant(n, 0, [old].into()), "R"))
        .find(|f| id(f) > old)
        .unwrap();
    let sibling = (100..200)
        .map(|n| signed(&grant(n, 0, [world().id("g1")].into()), "R"))
        .find(|f| id(f) > old)
        .unwrap();
    let chosen = id(&later).min(id(&sibling));
    let db = Db::new(&[fixture("g1"), first, later, sibling]);
    let mut e = db.engine();
    let r = committed(&mut e, 1, &create("grant"));
    e.close().unwrap();
    let s = db.open();
    let id = r.inline_ops[0].id;
    let op = s.op(&id).unwrap().unwrap();
    assert_eq!(op.grant, Some(chosen));
    assert_eq!(op.auth_deps, [chosen].into());
    assert_eq!(op.signer, key("K"));
    deve_ledger::verify_op(
        &s.kept_body(&id).unwrap().unwrap(),
        &key("K"),
        &s.kept_signature(&id).unwrap().unwrap(),
    )
    .unwrap();
}

fn leased() -> Vec<u8> {
    signed(&grant(17, 10, Frontier::root()), "R")
}

#[test]
fn lease_deadline_after_restart() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let db = Db::new(&[leased()]);
    let mut e = db.engine();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    e.test_set_clock(Box::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
        Some(9999)
    }));
    let ok = committed(&mut e, 1, &create("before"));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    let mut e = db.reopen(e);
    persisted(&e, &ok);
    assert_eq!(
        e.test_reader()
            .at_cut(|cut| cut.received(ok.inline_ops[0].id))
            .unwrap(),
        Some(9999)
    );
    e.test_set_clock(Box::new(|| Some(10000)));
    let signed = signatures();
    let expired = receipt(run(&mut e, req("K", 2), &create("after")));
    assert_eq!(signatures(), signed);
    rejected(
        &expired,
        Code::SigningRefusedLeaseExpired,
        Detail::SigningRefused {
            reason: SigningReason::LeaseExpired,
            candidates: vec![Candidate {
                grant: id(&leased()),
                expires_at: Some(10),
                revocations: vec![],
            }],
        },
    );
    persisted(&db.reopen(e), &expired);
}

#[test]
fn leased_op_delivered_after_deadline() {
    let db = Db::new(&[leased()]);
    let mut e = db.engine();
    e.test_set_clock(Box::new(|| Some(9000)));
    let op = committed(&mut e, 1, &create("delayed")).inline_ops[0].id;
    e.close().unwrap();
    let s = db.open();
    let frame = encode_frame(
        &s.kept_body(&op).unwrap().unwrap(),
        &s.kept_signature(&op).unwrap().unwrap(),
    );
    let peer = Db::new(&[leased()]);
    let mut e = peer.engine();
    let slice = e
        .deliver_product_slice(&[&frame], DeliverySliceLimits::default(), &|| Some(12000))
        .unwrap();
    assert_eq!(slice.responses, [Response::New(State::Admitted)]);
    let e = peer.reopen(e);
    assert_eq!(
        e.test_reader().at_cut(|cut| cut.received(op)).unwrap(),
        Some(12000)
    );
    assert_eq!(
        e.test_reader()
            .at_cut(|cut| cut.heads(Target::Tree, MAIN))
            .unwrap(),
        [op].into()
    );
}

#[test]
fn clock_unavailable_unrecorded() {
    let db = Db::new(&[leased()]);
    let mut e = db.engine();
    e.test_set_clock(Box::new(|| None));
    let r = create("time");
    assert_eq!(
        run(&mut e, req("K", 1), &r),
        CommandSettlement::Unrecorded(Code::ClockUnavailable)
    );
    assert_eq!(signatures(), 0);
    let mut e = db.reopen(e);
    absent(&e, req("K", 1), &r);
    let ok = committed(&mut e, 1, &r);
    e.test_set_clock(Box::new(|| None));
    let conflict = receipt(run(&mut e, req("K", 2), &r));
    assert_eq!(signatures(), 1);
    assert!(matches!(&conflict.state,ReceiptState::Rejected {code,..} if code=="NameExists"));
    let g = signed(&grant(18, 0, [id(&leased())].into()), "R");
    assert_eq!(deliver(&mut e, &g), Response::New(State::Admitted));
    let no_clock = committed(&mut e, 3, &create("permanent"));
    let e = db.reopen(e);
    for r in [ok, conflict, no_clock] {
        persisted(&e, &r);
    }
}

#[test]
fn receipt_after_revocation() {
    let db = Db::host();
    let mut e = db.engine();
    let r = create("original");
    let first = committed(&mut e, 1, &r);
    let rv = signed(&revoke(id(&fixture("gH"))), "R");
    assert_eq!(deliver(&mut e, &rv), Response::New(State::Admitted));
    let mut e = db.reopen(e);
    persisted(&e, &first);
    assert_eq!(committed(&mut e, 1, &r), first);
    let second = create("different");
    assert_eq!(
        run(&mut e, req("K", 2), &second),
        CommandSettlement::Unrecorded(Code::AuthorNotBound)
    );
    absent(&db.reopen(e), req("K", 2), &second);
}

#[test]
fn parked_revocation_does_not_revoke() {
    let db = Db::host();
    let mut e = db.engine();
    let mut rv = revoke(id(&fixture("gH")));
    rv.auth_deps = [OpId::from_u64(808)].into();
    let rv = signed(&rv, "R");
    assert_eq!(deliver(&mut e, &rv), Response::New(State::Parked));
    let mut e = db.reopen(e);
    let ok = committed(&mut e, 1, &create("parked"));
    e.close().unwrap();
    let s = db.open();
    assert_eq!(s.state(&id(&rv)).unwrap(), Some(State::Parked));
    assert_eq!(
        s.op(&ok.inline_ops[0].id).unwrap().unwrap().grant,
        Some(id(&fixture("gH")))
    );
}

#[test]
fn refusal_order_and_scope() {
    let a = leased();
    let mut other = grant(202, 0, Frontier::root());
    let Payload::Grant(g) = &mut other.payload else {
        unreachable!()
    };
    g.caps = Caps(Caps::TEXT);
    let b = signed(&other, "R");
    let mut scoped = grant(203, 0, Frontier::root());
    let Payload::Grant(g) = &mut scoped.payload else {
        unreachable!()
    };
    g.main = false;
    g.proposals = ProposalScope::List(vec![support::branch("B")]);
    let db = Db::new(&[b, signed(&scoped, "R")]);
    let mut e = db.engine();
    let none = receipt(run(&mut e, req("K", 1), &create("blocked")));
    rejected(
        &none,
        Code::SigningRefusedNoGrant,
        Detail::SigningRefused {
            reason: SigningReason::NoGrant,
            candidates: vec![],
        },
    );
    let rv = signed(&revoke(id(&a)), "R");
    let expired = signed(&grant(204, 9, Frontier::root()), "R");
    for f in [&a, &rv, &expired] {
        assert_eq!(deliver(&mut e, f), Response::New(State::Admitted));
    }
    e.test_set_clock(Box::new(|| None));
    assert_eq!(
        run(&mut e, req("K", 2), &create("blocked")),
        CommandSettlement::Unrecorded(Code::ClockUnavailable)
    );
    e.test_set_clock(Box::new(|| Some(11000)));
    let denied = receipt(run(&mut e, req("K", 2), &create("blocked")));
    let mut candidates = vec![
        Candidate {
            grant: id(&a),
            expires_at: Some(10),
            revocations: vec![id(&rv)],
        },
        Candidate {
            grant: id(&expired),
            expires_at: Some(9),
            revocations: vec![],
        },
    ];
    candidates.sort_by_key(|c| c.grant);
    rejected(
        &denied,
        Code::SigningRefusedRevoked,
        Detail::SigningRefused {
            reason: SigningReason::Revoked,
            candidates,
        },
    );
    let e = db.reopen(e);
    persisted(&e, &denied);
    persisted(&e, &none);
}
