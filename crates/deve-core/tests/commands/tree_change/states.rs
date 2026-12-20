use super::*;

#[test]
fn node_and_destination_under_trash() {
    let (mut c, a, d, n, b) = setup();
    c.change(d, TRASH, "D");
    c.reject(mv(b, n, d), Code::NodeNotPlacedDst, &[d]);
    c.change(a, TRASH, "A");
    c.reject(mv(b, n, d), Code::NodeNotPlacedNode, &[n, a]);
    c.reject(rename(b, n, "y"), Code::NodeNotPlacedNode, &[n, a]);
    c.achieved(delete(b, n));
    c.achieved(mv(b, n, TRASH));
}

/// One file comes out of a trashed directory, and the directory stays there.
#[test]
fn restore_out_of_a_trashed_directory() {
    let (mut c, a, d, n, _) = setup();
    let left = c.doc(a, "left");
    c.change(a, TRASH, "A");
    let b = c.head;
    c.reject(restore(b, n, a), Code::NodeNotPlacedDst, &[a]);
    let mut c = c.apply(restore(b, n, d), n, d, "x");
    assert_eq!(resolve(&mut c.e, ROOT, &["D", "x"]), n);
    assert_eq!(resolve(&mut c.e, TRASH, &["A"]), a);
    assert_eq!(resolve(&mut c.e, TRASH, &["A", "left"]), left);
}

#[test]
fn restore_to_a_trashed_parent_or_to_trash() {
    let (mut c, a, d, n, _) = setup();
    c.change(a, TRASH, "A");
    c.change(n, TRASH, "x");
    let b = c.head;
    c.reject(restore(b, n, TRASH), Code::NodeNotPlacedDst, &[TRASH]);
    // Back in its directory, and as hidden as before.
    c.change(n, a, "x");
    c.reject(restore(b, n, a), Code::NodeNotPlacedDst, &[a]);
    c.apply(restore(b, n, d), n, d, "x");
}

#[test]
fn directory_concurrently_restored() {
    let (mut c, a, d, n, _) = setup();
    c.change(a, TRASH, "A");
    let b = c.head;
    c.change(a, ROOT, "A");
    c.achieved(restore(b, n, a));
    c.reject(restore(b, n, d), Code::NodeChangedParent, &[n]);
}

#[test]
fn concurrently_restored() {
    let (mut c, a, d, n, _) = setup();
    c.change(n, TRASH, "x");
    let b = c.head;
    c.change(n, a, "x");
    c.reject(restore(b, n, d), Code::NodeChangedParent, &[n]);
    c.achieved(restore(b, n, a));
}

#[test]
fn creation_undone_in_c_then_both_then_b() {
    let (mut c, _, d, n, b) = setup();
    let undone = c.undo(n);
    for cmd in [
        rename(b, n, "y"),
        mv(b, n, d),
        rename(undone, n, "y"),
        mv(undone, n, d),
    ] {
        c.reject(cmd, Code::NodeNotPlacedNode, &[n]);
    }
    for cmd in [delete(b, n), mv(b, n, TRASH)] {
        c.reject(cmd, Code::NodeChangedParent, &[n]);
    }
    for cmd in [delete(undone, n), mv(undone, n, TRASH)] {
        c.reject(cmd, Code::NodeNotPlacedNode, &[n]);
    }
    c.reject(restore(undone, n, d), Code::NotTrashedInBase, &[n]);
    c.peer(Payload::Revert {
        targets: vec![undone],
    });
    c.reject(rename(undone, n, "y"), Code::NodeChangedName, &[n]);
    for cmd in [mv(undone, n, d), delete(undone, n), mv(undone, n, TRASH)] {
        c.reject(cmd, Code::NodeChangedParent, &[n]);
    }
    c.achieved(rename(undone, n, "x"));
}

