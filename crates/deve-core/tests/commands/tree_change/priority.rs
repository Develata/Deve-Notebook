//! Competing failures, in S2 §2.5 order. Each rejection compares the whole
//! position detail and checks the unchanged tree through a separate read.
use super::*;

#[test]
fn unknown_before_missing() {
    let (mut c, a, d, n, _) = setup();
    let bad = OpId::from_u64(404);
    for cmd in [
        create_under(bad, a),
        rename(bad, n, "x"),
        mv(bad, n, d),
        delete(bad, n),
        mv(bad, n, TRASH),
        restore(bad, n, d),
    ] {
        c.reject(cmd, Code::UnknownBase, &[]);
    }
}

#[test]
fn missing_before_base_and_current() {
    let (mut c, a, d, n, b) = setup();
    let early = world().id("m1");
    let absent = c.dir(ROOT, "late");
    c.change(n, TRASH, "x");
    for cmd in [
        create_under(early, a),
        rename(early, n, "x"),
        mv(early, n, d),
        delete(early, n),
        mv(early, n, TRASH),
        restore(early, n, d),
    ] {
        let first = if matches!(cmd, Command::DirCreate { .. }) {
            a
        } else {
            n
        };
        c.reject(cmd, Code::NodeNotInBase, &[first]);
    }
    // The node is live in B but in TRASH now. A missing destination
    // precedes both NotTrashedInBase and NodeNotPlaced.
    for cmd in [mv(b, n, absent), restore(b, n, absent)] {
        c.reject(cmd, Code::NodeNotInBase, &[absent]);
    }
    c.reject(
        mv(b, n, NodeId(world().id("g1").0)),
        Code::NodeNotInBase,
        &[NodeId(world().id("g1").0)],
    );
}

#[test]
fn create_placement_before_kind_and_name() {
    let (mut c, a, _, n, b) = setup();
    c.change(a, TRASH, "A");
    c.reject(create_under(b, n), Code::NodeNotPlacedParent, &[n, a]);
    c.reject(create_under(b, a), Code::NodeNotPlacedParent, &[a]);
}

#[test]
fn rename_placement_before_achieved() {
    let (mut c, _, _, n, b) = setup();
    c.change(n, TRASH, "z");
    c.reject(rename(b, n, "z"), Code::NodeNotPlacedNode, &[n]);
    c.reject(rename(b, n, "y"), Code::NodeNotPlacedNode, &[n]);
}

#[test]
fn rename_achieved_before_changed() {
    let (mut c, a, _, n, b) = setup();
    c.change(n, a, "z");
    c.doc(a, "z");
    c.achieved(rename(b, n, "z"));
}

#[test]
fn rename_changed_before_duplicate() {
    let (mut c, a, _, n, b) = setup();
    c.change(n, a, "z");
    c.doc(a, "y");
    c.reject(rename(b, n, "y"), Code::NodeChangedName, &[n]);
}

#[test]
fn move_node_before_destination() {
    let (mut c, a, d, n, b) = setup();
    c.change(a, TRASH, "A");
    c.change(d, TRASH, "D");
    c.reject(mv(b, n, d), Code::NodeNotPlacedNode, &[n, a]);
    c.reject(mv(b, n, a), Code::NodeNotPlacedNode, &[n, a]);
}

#[test]
fn move_destination_placement_before_kind() {
    let (mut c, a, d, n, b) = setup();
    c.change(a, TRASH, "A");
    c.reject(mv(b, d, n), Code::NodeNotPlacedDst, &[n, a]);
}

#[test]
fn move_destination_before_changed_parent() {
    let (mut c, a, d, n, b) = setup();
    c.change(d, a, "D");
    c.reject(mv(b, d, n), Code::NotADirectoryTargetDst, &[n]);
    c.change(n, TRASH, "x");
    c.reject(mv(b, d, n), Code::NodeNotPlacedDst, &[n]);
}

