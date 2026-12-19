use super::*;
use codec::{Position, TreePositions};
use std::num::NonZeroUsize;

#[test]
fn stale_creation_uses_current_visible_tree_heads() {
    let db = Db::host();
    let mut e = db.engine();
    let branch = support::branch("B");
    let old = world().id("m1");
    let on_branch = |name| {
        request(Command::DirCreate {
            parent: NodeId::ROOT,
            base: CommandBase {
                branch,
                base: [old].into(),
                ..base(99)
            },
            name,
        })
    };
    let dir = committed(&mut e, 1, &on_branch("branch")).inline_ops[0].id;
    let main = committed(&mut e, 2, &create("main")).inline_ops[0].id;
    let bad = receipt(run(
        &mut e,
        req("K", 3),
        &child(NodeId(dir.0), [dir].into()),
    ));
    rejected(&bad, Code::UnknownBase, Detail::None);
    let ok = committed(&mut e, 4, &on_branch("both"));
    let e = db.reopen(e);
    persisted(&e, &bad);
    persisted(&e, &ok);
    let op = e
        .test_reader()
        .at_cut(|cut| cut.op(ok.inline_ops[0].id))
        .unwrap()
        .unwrap();
    assert_eq!(op.branch, branch);
    assert_eq!(op.parents, [dir, main].into());
    assert!(op.auth_deps.is_empty());
}

fn vector(name: &str, kind: NodeKind, expected_id: &str) {
    let v = &vectors()["commands"][name];
    let db = Db::vector(v["store"].as_str().unwrap());
    let mut e = db.engine();
    let bytes = unhex(v["request"].as_str().unwrap());
    let r = RequestV1::decode_command(&bytes).unwrap();
    assert_eq!(r.encode(), bytes);
    assert_eq!(r.digest(), unhex_array(v["digest"].as_str().unwrap()));
    let result = committed(&mut e, 1, &r);
    let op = OpId(unhex_array(expected_id));
    assert_eq!(result.inline_ops, [codec::ReceiptOp { id: op, new: true }]);
    check_detail(&result, Detail::Created(NodeId(op.0)));
    e.close().unwrap();
    let s = db.open();
    // T1/T2 publish requests only. These expected bodies follow B5 §A.3
    // and §A.6, with literal IDs hashed independently from the byte layout.
    let parent = world().id("m1");
    let grant = id(&fixture("gH"));
    let label = v["args"]["name"].as_str().unwrap();
    let expected = Op {
        rules: 1,
        repo: repo("R1"),
        target: Target::Tree,
        branch: MAIN,
        signer: key("K"),
        author: actor("P"),
        grant: Some(grant),
        intent: IntentId::from_u64(2001),
        parents: [parent].into(),
        auth_deps: [grant].into(),
        payload: Payload::Move(TreeMove {
            child: NodeRef::New(kind),
            new_parent: NodeId::ROOT,
            name: label.into(),
        }),
    };
    assert_eq!(s.kept_body(&op).unwrap().unwrap(), encode(&expected));
    assert_eq!(s.op(&op).unwrap().unwrap(), expected);
    s.close().unwrap();
    let mut e = db.engine();
    persisted(&e, &result);
    let page = e
        .tree_list(MAIN, &At::Tip, NodeId::ROOT, None, NonZeroUsize::MAX)
        .unwrap();
    assert!(page.items.contains(&deve_core::Node {
        id: NodeId(op.0),
        kind,
        name: label.into(),
        parent: NodeId::ROOT
    }));
    let request::RequestForm::Command(method) = &r.form else {
        unreachable!()
    };
    let later = committed(&mut e, 2, &create("later"));
    assert_eq!(committed(&mut e, 1, &r), result);
    assert_eq!(
        e.next_base(method.command(), [op]).unwrap(),
        Some([op].into())
    );
    let next = e
        .test_reader()
        .at_cut(|cut| cut.op(later.inline_ops[0].id))
        .unwrap()
        .unwrap();
    assert_eq!(next.parents, [op].into());
    assert!(next.auth_deps.is_empty());
}

#[test]
fn create_document() {
    vector(
        "T1",
        NodeKind::Doc,
        "92f7022f5621901e7ca9b3a236dd4db52c462c4e618c956471c080186555a741",
    );
}
#[test]
fn create_directory() {
    vector(
        "T2",
        NodeKind::Dir,
        "af057a75a3698d64a7c2de2257b2ca29f23449785543b0f2e06f3ddc14ecbf20",
    );
}

fn child(parent: NodeId, heads: Frontier) -> RequestV1<'static> {
    request(Command::DirCreate {
        parent,
        base: CommandBase {
            base: heads,
            ..base(57)
        },
        name: "sub",
    })
}

fn pos(parent: NodeId, name: &str) -> Option<Position> {
    Some(Position {
        parent,
        name: name.into(),
    })
}

