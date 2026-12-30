use super::*;

fn proposal(n: u64, h: OpId) -> CommandBase {
    CommandBase {
        branch: B,
        ..at(n, [h])
    }
}

#[test]
fn proposal_replay_keeps_a_main_head_known_only_through_auth() {
    for full_redo in [false, true] {
        let db = Db::host();
        let mut e = db.engine();
        let p = world().id("t0");
        let m = write(&mut e, 1, doc(), at(100, [p]), 0, 0, "甲");
        let target = Target::Doc(doc());
        let groups = [(target, B), (target, MAIN), (target, B)];
        let rd = e.test_reader();
        let mut stream = rd.delivery_tip_heads(&groups).unwrap();
        assert_eq!(stream.heads(), vec![Frontier::from([m]); 3]);
        let mut advance = |rd: &deve_ledger::store::Reader, main: Frontier, heads: Frontier| {
            rd.advance_delivery(&mut stream).unwrap().unwrap().unwrap();
            let cold = rd
                .delivery_heads(stream.position(), &groups)
                .unwrap()
                .unwrap();
            assert_eq!(cold.heads(), stream.heads());
            assert_eq!(cold.heads(), &[heads.clone(), main, heads.clone()]);
            assert_eq!(rd.at_cut(|c| c.heads(target, B)).unwrap(), heads);
        };

        // The same insertion, signed independently on B. Its version includes
        // m through L, but it has the same replay parent as m.
        let peer = Op {
            branch: B,
            intent: IntentId::from_u64(101),
            auth_deps: [m].into(),
            ..op(&e, m)
        };
        assert_eq!(peer.parents, [p].into());
        let q = admit(&mut e, &signed(&peer, "K"));
        assert_eq!(rd.at_cut(|c| c.covers_l(q, m)).unwrap(), Some(true));
        assert_eq!(rd.at_cut(|c| c.covers_r(q, m)).unwrap(), Some(false));
        advance(&rd, [m].into(), [m, q].into());
        let before = read(&mut e, B, doc()).1;
        assert_eq!(before.text, "甲甲ab");

        let flags = [(target, true)];
        let undone = apply(&mut e, 2, &undo(proposal(102, q), 100), &flags);
        let u = one(&undone);
        exact(
            &e,
            u,
            Op {
                branch: B,
                ..control_op(102, [m, q].into(), undo_payload(100))
            },
        );
        advance(&rd, [m].into(), [u].into());
        drop(rd);
        let mut e = db.reopen(e);
        persisted(&e, &undone);
        let left = read(&mut e, B, doc()).1;
        assert_eq!(left.text, "甲ab");
        assert_eq!(left.runs[0].op, q);
        assert_eq!(text(&mut e).runs[0].op, m);
        assert_eq!(
            read_at(&mut e, B, doc(), &At::Frontier([q].into())).1,
            before
        );

        // The redo always names u. Only its base decides whether the new
        // concurrent MAIN insertion belongs to the version named by r alone.
        let x = admit(&mut e, &fixture("tX"));
        let rd = e.test_reader();
        advance(&rd, [m, x].into(), [u, x].into());
        let full = read_at(&mut e, B, doc(), &At::Frontier([q, x].into())).1;
        assert!(full.runs.iter().any(|run| run.op == x));
        let parents = if full_redo {
            Frontier::from([u, x])
        } else {
            [u].into()
        };
        let base = CommandBase {
            branch: B,
            ..at(103, parents.clone())
        };
        let redone = apply(&mut e, 3, &redo(base, [u]), &flags);
        let r = one(&redone);
        exact(
            &e,
            r,
            Op {
                branch: B,
                ..control_op(103, parents, Payload::Revert { targets: vec![u] })
            },
        );
        let heads = if full_redo {
            Frontier::from([r])
        } else {
            [r, x].into()
        };
        advance(&rd, [m, x].into(), heads);
        drop(rd);
        let mut e = db.reopen(e);
        persisted(&e, &redone);
        let (version, tip) = read(&mut e, B, doc());
        assert!(version.contains(&r));
        assert_eq!(version.contains(&x), !full_redo);
        assert_eq!(tip, full);
        let saved = read_at(&mut e, B, doc(), &At::Frontier([r].into())).1;
        assert_eq!(saved, if full_redo { full } else { before });
    }
}

