use super::*;
use std::num::NonZeroUsize;

fn anchor(heads: Frontier, branch: BranchId) -> RequestV1<'static> {
    request(Command::AnchorCreate {
        base: CommandBase {
            base: heads,
            branch,
            ..base(97)
        },
        name: "a\0b",
        message: "message",
    })
}

fn expected(heads: Frontier, branch: BranchId, auth_deps: Frontier) -> Op {
    Op {
        rules: 1,
        repo: repo("R1"),
        branch,
        author: actor("P"),
        signer: key("K"),
        grant: Some(id(&fixture("gH"))),
        intent: base(97).intent,
        target: Target::Repository,
        parents: Frontier::root(),
        auth_deps,
        payload: Payload::Anchor(Anchor {
            name: "a\0b".into(),
            message: "message".into(),
            frontier: heads,
        }),
    }
}

fn read(e: &Engine, branch: BranchId, id: OpId, want: &Op) {
    let page = e
        .anchor_list(branch, &At::Tip, None, None, NonZeroUsize::MAX)
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, id);
    assert_eq!(Payload::Anchor(page.items[0].anchor.clone()), want.payload);
    assert_eq!(op(e, id), *want);
}

#[test]
fn ac1_ac2_ac3_bytes_and_reopen() {
    for name in ["AC1", "AC2", "AC3"] {
        let db = Db::host();
        let mut e = db.engine();
        let raw = vector_request(name);
        let r = RequestV1::decode_command(&raw).unwrap();
        let want = &vectors()["commands"][name]["built_ops"][0];
        let id = OpId(unhex_array(want["op_id"].as_str().unwrap()));
        let before = e.test_command_reads();
        let got = committed(&mut e, 1, &r);
        assert_eq!(e.test_command_reads().maxima - before.maxima, 1);
        check_detail(&got, Detail::None);
        assert_eq!(got.inline_ops, [codec::ReceiptOp { id, new: true }]);
        let mut e = db.reopen(e);
        persisted(&e, &got);
        let built = op(&e, id);
        assert_eq!(encode(&built), unhex(want["body"].as_str().unwrap()));
        read(&e, MAIN, id, &built);
        let Command::AnchorCreate { base, .. } = method(&r) else {
            unreachable!()
        };
        assert_eq!(next(&e, &r, &got), base.base);
        committed(&mut e, 2, &create("later"));
        let resend = committed(&mut e, 1, &r);
        assert_eq!(resend, got);
        assert_eq!(next(&e, &r, &resend), base.base);
    }
}

/// CX1 is B5's AN3. At CX3 the base covers the grant.
#[test]
fn cx1_and_cx3() {
    for (name, heads) in [("CX1", vec![]), ("CX3", vec![world().id("t0")])] {
        let (db, mut e, session, bound) = device();
        admit(&mut e, &fixture("c0"));
        admit(&mut e, &fixture("t0"));
        admit(&mut e, &signed(&revoke(bound), "R"));
        let r = request(Command::AnchorCreate {
            base: CommandBase {
                base: heads.into_iter().collect(),
                ..base(48)
            },
            name: "empty",
            message: "",
        });
        let got = receipt(run_in(&mut e, &session, [1; 16], &r));
        assert_eq!(got.state, ReceiptState::Committed);
        let want = &vectors()["construction_checks"][name]["built_ops"][0];
        let id = OpId(unhex_array(want["op_id"].as_str().unwrap()));
        assert_eq!(got.inline_ops, [codec::ReceiptOp { id, new: true }]);
        let e = db.reopen(e);
        persisted(&e, &got);
        assert_eq!(encode(&op(&e, id)), unhex(want["body"].as_str().unwrap()));
        if name == "CX1" {
            assert_eq!(id, world().id("AN3"));
        }
    }
}

#[test]
fn proposal_and_covered_grant() {
    let db = Db::host();
    let mut e = db.engine();
    let branch = support::branch("B");
    let dir = request(Command::DirCreate {
        parent: NodeId::ROOT,
        base: CommandBase { branch, ..base(7) },
        name: "new",
    });
    let head = committed(&mut e, 1, &dir).inline_ops[0].id;
    let r = anchor([head].into(), branch);
    let want = expected([head].into(), branch, [head].into());
    let got = committed(&mut e, 2, &r);
    let id = op_id(&encode(&want));
    assert_eq!(got.inline_ops[0].id, id);
    let mut e = db.reopen(e);
    persisted(&e, &got);
    read(&e, branch, id, &want);
    assert!(
        e.anchor_list(MAIN, &At::Tip, None, None, NonZeroUsize::MAX)
            .unwrap()
            .items
            .is_empty()
    );
    assert_eq!(
        e.tree_resolve(branch, &At::Anchor(id), NodeId::ROOT, &["new"])
            .unwrap()
            .1,
        NodeId(head.0)
    );
    for (i, bad) in [head, world().id("g1"), id, OpId::from_u64(41)]
        .into_iter()
        .enumerate()
    {
        let count = signatures();
        let result = receipt(run(
            &mut e,
            req("K", 10 + i as u8),
            &anchor([bad].into(), MAIN),
        ));
        rejected(&result, Code::UnknownBase, Detail::None);
        persisted(&e, &result);
        assert_eq!(signatures(), count);
    }
}

