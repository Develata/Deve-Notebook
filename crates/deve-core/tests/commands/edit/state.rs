use super::*;
use codec::{BaseConflict, Conflict, Position, TreePositions};

fn tree_op(parent: OpId, n: u64, payload: Payload) -> Vec<u8> {
    let mut op = world().get("c0").op.clone();
    op.parents = [parent].into();
    op.auth_deps = Frontier::root();
    op.intent = IntentId::from_u64(n);
    op.payload = payload;
    signed(&op, "D1")
}
fn place(child: NodeRef, new_parent: NodeId) -> Payload {
    Payload::Move(TreeMove {
        child,
        new_parent,
        name: "notes.md".into(),
    })
}
fn trash(e: &mut Engine) -> OpId {
    admit(
        e,
        &tree_op(
            world().id("c0"),
            35,
            place(NodeRef::Existing(doc()), NodeId::TRASH),
        ),
    )
}
fn pos(parent: NodeId) -> Option<Position> {
    Some(Position {
        parent,
        name: "notes.md".into(),
    })
}

#[test]
fn priority_containment() {
    let (_db, mut e, b) = setup("ab");
    trash(&mut e);
    let r = edit(b, true, &[(5, 1, "")]);
    for (f, code) in [
        (Frontier::root(), Code::NodeNotInBase),
        ([b, OpId::from_u64(999)].into(), Code::UnknownBase),
    ] {
        let mut cmd = method(&r).clone();
        let Command::DocEdit { ref mut base, .. } = cmd else {
            panic!()
        };
        base.base = f;
        let r = request(cmd);
        let got = failure(
            &mut e,
            if code == Code::UnknownBase { 1 } else { 2 },
            &r,
            code,
        );
        check_detail(
            &got,
            if code == Code::UnknownBase {
                Detail::None
            } else {
                Detail::TreePositions(vec![TreePositions {
                    node: doc(),
                    base: None,
                    current: pos(NodeId::TRASH),
                }])
            },
        );
    }
}
#[test]
fn priority_base() {
    let (_db, mut e, b) = setup("ab");
    trash(&mut e);
    for (i, (p, len)) in [(3, 0), (2, 1), (1, u32::MAX)].into_iter().enumerate() {
        let got = failure(
            &mut e,
            i as u8,
            &edit(b, true, &[(p, len, "")]),
            Code::OutOfRange,
        );
        check_detail(&got, Detail::None);
    }
}
#[test]
fn priority_state() {
    let (db, mut e, b) = setup("ab");
    let d = admit(&mut e, &peer(b, 21, del(0, 1)));
    let t = trash(&mut e);
    let r = edit(b, false, &[(0, 1, "")]);
    let got = failure(&mut e, 1, &r, Code::BaseConflictMovedToTrash);
    let both: Frontier = [d, t].into();
    check_detail(
        &got,
        Detail::BaseConflict(BaseConflict {
            doc: doc(),
            base: vec![b],
            current: both.iter().copied().collect(),
            text_heads: vec![d],
            tree_heads: vec![t],
            conflict: Conflict::MovedToTrash(doc()),
        }),
    );
    let bad = failure(
        &mut e,
        2,
        &edit(t, true, &[(0, 0, "X")]),
        Code::TargetTrashed,
    );
    check_detail(
        &bad,
        Detail::TreePositions(vec![TreePositions {
            node: doc(),
            base: pos(NodeId::TRASH),
            current: pos(NodeId::TRASH),
        }]),
    );
    let replacement = admit(
        &mut e,
        &tree_op(t, 36, place(NodeRef::New(NodeKind::Doc), NodeId::ROOT)),
    );
    failure(
        &mut e,
        3,
        &edit(b, true, &[(0, 0, "Z")]),
        Code::BaseConflictMovedToTrash,
    );
    let restored = admit(
        &mut e,
        &tree_op(
            replacement,
            37,
            place(NodeRef::Existing(doc()), NodeId::ROOT),
        ),
    );
    failure(&mut e, 4, &r, Code::BaseConflictRunBroken);
    let z = success(&mut e, 5, &edit(b, false, &[(2, 0, "Z")]), 1).inline_ops[0].id;
    let mut e = db.reopen(e);
    persisted(&e, &got);
    assert_eq!(ids(&read(&mut e)), [(b, 1), (z, 0)]);
    assert_eq!(op(&e, restored).parents, [replacement].into());
    assert!(
        e.test_reader()
            .at_cut(|cut| cut.heads(Target::Doc(NodeId(replacement.0)), MAIN))
            .unwrap()
            .is_empty()
    );
}

