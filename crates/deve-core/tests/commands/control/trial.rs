use super::*;
use deve_core::{Node, TextChange, TreeChange, ViewChanges, ViewDelta};
use std::sync::{Arc, Mutex};

#[test]
fn second_signature_rolls_back_tree_and_text() {
    struct Fail(Arc<Mutex<Vec<OpId>>>);
    impl DeviceSigner for Fail {
        fn public_key(&self) -> SignerKey {
            key("K")
        }
        fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
            let mut seen = self.0.lock().unwrap();
            seen.push(op_id(body));
            if seen.len() == 2 {
                Err(DeviceSignError::SignRefused)
            } else {
                Ok(sign_op(&seed("K"), body))
            }
        }
    }
    let db = Db::host();
    let mut e = db.engine();
    let (d, p) = multi::created(&mut e);
    let r = undo(at(110, [p]), 100);
    let before = (tree(&mut e, MAIN), read(&mut e, MAIN, d));
    let tip = e.test_reader().live_tip(&[]).unwrap();
    let stream = e.subscribe(MAIN, Scope::Document(d)).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    e.test_set_signer(Box::new(Fail(seen.clone())));
    let k = req("K", 3);
    assert_eq!(
        run(&mut e, k, &r),
        CommandSettlement::SignerFailed(DeviceSignError::SignRefused)
    );
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2);
    assert!(stream.try_recv().is_err());
    assert_eq!(e.test_reader().live_tip(&[]).unwrap(), tip);
    assert_eq!((tree(&mut e, MAIN), read(&mut e, MAIN, d)), before);
    absent(&e, k, &r);
    let mut e = db.reopen(e);
    absent(&e, k, &r);
    for &id in &seen {
        assert_eq!(e.test_reader().at_cut(|c| c.header(id)).unwrap(), None);
    }
    assert_eq!((tree(&mut e, MAIN), read(&mut e, MAIN, d)), before);
    let got = apply(
        &mut e,
        3,
        &r,
        &[(Target::Tree, true), (Target::Doc(d), true)],
    );
    assert_eq!(seen, ids(&got));
    assert!(got.inline_ops.iter().all(|o| o.new));
}

#[test]
fn duplicate_and_resend_after_revocation() {
    let db = Db::host();
    let mut e = db.engine();
    let raw = vector_request("UN1");
    let r = RequestV1::decode_command(&raw).unwrap();
    let got = apply(&mut e, 1, &r, &[(Target::Doc(doc()), true)]);
    let before = e.test_command_reads();
    let stream = e.subscribe(MAIN, Scope::Document(doc())).unwrap();
    let dup = apply(&mut e, 2, &r, &[(Target::Doc(doc()), false)]);
    assert_eq!(ids(&got), ids(&dup));
    assert!(!dup.inline_ops[0].new);
    assert_eq!(e.test_command_reads().previews, before.previews);
    assert!(stream.try_recv().is_err());
    admit(&mut e, &signed(&revoke(id(&fixture("gH"))), "R"));
    let mut e = db.reopen(e);
    let before = signatures();
    assert_eq!(e.open_session(key("K")).unwrap().author(), None);
    assert_eq!(receipt(run(&mut e, req("K", 1), &r)), got);
    assert_eq!(signatures(), before);
    assert_eq!(text(&mut e).text, "");
}

fn warm(db: &Db) -> Engine {
    Engine::new(
        db.open(),
        db.0.path(),
        1 << 22,
        Box::new(Signer("K")),
        Box::new(|| Some(1000)),
    )
    .unwrap()
}

#[test]
fn two_subscribers_match_cold_reads() {
    let db = Db::host();
    let mut e = warm(&db);
    let scope = Scope::Document(doc());
    let a = e.subscribe(MAIN, scope).unwrap();
    let b = e.subscribe(MAIN, scope).unwrap();
    let initial = text(&mut e);
    let mut r = undo(at(61, [world().id("t0")]), 7);
    for n in [1, 2] {
        let reads = e.test_command_reads();
        let got = apply(&mut e, n, &r, &[(Target::Doc(doc()), true)]);
        assert_eq!(
            e.test_command_reads().materializations,
            reads.materializations
        );
        assert_eq!(e.test_command_reads().previews, reads.previews + 1);
        let event = a.try_recv().unwrap();
        assert_eq!(b.try_recv().unwrap(), event);
        assert!(a.try_recv().is_err() && b.try_recv().is_err());
        assert!(!event.reset);
        assert_eq!(event.admissions.len(), 1);
        assert_eq!(event.admissions[0].id, one(&got));
        let (version, page) = read(&mut e, MAIN, doc());
        let cold = e
            .test_reader()
            .text_view(doc(), &version, MAIN)
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(cold.text(), page.text);
        let change = if n == 1 {
            assert!(page.runs.is_empty() && page.text.is_empty());
            TextChange::Delete { pos: 0, len: 2 }
        } else {
            assert_eq!(page, initial);
            assert_eq!(
                cold.visible_runs().collect::<Vec<_>>(),
                [(world().id("t0"), 0, 2)]
            );
            TextChange::Insert {
                pos: 0,
                run: page.runs[0],
                text: page.text,
            }
        };
        assert_eq!(
            event.views,
            [ViewChanges {
                branch: MAIN,
                scope,
                version,
                delta: ViewDelta::Text(vec![change])
            }]
        );
        r = redo(at(62, [one(&got)]), ids(&got));
    }
}