#[test]
fn restore_to_unplaced_destination() {
    let (mut c, _, d, n, _) = setup();
    c.change(n, TRASH, "x");
    let b = c.head;
    c.undo(d);
    c.reject(restore(b, n, d), Code::NodeNotPlacedDst, &[d]);
    c.undo(n);
    // Undoing creation leaves the later, effective move intact.
    c.reject(restore(b, n, d), Code::NodeNotPlacedDst, &[d]);
    c.undo(NodeId(b.0));
    c.reject(restore(b, n, d), Code::NodeChangedParent, &[n]);
}

#[test]
fn unplaced_ancestor_still_allows_delete() {
    for via_move in [false, true] {
        let (mut c, a, d, n, b) = setup();
        c.undo(a);
        c.reject(mv(b, n, d), Code::NodeNotPlacedNode, &[n, a]);
        c.reject(rename(b, n, "y"), Code::NodeNotPlacedNode, &[n, a]);
        c.reject(mv(b, d, a), Code::NodeNotPlacedDst, &[a]);
        let cmd = if via_move {
            mv(b, n, TRASH)
        } else {
            delete(b, n)
        };
        c.apply(cmd, n, TRASH, "x");
    }
}

#[test]
fn descendants_gained_only_including_subtrees() {
    let (mut c, a, d, n, _) = setup();
    let inside = c.dir(d, "dir");
    let nested = c.doc(inside, "deep");
    let b = c.head;
    c.change(n, ROOT, "left");
    c.change(d, a, "D");
    let new = c.doc(a, "new");
    for cmd in [delete(b, a), mv(b, a, TRASH)] {
        c.reject(cmd, Code::DescendantsChanged, &[a, d, inside, nested, new]);
    }
}

#[test]
fn gained_under_a_directory_without_a_position() {
    let (mut c, a, _, _, _) = setup();
    let b = c.undo(a);
    for cmd in [delete(b, a), mv(b, a, TRASH)] {
        c.reject(cmd, Code::NodeNotPlacedNode, &[a]);
    }
    // A peer may still place a node there (1b-undo V4).
    let new = c.doc(a, "new");
    for cmd in [delete(b, a), mv(b, a, TRASH)] {
        c.reject(cmd, Code::DescendantsChanged, &[a, new]);
    }
}

#[test]
fn source_under_trash_with_a_live_destination() {
    let (mut c, a, d, n, b) = setup();
    c.change(a, TRASH, "A");
    c.reject(mv(b, n, d), Code::NodeNotPlacedNode, &[n, a]);
}

/// D74: the node is back in the directory asked for, but that directory, or
/// one above it, has no position, so the node is still hidden.
#[test]
fn restored_into_a_directory_without_a_position() {
    let (mut c, a, d, n, _) = setup();
    c.change(n, TRASH, "x");
    let b = c.head;
    c.change(n, a, "x");
    c.achieved(restore(b, n, a));
    c.undo(a);
    c.reject(restore(b, n, a), Code::NodeNotPlacedDst, &[a]);
    c.reject(restore(b, n, d), Code::NodeChangedParent, &[n]);

    // The same, with the node in `TRASH` through its directory.
    let (mut c, a, _, n, _) = setup();
    c.change(a, TRASH, "A");
    let b = c.head;
    c.undo(NodeId(b.0));
    c.undo(a);
    c.reject(restore(b, n, a), Code::NodeNotPlacedDst, &[a]);

    // The destination and the directory above it have positions; the one above
    // both has none. The parent is compared before the destination's path.
    let (mut c, a, d, n, _) = setup();
    let middle = c.dir(a, "middle");
    let inner = c.dir(middle, "inner");
    c.change(n, TRASH, "x");
    let b = c.head;
    c.change(n, inner, "x");
    c.achieved(restore(b, n, inner));
    c.undo(a);
    c.reject(restore(b, n, inner), Code::NodeNotPlacedDst, &[inner, a]);
    for dst in [a, middle, d] {
        c.reject(restore(b, n, dst), Code::NodeChangedParent, &[n]);
    }

    // Without a position only in the base.
    let (mut c, a, _, n, _) = setup();
    let undone = c.undo(a);
    c.change(n, TRASH, "x");
    let b = c.head;
    c.peer(Payload::Revert {
        targets: vec![undone],
    });
    c.change(n, a, "x");
    c.achieved(restore(b, n, a));
}

