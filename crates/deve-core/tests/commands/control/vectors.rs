use super::*;

#[test]
fn stale_intent_and_restored_identities() {
    let db = Db::host();
    let mut e = db.engine();
    let p = write(&mut e, 1, doc(), at(50, [world().id("t0")]), 2, 0, "p");
    let q = write(&mut e, 2, doc(), at(50, [p]), 3, 0, "q");
    let mut peer = world().get("tX").op.clone();
    peer.author = actor("E");
    peer.intent = IntentId::from_u64(50);
    peer.parents = [q].into();
    let x = admit(&mut e, &signed(&peer, "D1"));
    let before = text(&mut e);
    assert_eq!(before.text, "Xabpq");
    let flags = [(Target::Doc(doc()), true)];
    let u = apply(&mut e, 3, &undo(at(51, [p]), 50), &flags);
    let mut e = db.reopen(e);
    persisted(&e, &u);
    exact(&e, one(&u), control_op(51, [p].into(), undo_payload(50)));
    let left = text(&mut e);
    assert_eq!(left.text, "Xabq");
    assert_eq!(
        left.runs
            .iter()
            .map(|r| (r.op, r.author))
            .collect::<Vec<_>>(),
        [
            (x, actor("E")),
            (world().id("t0"), actor("P")),
            (q, actor("P"))
        ]
    );
    let r = apply(&mut e, 4, &redo(at(52, [one(&u)]), ids(&u)), &flags);
    let mut e = db.reopen(e);
    persisted(&e, &r);
    exact(
        &e,
        one(&r),
        control_op(52, [one(&u)].into(), Payload::Revert { targets: ids(&u) }),
    );
    assert_eq!(text(&mut e), before);
}

#[test]
fn concurrent_undos_and_one_revert() {
    let db = Db::host();
    let mut e = db.engine();
    let x = write(&mut e, 1, doc(), at(50, [world().id("t0")]), 0, 0, "x");
    let flags = |b| [(Target::Doc(doc()), b)];
    let u1 = one(&apply(&mut e, 2, &undo(at(51, [x]), 50), &flags(true)));
    let u2 = one(&apply(&mut e, 3, &undo(at(52, [x]), 50), &flags(false)));
    for (n, u) in [(51, u1), (52, u2)] {
        exact(&e, u, control_op(n, [x].into(), undo_payload(50)));
    }
    reject(
        &mut e,
        4,
        &redo(at(53, [u1]), [u1, u2]),
        Code::InvalidRevert,
        Detail::None,
    );
    reject(
        &mut e,
        5,
        &undo(at(53, [world().id("t0")]), 50),
        Code::EmptyUndo,
        Detail::None,
    );
    let r = apply(&mut e, 6, &redo(at(54, [u1]), [u1]), &flags(false));
    let mut e = db.reopen(e);
    persisted(&e, &r);
    exact(
        &e,
        one(&r),
        control_op(54, [u1].into(), Payload::Revert { targets: vec![u1] }),
    );
    assert_eq!(text(&mut e).text, "ab");
    let both = one(&apply(
        &mut e,
        7,
        &redo(at(55, [u1, u2]), [u2, u1]),
        &flags(true),
    ));
    let mut targets = vec![u1, u2];
    targets.sort();
    exact(
        &e,
        both,
        control_op(55, [u1, u2].into(), Payload::Revert { targets }),
    );
    assert_eq!(text(&mut e).text, "xab");
}