#[test]
fn grant_covers_base() {
    let db = Db::host();
    let mut e = db.engine();
    let t = world().id("t0");
    let mut covering = grant(71, 0, [id(&fixture("gH"))].into());
    covering.auth_deps = [t].into();
    let g = admit(&mut e, &signed(&covering, "R"));
    let got = committed(&mut e, 1, &anchor([t].into(), MAIN));
    let mut want = expected([t].into(), MAIN, [g].into());
    want.grant = Some(g);
    read(&e, MAIN, got.inline_ops[0].id, &want);
}

#[test]
fn non_antichain_rejected_in_signed_trial() {
    let db = Db::host();
    let mut e = db.engine();
    let t = world().id("t0");
    let heads: Frontier = [world().id("c0"), t].into();
    let want = expected(heads.clone(), MAIN, [id(&fixture("gH")), t].into());
    let id = op_id(&encode(&want));
    let r = anchor(heads, MAIN);
    let count = signatures();
    // The body's size is judged before anything is signed.
    let size = encode(&want).len();
    e.test_set_chunk_bound(size - 1);
    let got = receipt(run(&mut e, req("K", 2), &r));
    assert!(
        matches!(got.state, ReceiptState::Rejected { ref code, .. } if code == Code::BaseNotRepresentable.name())
    );
    assert_eq!(signatures(), count);
    e.test_set_chunk_bound(size);
    let got = receipt(run(&mut e, req("K", 1), &r));
    assert_eq!(
        got.state,
        ReceiptState::Rejected {
            code: Code::InvalidAnchorNotAntichain.name().into(),
            failing: Some(codec::Failing {
                index: 0,
                op: Some(id)
            }),
        }
    );
    check_detail(&got, Detail::None);
    assert_eq!(got.op_count, 0);
    // The trial left nothing: not even a rejected op.
    e.close().unwrap();
    let store = db.open();
    assert_eq!(store.state(&id).unwrap(), None);
    store.close().unwrap();
    let mut e = db.engine();
    persisted(&e, &got);
    assert_eq!(receipt(run(&mut e, req("K", 1), &r)), got);
    assert_eq!(signatures(), count + 1);
}

#[test]
fn g9_repository_actual_body() {
    let db = Db::host();
    let mut e = db.engine();
    let raw = vector_request("AC3");
    let r = RequestV1::decode_command(&raw).unwrap();
    let size = vectors()["commands"]["AC3"]["built_ops"][0]["body_len"]
        .as_u64()
        .unwrap();
    e.test_set_chunk_bound(size as usize - 1);
    let count = signatures();
    let got = receipt(run(&mut e, req("K", 1), &r));
    rejected(
        &got,
        Code::BaseNotRepresentable,
        Detail::BaseNotRepresentable {
            dag: Target::Repository,
            exact_parent_count: 0,
            required_bytes: size,
            limit: size - 1,
        },
    );
    assert_eq!(signatures(), count);
    persisted(&e, &got);
    e.test_set_chunk_bound(size as usize);
    committed(&mut e, 2, &r);
}

#[test]
fn requires_anchor_capability() {
    let mut g = grant(11, 0, Frontier::root());
    let Payload::Grant(ref mut fields) = g.payload else {
        unreachable!()
    };
    fields.caps = Caps(Caps::TREE);
    let db = Db::new(&[signed(&g, "R")]);
    let mut e = db.engine();
    let got = receipt(run(&mut e, req("K", 1), &anchor(Frontier::root(), MAIN)));
    rejected(
        &got,
        Code::SigningRefusedNoGrant,
        Detail::SigningRefused {
            reason: codec::SigningReason::NoGrant,
            candidates: vec![],
        },
    );
    persisted(&e, &got);
    // The size is judged after the grant, and the base before it.
    e.test_set_chunk_bound(1);
    let sized = receipt(run(&mut e, req("K", 2), &anchor(Frontier::root(), MAIN)));
    assert_eq!(sized.state, got.state);
    let unknown = anchor([OpId::from_u64(41)].into(), MAIN);
    let got = receipt(run(&mut e, req("K", 3), &unknown));
    rejected(&got, Code::UnknownBase, Detail::None);
}

/// A grant for one branch signs no anchor on another, which B5 would refuse
/// after the signature.
#[test]
fn grant_covers_the_anchors_branch() {
    let b = support::branch("B");
    for (granted, on) in [(MAIN, MAIN), (MAIN, b), (b, MAIN), (b, b)] {
        let mut g = grant(11, 0, Frontier::root());
        let Payload::Grant(ref mut fields) = g.payload else {
            unreachable!()
        };
        fields.main = granted == MAIN;
        fields.proposals = if fields.main {
            ProposalScope::None
        } else {
            ProposalScope::List(vec![b])
        };
        let db = Db::new(&[signed(&g, "R")]);
        let mut e = db.engine();
        let count = signatures();
        let got = receipt(run(&mut e, req("K", 1), &anchor(Frontier::root(), on)));
        if granted == on {
            assert_eq!(got.state, ReceiptState::Committed);
        } else {
            assert_eq!(signatures(), count);
            rejected(
                &got,
                Code::SigningRefusedNoGrant,
                Detail::SigningRefused {
                    reason: codec::SigningReason::NoGrant,
                    candidates: vec![],
                },
            );
        }
    }
}