/// On the proposal the node is restored into `d`, which then loses its
/// position there. On `MAIN` both keep theirs, and the node is in `a`.
#[test]
fn restored_on_the_proposal_only() {
    let on = support::branch("B");
    let (mut c, a, d, n, _) = setup();
    let main = snapshot(&mut c.e, At::Tip);
    c.on = on;
    c.change(n, TRASH, "x");
    let b = c.head;
    c.change(n, d, "x");
    c.reject(
        on_branch(restore(b, n, a), on),
        Code::NodeChangedParent,
        &[n],
    );
    c.achieved(on_branch(restore(b, n, d), on));
    c.undo(d);
    c.reject(
        on_branch(restore(b, n, d), on),
        Code::NodeNotPlacedDst,
        &[d],
    );
    assert_eq!(snapshot(&mut c.e, At::Tip), main);
}

#[test]
fn lost_descendant_is_safe() {
    let (mut c, a, d, n, b) = setup();
    c.change(n, d, "x");
    let mut reopened = c.apply(delete(b, a), a, TRASH, "A");
    assert_eq!(resolve(&mut reopened.e, ROOT, &["D", "x"]), n);
}

#[test]
fn every_duplicate_holder() {
    let (mut c, a, d, n, b) = setup();
    let first = c.doc(a, "z");
    let second = c.dir(a, "z");
    c.reject(rename(b, n, "z"), Code::NameExists, &[n, first, second]);
    let x = c.doc(d, "x");
    let y = c.dir(d, "x");
    c.reject(mv(b, n, d), Code::NameExists, &[n, x, y]);
    c.change(n, TRASH, "x");
    c.reject(restore(c.head, n, d), Code::NameExists, &[n, x, y]);
    c.change(n, d, "x");
    c.achieved(mv(b, n, d));
    c.achieved(rename(b, n, "x"));
}

#[test]
fn achieved_requires_grant_for_each_method() {
    let (mut c, a, d, n, b) = setup();
    c.change(n, TRASH, "x");
    let trash = c.head;
    c.change(n, d, "z");
    c.change(a, TRASH, "A");
    let commands = [
        rename(b, n, "z"),
        mv(b, n, d),
        delete(b, a),
        mv(b, a, TRASH),
        restore(trash, n, d),
    ];
    for cmd in &commands {
        c.achieved(cmd.clone());
    }
    let g = id(&fixture("gH"));
    let rv = admit(&mut c.e, &signed(&revoke(g), "R"));
    for cmd in commands {
        let got = c.send(&request(cmd));
        rejected(
            &got,
            Code::SigningRefusedRevoked,
            Detail::SigningRefused {
                reason: codec::SigningReason::Revoked,
                candidates: vec![codec::Candidate {
                    grant: g,
                    expires_at: None,
                    revocations: vec![rv],
                }],
            },
        );
    }
}