#[test]
fn proposal_undo_and_hidden_targets() {
    let db = Db::host();
    let mut e = db.engine();
    let t = world().id("t0");
    let on = undo(proposal(70, t), 7);
    let u = one(&apply(&mut e, 1, &on, &[(Target::Doc(doc()), true)]));
    assert_eq!(op(&e, u).branch, B);
    assert_eq!(read(&mut e, B, doc()).1.text, "");
    assert_eq!(text(&mut e).text, "ab");
    // A tree primary with t0's intent on B. A MAIN text op carries
    // both it and the proposal Undo through L only.
    let mut other = world().get("m2").op.clone();
    other.intent = IntentId::from_u64(7);
    other.branch = B;
    let m = admit(&mut e, &signed(&other, "D1"));
    let mut hidden = other.clone();
    hidden.intent = IntentId::from_u64(71);
    hidden.parents = [m].into();
    let h = admit(&mut e, &signed(&hidden, "D1"));
    let mut peer = world().get("tX").op.clone();
    peer.auth_deps = [u, h].into();
    let tip = admit(&mut e, &signed(&peer, "D1"));
    let c = CommandBase {
        branch: BranchId([3; 16]),
        ..at(72, [tip])
    };
    reject(
        &mut e,
        2,
        &redo(c.clone(), [u]),
        Code::InvalidRevert,
        Detail::None,
    );
    reject(
        &mut e,
        3,
        &undo(c.clone(), 71),
        Code::EmptyUndo,
        Detail::None,
    );
    reject(
        &mut e,
        4,
        &undo(at(75, [u]), 7),
        Code::UnknownBase,
        Detail::None,
    );
    apply(&mut e, 5, &undo(c, 7), &[(Target::Doc(doc()), true)]);
    let mut e = db.reopen(e);
    assert_eq!(text(&mut e).text, "Xab");
    assert_eq!(read(&mut e, BranchId([3; 16]), doc()).1.text, "X");
    assert_eq!(read(&mut e, B, doc()).1.text, "X");
}

#[test]
fn cold_proposal_tree_and_main_unchanged() {
    let db = Db::host();
    let mut e = db.engine();
    let (d, p) = multi::created(&mut e);
    let main = tree(&mut e, MAIN);
    let before = e.test_command_reads();
    let flags = [(Target::Tree, true), (Target::Doc(d), true)];
    let u = apply(&mut e, 3, &undo(proposal(71, p), 100), &flags);
    assert_eq!(
        e.test_command_reads().materializations - before.materializations,
        2
    );
    assert!(!tree(&mut e, B).1.iter().any(|node| node.id == d));
    assert_eq!(tree(&mut e, MAIN), main);
    assert_eq!(read(&mut e, MAIN, d).1.text, "🦀");
    let b = CommandBase {
        branch: B,
        ..at(72, [ids(&u)[0], ids(&u)[1]])
    };
    apply(&mut e, 4, &redo(b, ids(&u)), &flags);
    assert_eq!(tree(&mut e, B).1, main.1);
    assert_eq!(read(&mut e, B, d).1.text, "🦀");
}

#[test]
fn exact_replay_heads_on_both_dags() {
    let db = Db::host();
    let mut e = db.engine();
    let mut t = world().get("tX").op.clone();
    let mut m = world().get("m2").op.clone();
    let mut heads = Vec::new();
    // In each DAG two independent children and a third that covers
    // only one sibling through auth_deps. All three are R maxima.
    for n in 0..3 {
        t.intent = IntentId::from_u64(90 + n);
        m.intent = t.intent;
        if n == 2 {
            t.auth_deps = [heads[0]].into();
            m.auth_deps = [heads[1]].into();
        }
        heads.push(admit(&mut e, &signed(&t, "D1")));
        heads.push(admit(&mut e, &signed(&m, "D1")));
    }
    // Move C past B on both DAGs.
    m.parents = [heads[3], heads[5]].into();
    m.intent = IntentId::from_u64(94);
    t.parents = [heads[2], heads[4]].into();
    t.intent = m.intent;
    admit(&mut e, &signed(&m, "D1"));
    admit(&mut e, &signed(&t, "D1"));
    let r = undo(at(93, [heads[2], heads[3], heads[4], heads[5]]), 90);
    let got = apply(
        &mut e,
        1,
        &r,
        &[(Target::Tree, false), (Target::Doc(doc()), true)],
    );
    for (i, dag) in [(1, Target::Tree), (0, Target::Doc(doc()))] {
        let parents = [heads[i], heads[i + 2], heads[i + 4]].into();
        exact(
            &e,
            ids(&got)[1 - i],
            Op {
                target: dag,
                auth_deps: [id(&fixture("gH"))].into(),
                ..control_op(93, parents, undo_payload(90))
            },
        );
    }
}