// The same deletion of a character that is already gone, in each state: the
// text conflict shows only when the document is live.
#[test]
fn every_state_precedes_a_text_conflict() {
    let outcome = |change: Option<Payload>, trashed_in_base: bool| {
        let (_db, mut e, b) = setup("ab");
        admit(&mut e, &peer(b, 21, del(0, 1)));
        let t = change.map(|p| admit(&mut e, &tree_op(world().id("c0"), 62, p)));
        let trashed = t.filter(|_| trashed_in_base);
        let r = request(Command::DocEdit {
            doc: doc(),
            base: CommandBase {
                base: [b].into_iter().chain(trashed).collect(),
                ..base(500)
            },
            merge: false,
            input: list(&[(0, 1, "")]),
        });
        let before = signatures();
        let got = receipt(run(&mut e, req("K", 1), &r));
        persisted(&e, &got);
        assert_eq!(before, signatures());
        let ReceiptState::Rejected { code, .. } = got.state else {
            panic!("{got:?}")
        };
        code
    };
    let trash = || Some(place(NodeRef::Existing(doc()), NodeId::TRASH));
    for (change, in_base, code) in [
        (None, false, Code::BaseConflictRunBroken),
        (trash(), false, Code::BaseConflictMovedToTrash),
        (trash(), true, Code::TargetTrashed),
        (Some(undo(6)), false, Code::TargetUnplaced),
    ] {
        assert_eq!(outcome(change, in_base), code.name());
    }
}

#[test]
fn unplaced_self_and_ancestor_then_trashed() {
    for ancestor in [false, true] {
        let (db, mut e, b) = setup("ab");
        let c = world().id("c0");
        let (node, head, intent) = if ancestor {
            let dir = admit(
                &mut e,
                &tree_op(c, 60, place(NodeRef::New(NodeKind::Dir), NodeId::ROOT)),
            );
            let h = admit(
                &mut e,
                &tree_op(dir, 61, place(NodeRef::Existing(doc()), NodeId(dir.0))),
            );
            (NodeId(dir.0), h, 60)
        } else {
            (doc(), c, 6)
        };
        let undone = admit(&mut e, &tree_op(head, 62, undo(intent)));
        let r = edit(b, false, &[(1, 0, "x")]);
        let bad = failure(&mut e, 1, &r, Code::TargetUnplaced);
        let Detail::TreePositions(rows) = detail(&bad) else {
            panic!()
        };
        assert_eq!(rows.len(), if ancestor { 2 } else { 1 });
        assert!(rows.iter().any(|r| r.node == node && r.current.is_none()));
        assert!(
            rows.iter()
                .any(|r| r.node == doc() && r.base == pos(NodeId::ROOT))
        );
        let placed = admit(
            &mut e,
            &tree_op(
                undone,
                63,
                Payload::Revert {
                    targets: vec![undone],
                },
            ),
        );
        admit(
            &mut e,
            &tree_op(placed, 64, place(NodeRef::Existing(node), NodeId::TRASH)),
        );
        let moved = failure(&mut e, 2, &r, Code::BaseConflictMovedToTrash);
        let Detail::BaseConflict(c) = detail(&moved) else {
            panic!()
        };
        assert_eq!(c.conflict, Conflict::MovedToTrash(node));
        let dead = failure(
            &mut e,
            3,
            &edit(undone, true, &[(0, 0, "x")]),
            Code::TargetTrashed,
        );
        let Detail::TreePositions(rows) = detail(&dead) else {
            panic!()
        };
        assert!(
            rows.iter()
                .any(|r| r.node == node && r.base.is_none() && r.current == pos(NodeId::TRASH))
        );
        let e = db.reopen(e);
        for r in [bad, moved, dead] {
            persisted(&e, &r)
        }
    }
}