#[test]
fn move_achieved_before_changed_parent() {
    let (mut c, _, d, n, b) = setup();
    c.change(n, d, "x");
    c.achieved(mv(b, n, d));
}

#[test]
fn move_parent_before_cycle() {
    let (mut c, a, d, _, b) = setup();
    let other = c.dir(ROOT, "E");
    c.change(a, other, "A");
    c.change(d, a, "D");
    c.reject(mv(b, a, d), Code::NodeChangedParent, &[a]);
}

#[test]
fn move_cycle_before_duplicate() {
    let (mut c, a, d, _, b) = setup();
    c.change(d, a, "D");
    c.doc(d, "A");
    c.reject(mv(b, a, d), Code::WouldCreateCycle, &[a, d]);
    c.reject(mv(b, a, a), Code::WouldCreateCycle, &[a]);
    let deep = c.dir(d, "deep");
    c.reject(mv(c.head, a, deep), Code::WouldCreateCycle, &[a, deep]);
}

/// The duplicate is judged where and as the node is now.
#[test]
fn duplicate_in_the_current_parent_under_the_current_name() {
    let (mut c, _, d, n, b) = setup();
    c.change(n, d, "x");
    let holder = c.doc(d, "y");
    c.reject(rename(b, n, "y"), Code::NameExists, &[n, holder]);

    let (mut c, a, d, n, b) = setup();
    c.change(n, a, "z");
    let holder = c.doc(d, "z");
    c.reject(mv(b, n, d), Code::NameExists, &[n, holder]);
}

#[test]
fn delete_trash_before_fields() {
    let (mut c, a, _, n, b) = setup();
    c.change(n, a, "changed");
    c.change(a, TRASH, "renamed");
    for node in [n, a] {
        c.achieved(delete(b, node));
        c.achieved(mv(b, node, TRASH));
    }
}

#[test]
fn delete_parent_before_name() {
    let (mut c, a, d, _, b) = setup();
    c.change(a, d, "renamed");
    for cmd in [delete(b, a), mv(b, a, TRASH)] {
        c.reject(cmd, Code::NodeChangedParent, &[a]);
    }
}

#[test]
fn delete_name_before_descendants() {
    let (mut c, a, _, _, b) = setup();
    c.change(a, ROOT, "renamed");
    c.dir(a, "new");
    for cmd in [delete(b, a), mv(b, a, TRASH)] {
        c.reject(cmd, Code::NodeChangedName, &[a]);
    }
}

#[test]
fn restore_base_before_current() {
    let (mut c, _, d, n, b) = setup();
    c.reject(restore(b, n, d), Code::NotTrashedInBase, &[n]);
    c.change(n, d, "x");
    c.reject(restore(b, n, d), Code::NotTrashedInBase, &[n]);
    c.change(n, TRASH, "x");
    c.change(d, TRASH, "D");
    c.reject(restore(b, n, d), Code::NotTrashedInBase, &[n]);
}

#[test]
fn restore_parent_before_destination() {
    let (mut c, a, d, n, _) = setup();
    c.change(n, TRASH, "x");
    let b = c.head;
    c.change(n, d, "x");
    c.change(a, TRASH, "A");
    c.reject(restore(b, n, a), Code::NodeChangedParent, &[n]);
    c.achieved(restore(b, n, d));
    // Trashed again, with its new directory.
    c.change(d, TRASH, "D");
    c.reject(restore(b, n, d), Code::NodeNotPlacedDst, &[d]);
}

#[test]
fn restore_placement_before_kind_and_duplicate() {
    let (mut c, a, d, n, _) = setup();
    c.change(d, TRASH, "D");
    let b = c.head;
    c.reject(restore(b, d, n), Code::NotADirectoryTargetDst, &[n]);
    c.doc(a, "D");
    c.change(a, TRASH, "A");
    c.reject(restore(b, d, n), Code::NodeNotPlacedDst, &[n, a]);
    c.reject(restore(b, d, a), Code::NodeNotPlacedDst, &[a]);
    c.reject(restore(b, d, d), Code::NodeNotPlacedDst, &[d]);
}