#[test]
fn one_event_for_both_dags() {
    let db = Db::host();
    let mut e = warm(&db);
    let (d, p) = multi::created(&mut e);
    let scopes = [Scope::Tree, Scope::Document(d)];
    let streams = scopes.map(|s| e.subscribe(MAIN, s).unwrap());
    let flags = [(Target::Tree, true), (Target::Doc(d), true)];
    let mut r = undo(at(110, [p]), 100);
    for n in [3, 4] {
        let got = apply(&mut e, n, &r, &flags);
        let event = streams[0].try_recv().unwrap();
        assert_eq!(streams[1].try_recv().unwrap(), event);
        assert!(streams.iter().all(|s| s.try_recv().is_err()));
        assert_eq!(
            event.admissions.iter().map(|a| a.id).collect::<Vec<_>>(),
            ids(&got)
        );
        let [placed, written] = &event.views[..] else {
            panic!()
        };
        for (view, scope) in [(placed, scopes[0]), (written, scopes[1])] {
            assert_eq!((view.branch, view.scope), (MAIN, scope));
        }
        assert_eq!(placed.version, tree(&mut e, MAIN).0);
        assert_eq!(written.version, read(&mut e, MAIN, d).0);
        assert!(!event.reset);
        let node = || Node {
            id: d,
            parent: NodeId::ROOT,
            name: "new".into(),
            kind: NodeKind::Doc,
        };
        let (before, after, change) = if n == 3 {
            (Some(node()), None, TextChange::Delete { pos: 0, len: 1 })
        } else {
            let run = TextRun {
                op: p,
                offset: 0,
                len: 1,
                author: actor("P"),
            };
            let text = "\u{1f980}".into();
            (None, Some(node()), TextChange::Insert { pos: 0, run, text })
        };
        let moved = TreeChange {
            id: d,
            before,
            after,
        };
        assert_eq!(placed.delta, ViewDelta::Tree(vec![moved]));
        assert_eq!(written.delta, ViewDelta::Text(vec![change]));
        r = redo(
            at(111, ids(&got).into_iter().collect::<Frontier>()),
            ids(&got),
        );
    }
}

#[test]
fn woken_neighbor_is_only_in_events() {
    let r = undo(at(61, [world().id("t0")]), 7);
    let prepare = |e: &mut Engine| {
        apply(
            e,
            1,
            &undo(at(60, [world().id("t0")]), 7),
            &[(Target::Doc(doc()), true)],
        );
    };
    let expected = {
        let db = Db::host();
        let mut e = db.engine();
        prepare(&mut e);
        one(&apply(&mut e, 2, &r, &[(Target::Doc(doc()), false)]))
    };
    let db = Db::host();
    let mut e = warm(&db);
    prepare(&mut e);
    let mut peer = world().get("tX").op.clone();
    peer.parents = [expected].into();
    let frame = signed(&peer, "D1");
    let child = id(&frame);
    assert_eq!(deliver(&mut e, &frame), Response::New(State::Parked));
    let scope = Scope::Document(doc());
    let stream = e.subscribe(MAIN, scope).unwrap();
    assert_eq!(text(&mut e).text, "");
    let got = apply(&mut e, 2, &r, &[(Target::Doc(doc()), false)]);
    assert_eq!(one(&got), expected);
    let ev = stream.try_recv().unwrap();
    assert_eq!(
        ev.admissions.iter().map(|a| a.id).collect::<Vec<_>>(),
        [expected, child]
    );
    let (version, page) = read(&mut e, MAIN, doc());
    assert!(version.contains(&child));
    assert_eq!(page.text, "X");
    let run = TextRun {
        op: child,
        offset: 0,
        len: 1,
        author: actor("P"),
    };
    assert_eq!(page.runs, [run]);
    assert_eq!(
        ev.views,
        [ViewChanges {
            branch: MAIN,
            scope,
            version,
            delta: ViewDelta::Text(vec![TextChange::Insert {
                pos: 0,
                run,
                text: "X".into()
            }])
        }]
    );
    let mut e = db.reopen(e);
    persisted(&e, &got);
    assert_eq!(text(&mut e), page);
}

#[test]
fn capacity_is_a_signed_trial_refusal() {
    let db = Db(tempfile::tempdir().unwrap());
    let mut options = Options::default();
    options.limits.events = 2;
    let mut store = Store::create(
        db.0.path(),
        &Descriptor {
            root_key: key("R"),
            nonce: [0; 16],
        },
        repo("R1"),
        options,
        CLOCK,
    )
    .unwrap();
    for name in ["g1", "gH", "c0", "t0"] {
        assert_eq!(
            store.deliver(&fixture(name), CLOCK).unwrap(),
            Response::New(State::Admitted)
        );
    }
    let mut e = Engine::new(
        store,
        db.0.path(),
        0,
        Box::new(Signer("K")),
        Box::new(|| Some(1000)),
    )
    .unwrap();
    let raw = vector_request("UN1");
    let r = RequestV1::decode_command(&raw).unwrap();
    let before = signatures();
    let got = receipt(run(&mut e, req("K", 1), &r));
    assert_eq!(signatures(), before + 1);
    let op = OpId(unhex_array(
        vectors()["commands"]["UN1"]["built_ops"][0]["op_id"]
            .as_str()
            .unwrap(),
    ));
    assert_eq!(
        got.state,
        ReceiptState::Rejected {
            code: Code::CapacityExceeded.name().into(),
            failing: Some(codec::Failing {
                index: 0,
                op: Some(op)
            })
        }
    );
    let mut e = db.reopen(e);
    persisted(&e, &got);
    assert_eq!(text(&mut e).text, "ab");
}