fn check_refusal(
    db: &Db,
    mut e: Engine,
    r: RequestV1<'_>,
    code: Code,
    mut rows: Vec<TreePositions>,
) {
    let before = e
        .view_get(MAIN, &At::Tip, Scope::Tree, None, NonZeroUsize::MAX)
        .unwrap();
    let failed = receipt(run(&mut e, req("K", 10), &r));
    rows.sort_by_key(|row| row.node);
    rejected(&failed, code, Detail::TreePositions(rows));
    let mut e = db.reopen(e);
    persisted(&e, &failed);
    assert_eq!(
        e.view_get(MAIN, &At::Tip, Scope::Tree, None, NonZeroUsize::MAX)
            .unwrap(),
        before
    );
}

#[test]
fn parent_document() {
    let db = Db::host();
    let op = world().id("m1");
    let node = NodeId(op.0);
    let p = pos(NodeId::ROOT, "a.md");
    check_refusal(
        &db,
        db.engine(),
        child(node, [op].into()),
        Code::NotADirectoryTargetParent,
        vec![TreePositions {
            node,
            base: p.clone(),
            current: p,
        }],
    );
}

#[test]
fn containment_before_state() {
    let db = Db::host();
    let node = NodeId(world().id("m1").0);
    let mut e = db.engine();
    for (i, head) in [OpId::from_u64(999), world().id("g1")]
        .into_iter()
        .enumerate()
    {
        let bad = receipt(run(&mut e, req("K", i as u8), &child(node, [head].into())));
        rejected(&bad, Code::UnknownBase, Detail::None);
        e = db.reopen(e);
        persisted(&e, &bad);
    }
    check_refusal(
        &db,
        e,
        child(node, [world().id("c0")].into()),
        Code::NodeNotInBase,
        vec![TreePositions {
            node,
            base: None,
            current: pos(NodeId::ROOT, "a.md"),
        }],
    );
}

#[test]
fn parent_unplaced() {
    for undo in [false, true] {
        let db = Db::host();
        let mut e = db.engine();
        let dir = committed(
            &mut e,
            1,
            &request(Command::DirCreate {
                parent: NodeId::ROOT,
                base: base(56),
                name: "ancestor",
            }),
        )
        .inline_ops[0]
            .id;
        let ancestor = NodeId(dir.0);
        let nested = committed(&mut e, 2, &child(ancestor, [dir].into())).inline_ops[0].id;
        let parent = NodeId(nested.0);
        let mut change = e.test_reader().at_cut(|cut| cut.op(dir)).unwrap().unwrap();
        change.intent = IntentId::from_u64(58);
        change.parents = [nested].into();
        change.auth_deps = Frontier::root();
        change.payload = if undo {
            Payload::Undo {
                target: IntentKey {
                    author: actor("P"),
                    intent: base(56).intent,
                },
            }
        } else {
            Payload::Move(TreeMove {
                child: NodeRef::Existing(ancestor),
                new_parent: NodeId::TRASH,
                name: "ancestor".into(),
            })
        };
        assert_eq!(
            deliver(&mut e, &signed(&change, "K")),
            Response::New(State::Admitted)
        );
        check_refusal(
            &db,
            e,
            child(parent, [nested].into()),
            Code::NodeNotPlacedParent,
            vec![
                TreePositions {
                    node: parent,
                    base: pos(ancestor, "sub"),
                    current: pos(ancestor, "sub"),
                },
                TreePositions {
                    node: ancestor,
                    base: pos(NodeId::ROOT, "ancestor"),
                    current: if undo {
                        None
                    } else {
                        pos(NodeId::TRASH, "ancestor")
                    },
                },
            ],
        );
    }
    let db = Db::host();
    check_refusal(
        &db,
        db.engine(),
        child(NodeId::TRASH, Frontier::root()),
        Code::NodeNotPlacedParent,
        vec![TreePositions {
            node: NodeId::TRASH,
            base: None,
            current: None,
        }],
    );
}

#[test]
fn name_exists_lists_holders() {
    let db = Db::host();
    let mut e = db.engine();
    let mut peer = world().get("m1").op.clone();
    peer.intent = IntentId::from_u64(42);
    let copy = signed(&peer, "D1");
    assert_eq!(deliver(&mut e, &copy), Response::New(State::Admitted));
    let original = world().id("m1");
    let request = request(Command::DocCreate {
        parent: NodeId::ROOT,
        base: CommandBase {
            base: [original].into(),
            ..base(3)
        },
        name: "a.md",
    });
    check_refusal(
        &db,
        e,
        request,
        Code::NameExists,
        vec![
            TreePositions {
                node: NodeId(original.0),
                base: pos(NodeId::ROOT, "a.md"),
                current: pos(NodeId::ROOT, "a.md"),
            },
            TreePositions {
                node: NodeId(id(&copy).0),
                base: None,
                current: pos(NodeId::ROOT, "a.md"),
            },
        ],
    );
}