#[test]
fn fields_before_authorization() {
    let (mut c, a, d, n, b) = setup();
    let holder = c.doc(a, "y");
    let dst_holder = c.doc(d, "x");
    let new = c.dir(d, "new");
    let g = id(&fixture("gH"));
    admit(&mut c.e, &signed(&revoke(g), "R"));
    c.reject(create_under(b, a), Code::NameExists, &[n]);
    c.reject(rename(b, n, "y"), Code::NameExists, &[n, holder]);
    c.reject(mv(b, n, d), Code::NameExists, &[n, dst_holder]);
    for cmd in [delete(b, d), mv(b, d, TRASH)] {
        c.reject(cmd, Code::DescendantsChanged, &[d, dst_holder, new]);
    }
    c.change(n, TRASH, "x");
    c.reject(restore(c.head, n, d), Code::NameExists, &[n, dst_holder]);
}

#[test]
fn authorization_before_g9() {
    let g = signed(&grant(72, 10, Frontier::root()), "R");
    let db = Db::new(&[fixture("g1"), fixture("c0"), fixture("m1"), g.clone()]);
    let mut c = Case::open(db);
    let n = NodeId(c.head.0);
    let tip = snapshot(&mut c.e, At::Tip);
    let r = request(rename(c.head, n, "other"));
    c.e.test_set_chunk_bound(1);
    c.e.test_set_clock(Box::new(|| None));
    let count = signatures();
    assert_eq!(
        run_in(&mut c.e, &c.s, [55; 16], &r),
        CommandSettlement::Unrecorded(Code::ClockUnavailable)
    );
    absent(&c.e, req("K", 55), &r);
    c.e.test_set_clock(Box::new(|| Some(10000)));
    let got = receipt(run_in(&mut c.e, &c.s, [55; 16], &r));
    rejected(
        &got,
        Code::SigningRefusedLeaseExpired,
        Detail::SigningRefused {
            reason: codec::SigningReason::LeaseExpired,
            candidates: vec![codec::Candidate {
                grant: id(&g),
                expires_at: Some(10),
                revocations: vec![],
            }],
        },
    );
    assert_eq!(signatures(), count);
    persisted(&c.e, &got);
    assert_eq!(snapshot(&mut c.e, At::Tip), tip);
}

#[test]
fn g9_before_signing_including_create() {
    let (mut c, a, _, n, b) = setup();
    let mut peer = world().get("m1").op.clone();
    peer.intent = base(401).intent;
    let sibling = admit(&mut c.e, &signed(&peer, "D1"));
    let tip = snapshot(&mut c.e, At::Tip);
    let mut want = expected([b, sibling].into(), base(990).intent, n, a, "yz");
    for cmd in [rename(b, n, "yz"), create_under(b, ROOT)] {
        if matches!(cmd, Command::DirCreate { .. }) {
            want.payload = Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Dir),
                new_parent: ROOT,
                name: "x".into(),
            });
        }
        let size = encode(&want).len();
        c.e.test_set_chunk_bound(size - 1);
        let got = c.send(&request(cmd));
        rejected(
            &got,
            Code::BaseNotRepresentable,
            Detail::BaseNotRepresentable {
                dag: Target::Tree,
                exact_parent_count: 2,
                required_bytes: size as u64,
                limit: size as u64 - 1,
            },
        );
        assert_eq!(snapshot(&mut c.e, At::Tip), tip);
    }
    // A body of exactly the limit fits.
    c.e.test_set_chunk_bound(encode(&want).len());
    let got = c.send(&request(create_under(b, ROOT)));
    assert_eq!(got.state, ReceiptState::Committed);
}