#[test]
fn candidate_kinds_and_invalid_reverts() {
    let db = Db::host();
    let mut e = db.engine();
    let d = write(&mut e, 1, doc(), at(60, [world().id("t0")]), 1, 1, "");
    let flags = [(Target::Doc(doc()), true)];
    let u = one(&apply(&mut e, 2, &undo(at(61, [d]), 60), &flags));
    assert_eq!(text(&mut e).text, "ab");
    let r = one(&apply(&mut e, 3, &redo(at(62, [u]), [u]), &flags));
    assert_eq!(text(&mut e).text, "a");
    for n in [61, 62] {
        reject(
            &mut e,
            n,
            &undo(at(63, [r]), u64::from(n)),
            Code::EmptyUndo,
            Detail::None,
        );
    }
    for (n, bad) in [(4, OpId([0xff; 32])), (5, r), (6, d)] {
        reject(
            &mut e,
            n,
            &redo(at(64, [r]), [u, bad]),
            Code::InvalidRevert,
            Detail::None,
        );
    }
    // The insert, delete and creation qualify. The control-only DAG does not.
    let new = make(&mut e, 7, base(61), NodeId::ROOT, "new");
    let i = write(&mut e, 8, new, at(61, [OpId(new.0)]), 0, 0, "i");
    let m = NodeId(world().id("m1").0);
    let z = write(&mut e, 9, m, at(65, [OpId(m.0)]), 0, 0, "z");
    let del = write(&mut e, 10, m, at(61, [z]), 0, 1, "");
    let mut docs = [new, m];
    docs.sort();
    // An anchor of the intent has a DAG of its own, and is no candidate. A
    // peer's insert brings it below the base.
    let anchor = request(Command::AnchorCreate {
        base: at(61, [i]),
        name: "anchor",
        message: "",
    });
    let anchor = one(&committed(&mut e, 12, &anchor));
    let mut k = world().get("tX").op.clone();
    k.target = Target::Doc(m);
    k.parents = [del].into();
    k.auth_deps = [anchor].into();
    k.intent = IntentId::from_u64(999);
    let k = admit(&mut e, &signed(&k, "D1"));
    assert_eq!(read(&mut e, MAIN, m).1.text, "X");
    apply(
        &mut e,
        11,
        &undo(at(66, [r, i, k]), 61),
        &[
            (Target::Tree, true),
            (Target::Doc(docs[0]), true),
            (Target::Doc(docs[1]), true),
        ],
    );
    assert_eq!(read(&mut e, MAIN, m).1.text.len(), 2);
    assert_eq!(text(&mut e).text, "a");
}

#[test]
fn same_intent_two_authors_inside_base() {
    let db = Db::host();
    let mut e = db.engine();
    let mut other = world().get("tX").op.clone();
    other.intent = IntentId::from_u64(7);
    other.author = actor("E");
    let x = admit(&mut e, &signed(&other, "D1"));
    let q = write(&mut e, 1, doc(), at(80, [x]), 3, 0, "q");
    let before = text(&mut e);
    assert_eq!(before.text, "Xabq");
    let flags = [(Target::Doc(doc()), true)];
    let u = apply(&mut e, 2, &undo(at(81, [q]), 7), &flags);
    let mut e = db.reopen(e);
    persisted(&e, &u);
    assert_eq!(
        text(&mut e),
        DocumentPage {
            text: "Xq".into(),
            runs: vec![
                TextRun {
                    op: x,
                    offset: 0,
                    len: 1,
                    author: actor("E")
                },
                TextRun {
                    op: q,
                    offset: 0,
                    len: 1,
                    author: actor("P")
                }
            ]
        }
    );
    let v = apply(&mut e, 3, &redo(at(82, [one(&u)]), ids(&u)), &flags);
    let mut e = db.reopen(e);
    persisted(&e, &v);
    assert_eq!(text(&mut e), before);
}

#[test]
fn same_scalar_different_identity_is_a_change() {
    let db = Db::host();
    let mut e = db.engine();
    let t = world().id("t0");
    let deleted = write(&mut e, 1, doc(), at(90, [t]), 0, 1, "");
    let retyped = write(&mut e, 2, doc(), at(90, [deleted]), 0, 0, "a");
    assert_eq!(text(&mut e).text, "ab");
    assert_eq!(text(&mut e).runs[0].op, retyped);
    let reads = e.test_command_reads();
    apply(
        &mut e,
        3,
        &undo(at(91, [retyped]), 90),
        &[(Target::Doc(doc()), true)],
    );
    // One explicit head, one candidate, one dependency and one duplicate
    // check, and the heights of the head and the candidate.
    assert_eq!(e.test_command_reads().headers - reads.headers, 6);
    let restored = text(&mut e);
    assert_eq!(restored.text, "ab");
    assert!(restored.runs.iter().all(|r| r.op == t));
}