#[test]
fn lazy_tree_materialization() {
    let (mut c, _, _, n, b) = setup();
    let t = world().id("t0");
    // MAIN stays resident even with zero cache budget. Neither extra text nor a head
    // reached only through text should cause a tree materialization.
    let mut text = world().get("t0").op.clone();
    text.intent = base(900).intent;
    text.parents = [t].into();
    text.auth_deps = [b].into();
    let later = admit(&mut c.e, &signed(&text, "D1"));
    for heads in [Frontier::from([b, t]), [later].into()] {
        let reads = c.e.test_command_reads();
        let got = c.send(&request(Command::TreeRestore {
            node: n,
            base: CommandBase {
                base: heads,
                ..base(8)
            },
            dst: ROOT,
        }));
        assert!(
            matches!(got.state,ReceiptState::Rejected{ref code,..} if code==Code::NotTrashedInBase.name())
        );
        assert_eq!(
            c.e.test_command_reads().materializations - reads.materializations,
            0
        );
    }
    let reads = c.e.test_command_reads();
    c.reject(mv(world().id("m1"), n, ROOT), Code::NodeNotInBase, &[n]);
    assert_eq!(
        c.e.test_command_reads().materializations,
        reads.materializations
    );
    c.change(n, TRASH, "x");
    let reads = c.e.test_command_reads();
    c.achieved(delete(b, n));
    assert_eq!(
        c.e.test_command_reads().materializations - reads.materializations,
        0
    );
}

/// Both trees of a proposal's command are the proposal's, and `MAIN` keeps its
/// own. On the proposal the node has another name and parent than on `MAIN`.
#[test]
fn proposal_commands_read_the_proposals_trees() {
    let on = support::branch("B");
    for method in 0..4 {
        let (mut c, a, d, n, _) = setup();
        let main = snapshot(&mut c.e, At::Tip);
        c.on = on;
        c.change(n, if method == 3 { TRASH } else { d }, "z");
        let b = c.head;
        // So the base is stale.
        c.change(a, ROOT, "other");
        let (cmd, parent, name) = match method {
            0 => (rename(b, n, "w"), d, "w"),
            1 => (mv(b, n, ROOT), ROOT, "z"),
            2 => (delete(b, n), TRASH, "z"),
            _ => (restore(b, n, d), d, "z"),
        };
        let r = request(on_branch(cmd, on));
        let got = c.send(&r);
        assert_eq!(got.state, ReceiptState::Committed, "method {method}");
        let mut want = expected([c.head].into(), base(990).intent, n, parent, name);
        want.branch = on;
        assert_eq!(op(&c.e, got.inline_ops[0].id), want);
        assert_eq!(snapshot(&mut c.e, At::Tip), main);
    }
}

/// A `MAIN` op can reach a proposal's node through its `auth_deps`. The node is
/// then in the base's closure, and still not in the base's view.
#[test]
fn proposal_node_below_a_main_base() {
    let (mut c, a, _, n, b) = setup();
    c.on = support::branch("B");
    let hidden = c.dir(ROOT, "hidden");
    let mut text = world().get("t0").op.clone();
    text.intent = base(900).intent;
    text.parents = [world().id("t0")].into();
    text.auth_deps = [c.head].into();
    let m = admit(&mut c.e, &signed(&text, "D1"));
    (c.on, c.head) = (MAIN, b);
    for cmd in [
        rename(m, hidden, "y"),
        delete(m, hidden),
        restore(m, hidden, a),
        mv(m, n, hidden),
        create_under(m, hidden),
    ] {
        c.reject(cmd, Code::NodeNotInBase, &[hidden]);
    }
}

/// Without a usable clock a lease cannot be judged, so a change that already
/// holds gets no receipt either.
#[test]
fn achieved_needs_a_clock() {
    let g = signed(&grant(72, 10, Frontier::root()), "R");
    let db = Db::new(&[fixture("g1"), fixture("c0"), fixture("m1"), g]);
    let mut c = Case::open(db);
    let n = NodeId(c.head.0);
    let r = request(mv(c.head, n, ROOT));
    c.e.test_set_clock(Box::new(|| None));
    assert_eq!(
        run_in(&mut c.e, &c.s, [55; 16], &r),
        CommandSettlement::Unrecorded(Code::ClockUnavailable)
    );
    absent(&c.e, req("K", 55), &r);
    c.e.test_set_clock(Box::new(|| Some(1000)));
    c.achieved(mv(c.head, n, ROOT));
}