fn own_grant(n: u64, parent: OpId) -> Vec<u8> {
    let mut g = grant(n, 0, [parent].into());
    let Payload::Grant(ref mut data) = g.payload else {
        panic!()
    };
    data.caps = Caps(Caps::UNDO_OWN);
    signed(&g, "R")
}
fn external(e: &mut Engine) -> OpId {
    let mut t = world().get("tX").op.clone();
    t.author = actor("E");
    t.intent = IntentId::from_u64(88);
    admit(e, &signed(&t, "D1"))
}
#[test]
fn other_author_and_inherited_level() {
    let own = own_grant(85, world().id("g1"));
    let db = Db::new(&[fixture("g1"), own, fixture("c0"), fixture("t0")]);
    let mut e = db.engine();
    let x = external(&mut e);
    let r = undo_by(at(89, [x]), actor("E"), 88);
    reject(
        &mut e,
        1,
        &r,
        Code::SigningRefusedNoGrant,
        priority::no_grant(),
    );
    let any = admit(&mut e, &fixture("gH"));
    let flags = [(Target::Doc(doc()), true)];
    let u = one(&apply(&mut e, 2, &r, &flags));
    assert_eq!(op(&e, u).grant, Some(any));
    assert_eq!(text(&mut e).text, "ab");
    let rev = admit(&mut e, &signed(&revoke(any), "R"));
    reject(
        &mut e,
        3,
        &redo(at(90, [u]), [u]),
        Code::SigningRefusedRevoked,
        Detail::SigningRefused {
            reason: SigningReason::Revoked,
            candidates: vec![codec::Candidate {
                grant: any,
                expires_at: None,
                revocations: vec![rev],
            }],
        },
    );
    assert_eq!(text(&mut e).text, "ab");
}

#[test]
fn highest_grant_across_dags() {
    let db = Db::host();
    let mut e = db.engine();
    let any = id(&fixture("gH"));
    let own = admit(&mut e, &own_grant(95, any));
    let x = external(&mut e);
    let mut foreign = world().get("tX").op.clone();
    foreign.author = actor("E");
    foreign.parents = [x].into();
    foreign.payload = Payload::Undo {
        target: IntentKey {
            author: actor("E"),
            intent: IntentId::from_u64(88),
        },
    };
    // Make the lower level first in both target ID and build order.
    let m = world().id("m1");
    let target = op(&e, m).intent;
    let cmd = request(Command::UndoIntent {
        base: at(96, [m]),
        target_author: actor("P"),
        target_intent: target,
    });
    let low = one(&apply(&mut e, 1, &cmd, &[(Target::Tree, true)]));
    assert_eq!(op(&e, low).grant, Some(own));
    let frame = (100..1000)
        .find_map(|n| {
            foreign.intent = IntentId::from_u64(n);
            let f = signed(&foreign, "D1");
            (id(&f) > low).then_some(f)
        })
        .unwrap();
    let high = admit(&mut e, &frame);
    let r = redo(at(97, [low, high]), [low, high]);
    let got = apply(
        &mut e,
        2,
        &r,
        &[(Target::Tree, true), (Target::Doc(doc()), true)],
    );
    for (out, t) in ids(&got).into_iter().zip([low, high]) {
        let built = op(&e, out);
        assert_eq!(built.grant, Some(any));
        assert_eq!(built.payload, Payload::Revert { targets: vec![t] });
        assert_eq!(built.parents, [t].into());
    }
    assert_eq!(text(&mut e).text, "Xab");
}