/// With probes to spare, with some and with none: the rest is a walk.
#[test]
fn wide_redo_includes_targets_below_auth_edges() {
    const N: usize = 65;
    let db = Db::host();
    let mut e = db.engine();
    let mut u = world().get("uP").op.clone();
    let mut targets = Vec::new();
    // The N explicit heads cover the other N only along L. They
    // are independent in R and must all occur in the signed body.
    for i in 0..2 * N {
        u.intent = IntentId::from_u64(700 + i as u64);
        if i >= N {
            u.auth_deps = [targets[i - N]].into();
        }
        targets.push(admit(&mut e, &signed(&u, "D1")));
    }
    let b = at(900, targets[N..].iter().copied().collect::<Frontier>());
    let r = redo(b.clone(), targets.iter().copied());
    e.test_set_probe_bound(100);
    let built = one(&apply(&mut e, 1, &r, &[(Target::Doc(doc()), true)]));
    let built = op(&e, built);
    assert_eq!(built.parents, targets.iter().copied().collect());
    assert_eq!(text(&mut e).text, "ab");
    // Beside B, as high as the covered targets and asked for last.
    u.auth_deps = world().get("uP").op.auth_deps.clone();
    let outside = (2000..)
        .map(|n| {
            u.intent = IntentId::from_u64(n);
            signed(&u, "D1")
        })
        .find(|f| targets.iter().all(|t| *t < id(f)))
        .unwrap();
    let outside = admit(&mut e, &outside);
    let r = redo(b, targets.iter().copied().chain([outside]));
    let normal = e.test_set_frontier_budget(0);
    // The heads alone lie above what is asked for.
    for (n, probes, bodies) in [(2, usize::MAX, 0), (3, 100, N), (4, 0, N)] {
        e.test_set_probe_bound(probes);
        let reads = e.test_command_reads();
        reject(&mut e, n, &r, Code::InvalidRevert, Detail::None);
        let got = e.test_command_reads();
        assert_eq!(got.bodies - reads.bodies, bodies as u64);
        let probed = (got.membership - reads.membership) as usize;
        assert!(if bodies == 0 {
            probed > 100
        } else {
            probed == probes
        });
    }
    for (n, budget) in [(5, normal), (6, usize::MAX)] {
        e.test_set_frontier_budget(budget);
        e.test_set_probe_bound(0);
        let before = e.test_command_reads();
        reject(&mut e, n, &r, Code::InvalidRevert, Detail::None);
        assert_eq!(e.test_command_reads().bodies, before.bodies);
    }
    e.test_set_frontier_budget(normal);
    targets.sort();
    assert_eq!(built.payload, Payload::Revert { targets });
}

#[test]
fn undo_redo_budget_matrix() {
    let mut expected = None;
    for budget in [0, 160, usize::MAX] {
        for bound in [0, 1, 1 << 16, usize::MAX] {
            let db = Db::host();
            let mut e = db.engine();
            e.test_set_frontier_budget(budget);
            e.test_set_probe_bound(bound);
            let a = write(&mut e, 1, doc(), at(50, [world().id("t0")]), 2, 0, "p");
            let b = write(&mut e, 2, doc(), at(51, [a]), 3, 0, "q");
            let flags = [(Target::Doc(doc()), true)];
            let u = apply(&mut e, 3, &undo(at(52, [b]), 50), &flags);
            let after = text(&mut e);
            let last = write(&mut e, 4, doc(), at(53, [one(&u)]), 3, 0, "r");
            let r = apply(&mut e, 5, &redo(at(54, [last]), ids(&u)), &flags);
            let got = (
                encode(&op(&e, one(&u))),
                encode(&op(&e, one(&r))),
                u,
                r,
                after,
                text(&mut e),
            );
            assert_eq!(&got, expected.get_or_insert_with(|| got.clone()));
        }
    }
}