#[test]
fn priority_conflict() {
    let (_db, mut e, b) = setup("aa");
    let s = e.open_session(key("K")).unwrap();
    admit(&mut e, &peer(b, 20, ins(1, "X")));
    admit(&mut e, &signed(&revoke(id(&fixture("gH"))), "R"));
    let before = signatures();
    for (i, (r, code)) in [
        (edit(b, false, &[(0, 2, "")]), Code::BaseConflictRunBroken),
        (edit(b, false, &[(1, 0, "Y")]), Code::BaseConflictGapBroken),
        (whole(b, true, "a"), Code::BaseConflictAmbiguousSlide),
    ]
    .into_iter()
    .enumerate()
    {
        let got = receipt(run_in(&mut e, &s, [i as u8; 16], &r));
        assert_eq!(
            got.state,
            ReceiptState::Rejected {
                code: code.name().into(),
                failing: None
            }
        );
        persisted(&e, &got);
    }
    assert_eq!(before, signatures());
}
#[test]
fn priority_authorization() {
    let g = signed(&grant(1002, 5, [world().id("g1")].into()), "R");
    let db = Db::new(&[fixture("g1"), g, fixture("c0"), fixture("t0")]);
    let mut e = db.engine();
    e.test_set_chunk_bound(277);
    let r = edit(world().id("t0"), true, &[(0, 0, "x")]);
    e.test_set_clock(Box::new(|| None));
    let before = signatures();
    assert_eq!(
        run(&mut e, req("K", 1), &r),
        CommandSettlement::Unrecorded(Code::ClockUnavailable)
    );
    absent(&e, req("K", 1), &r);
    e.test_set_clock(Box::new(|| Some(5000)));
    failure(&mut e, 2, &r, Code::SigningRefusedLeaseExpired);
    e.test_set_clock(Box::new(|| Some(4000)));
    failure(&mut e, 1, &r, Code::BaseNotRepresentable);
    assert_eq!(before, signatures());
}
#[test]
fn priority_g9_and_late_refusal() {
    let (db, mut e, b) = setup("ab");
    e.test_set_chunk_bound(247);
    let r = edit(b, true, &[(0, 0, "🙂x"), (2, 0, "ok")]);
    let bytes = r.encode();
    let bad = failure(&mut e, 1, &r, Code::BaseNotRepresentable);
    check_detail(
        &bad,
        Detail::BaseNotRepresentable {
            dag: Target::Doc(doc()),
            exact_parent_count: 1,
            required_bytes: 249,
            limit: 247,
        },
    );
    assert_eq!(bytes, r.encode());
    let mut e = db.reopen(e);
    persisted(&e, &bad);
    assert_eq!(read(&mut e).text, "ab");
    assert_eq!(receipt(run(&mut e, req("K", 1), &r)), bad);
    success(&mut e, 2, &r, 2);
    assert_eq!(read(&mut e).text, "🙂xabok");
}

#[test]
fn revocation_stops_signing_and_achieved_authorization() {
    let (db, mut e, b) = setup("ab");
    let s = e.open_session(key("K")).unwrap();
    admit(&mut e, &peer(b, 21, ins(1, "X")));
    admit(&mut e, &signed(&revoke(id(&fixture("gH"))), "R"));
    let new = e.open_session(key("K")).unwrap();
    let count = signatures();
    let mut refused = Vec::new();
    for (i, r) in [
        edit(b, false, &[(2, 0, "Z")]),
        edit(b, true, &[(1, 0, "Y")]),
        edit(b, true, &[(0, 0, "")]),
        whole(b, false, "ab"),
    ]
    .into_iter()
    .enumerate()
    {
        let got = receipt(run_in(&mut e, &s, [i as u8; 16], &r));
        assert_eq!(
            got.state,
            ReceiptState::Rejected {
                code: "SigningRefused:Revoked".into(),
                failing: None
            }
        );
        let k = req("K", 10 + i as u8);
        assert_eq!(
            run_in(&mut e, &new, k.request_id, &r),
            CommandSettlement::Unrecorded(Code::AuthorNotBound)
        );
        refused.push((got, k, r));
    }
    assert_eq!(count, signatures());
    let mut e = db.reopen(e);
    for (got, k, r) in refused {
        persisted(&e, &got);
        absent(&e, k, &r)
    }
    assert_eq!(read(&mut e).text, "aXb");
}

#[test]
fn noop_splice() {
    let (_db, mut e, b) = setup("ab");
    admit(&mut e, &peer(b, 21, ins(1, "X")));
    failure(&mut e, 1, &edit(b, false, &[(3, 0, "")]), Code::OutOfRange);
    let r = failure(
        &mut e,
        2,
        &edit(b, false, &[(1, 0, ""), (1, 0, "Y")]),
        Code::BaseConflictGapBroken,
    );
    let Detail::BaseConflict(c) = detail(&r) else {
        panic!()
    };
    let Conflict::Ranges { splices, hunks } = c.conflict else {
        panic!()
    };
    assert_eq!(splices.len(), 1);
    assert_eq!(splices[0].index, 1);
    assert_eq!(hunks[0].range.splice_index, 1);
    success(&mut e, 3, &edit(b, false, &[(1, 0, ""), (2, 0, "Y")]), 1);
    assert_eq!(read(&mut e).text, "aXbY");
}

#[test]
fn all_noop_equal_whole_and_next_base_achieved() {
    let (db, mut e, b) = setup("ab");
    admit(&mut e, &peer(b, 21, ins(1, "X")));
    let mut receipts = vec![];
    for (i, r) in [
        edit(b, false, &[]),
        edit(b, true, &[(1, 0, ""), (2, 0, "")]),
        whole(b, false, "ab"),
    ]
    .into_iter()
    .enumerate()
    {
        let got = success(&mut e, i as u8, &r, 0);
        check_detail(&got, Detail::AlreadyAchieved);
        receipts.push((r, got));
    }
    let mut e = db.reopen(e);
    for (r, got) in receipts {
        persisted(&e, &got);
        assert_eq!(next(&e, &r, &got), [b].into());
    }
    assert_eq!(read(&mut e).text, "aXb");
}
