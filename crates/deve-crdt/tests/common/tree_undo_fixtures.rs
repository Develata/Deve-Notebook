//! Tree undo fixtures: the rules v1 tree examples of `docs/work/1b-undo.md`
//! §6 (E6, E11, E12, E19's tree part), the two Lamport vectors of U14, and
//! the V1/V4 errors of §5, with the exact `nodes()`, `undone()` and
//! `control()` every tree replica must give.
//!
//! Owned by U0 (`docs/work/1b-b3.md`). Implementers must not edit the
//! expected outputs here. They were derived by hand from spec §4 and
//! `docs/work/1a-semantics.md` §3, never from an implementation.
//!
//! Conventions, besides those of `undo_fixtures`:
//!
//! - A creating move says `NodeRef::New`; the node's ID is
//!   `NodeId(move id.0)`, which for test ids is `NodeId::from_u64(id)`. No
//!   op uses id 0, which would be `ROOT`.
//! - Timestamps are `(lamport, id)` with `lamport(e) = 1 + max` over the
//!   parents, on the full tree DAG, control ops included (§4). The tree is
//!   the sorted replay of the moves that are not undone.

use super::order::delivery_orders;
use super::undo_fixtures::{A, B, H, control, key, op, parents, undone};
use deve_crdt::tree::{TreeEntry, TreeReplica};
use deve_crdt::{ControlState, ReplayError, UndoneOp};
use deve_model::{ActorId, IntentId, NodeId, NodeRef, TreeEvent, TreeMove, TreeOp};
use std::collections::BTreeMap;

/// The U9 output of a tree replica at one version.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TreeUndoOutput {
    /// Expected `nodes()`.
    pub nodes: BTreeMap<NodeId, TreeEntry>,
    /// Expected `undone()`.
    pub undone: Vec<UndoneOp>,
    /// Expected `control()`.
    pub control: Vec<ControlState>,
}

/// The output after applying the first `after` events of a fixture, in
/// list order.
pub struct TreeCheckpoint {
    /// Number of events applied, from the start of the list.
    pub after: usize,
    /// Output at that version.
    pub expected: TreeUndoOutput,
}

/// One tree undo fixture.
pub struct TreeUndoFixture {
    /// Name, with the spec locator.
    pub name: String,
    /// The events, listed in a causal order.
    pub events: Vec<TreeEvent>,
    /// Output after all events, in every causal delivery order.
    pub expected: TreeUndoOutput,
    /// Intermediate results, as prefixes of `events`.
    pub checkpoints: Vec<TreeCheckpoint>,
}

/// One tree validity fixture: a valid setup, a probe and its result. On
/// `Err` the replica must be unchanged.
pub struct TreeErrorFixture {
    /// Name, with the spec locator.
    pub name: String,
    /// Valid events, listed in a causal order.
    pub setup: Vec<TreeEvent>,
    /// The event under test.
    pub probe: TreeEvent,
    /// What `apply(probe)` returns.
    pub expected: Result<(), ReplayError>,
}

/// The node created by the `New` move with id `n`.
pub fn node(n: u64) -> NodeId {
    NodeId(op(n).0)
}

const ROOT: NodeId = NodeId::ROOT;
const TRASH: NodeId = NodeId::TRASH;

fn event(id: u64, author: u64, intent: u64, parent_ids: &[u64], op_: TreeOp) -> TreeEvent {
    TreeEvent {
        id: op(id),
        author: ActorId::from_u64(author),
        intent: IntentId::from_u64(intent),
        parents: parents(parent_ids),
        op: op_,
    }
}

/// A creating move: the node `node(id)` under `new_parent`.
pub fn create(
    id: u64,
    author: u64,
    intent: u64,
    parent_ids: &[u64],
    new_parent: NodeId,
    name: &str,
) -> TreeEvent {
    let m = TreeMove {
        child: NodeRef::New(deve_model::NodeKind::Dir),
        new_parent,
        name: name.to_owned(),
    };
    event(id, author, intent, parent_ids, TreeOp::Move(m))
}

/// A move of the existing node `child`.
pub fn mv(
    id: u64,
    author: u64,
    intent: u64,
    parent_ids: &[u64],
    child: NodeId,
    new_parent: NodeId,
    name: &str,
) -> TreeEvent {
    let m = TreeMove {
        child: NodeRef::Existing(child),
        new_parent,
        name: name.to_owned(),
    };
    event(id, author, intent, parent_ids, TreeOp::Move(m))
}

/// A tree `Undo` of `(target_author, target_intent)`.
pub fn tree_undo(
    id: u64,
    author: u64,
    intent: u64,
    parent_ids: &[u64],
    target_author: u64,
    target_intent: u64,
) -> TreeEvent {
    let target = key(target_author, target_intent);
    event(id, author, intent, parent_ids, TreeOp::Undo { target })
}

/// A tree `Revert` of `targets`, in the order given.
pub fn tree_revert(
    id: u64,
    author: u64,
    intent: u64,
    parent_ids: &[u64],
    targets: &[u64],
) -> TreeEvent {
    let targets = targets.iter().map(|&t| op(t)).collect();
    event(id, author, intent, parent_ids, TreeOp::Revert { targets })
}

/// `nodes()` from `(node, parent, name)` triples.
pub fn nodes(list: &[(NodeId, NodeId, &str)]) -> BTreeMap<NodeId, TreeEntry> {
    list.iter()
        .map(|&(n, parent, name)| {
            (
                n,
                TreeEntry {
                    parent,
                    name: name.to_owned(),
                },
            )
        })
        .collect()
}

fn out(
    nodes: BTreeMap<NodeId, TreeEntry>,
    undone: Vec<UndoneOp>,
    control: Vec<ControlState>,
) -> TreeUndoOutput {
    TreeUndoOutput {
        nodes,
        undone,
        control,
    }
}

fn at(after: usize, expected: TreeUndoOutput) -> TreeCheckpoint {
    TreeCheckpoint { after, expected }
}

/// All rules v1 tree undo fixtures.
pub fn tree_undo_fixtures() -> Vec<TreeUndoFixture> {
    let mut v = Vec::new();
    let (x, y, p, z) = (node(1), node(2), node(1), node(2));

    // E6. cx (1) and cy (2) create x and y under ROOT, lamport 1 and 2.
    // m1 (3, A, k1 = (A, 3)) moves x under y at {cy}: ts (3, 3). m2 (4, B,
    // k2 = (B, 4)) moves y under x at {cy}, concurrent: ts (3, 4), larger.
    // Replay cx, cy, m1, m2: m2 would make y a child of its descendant x, so
    // it is skipped: x → y, y → ROOT. u (5) undoes k1 at {m1}. Filtered
    // replay cx, cy, m2: x is under ROOT, so y → x passes: x → ROOT,
    // y → x.
    v.push(TreeUndoFixture {
        name: "E6: undoing a move unblocks a move skipped as a cycle".into(),
        events: vec![
            create(1, A, 1, &[], ROOT, "x"),
            create(2, A, 2, &[1], ROOT, "y"),
            mv(3, A, 3, &[2], x, y, "x"),
            mv(4, B, 4, &[2], y, x, "y"),
            tree_undo(5, A, 90, &[3], A, 3),
        ],
        expected: out(
            nodes(&[(x, ROOT, "x"), (y, x, "y")]),
            undone(&[(3, &[5])]),
            control(&[(5, A, &[3])]),
        ),
        checkpoints: vec![at(
            4,
            out(nodes(&[(x, y, "x"), (y, ROOT, "y")]), vec![], vec![]),
        )],
    });

    // E11. cp (1, (A, 1)) creates p; c (2, (A, 2)) creates x under ROOT
    // named "x"; m (3, (A, 3)) moves Existing(x) under p named "moved".
    // u (4) undoes (A, 2): covers c. Filtered replay cp, m: x has no entry
    // yet, so m creates it under p: x → p "moved" (the same as before the
    // undo, where m overrode c).
    v.push(TreeUndoFixture {
        name: "E11: undo of a creating move; a later move places the node".into(),
        events: vec![
            create(1, A, 1, &[], ROOT, "p"),
            create(2, A, 2, &[1], ROOT, "x"),
            mv(3, A, 3, &[2], node(2), p, "moved"),
            tree_undo(4, A, 90, &[3], A, 2),
        ],
        expected: out(
            nodes(&[(p, ROOT, "p"), (node(2), p, "moved")]),
            undone(&[(2, &[4])]),
            control(&[(4, A, &[2])]),
        ),
        checkpoints: vec![
            at(
                2,
                out(
                    nodes(&[(p, ROOT, "p"), (node(2), ROOT, "x")]),
                    vec![],
                    vec![],
                ),
            ),
            at(
                3,
                out(
                    nodes(&[(p, ROOT, "p"), (node(2), p, "moved")]),
                    vec![],
                    vec![],
                ),
            ),
        ],
    });
    // E11 variant: m requests x → x. Before the undo it is skipped as a
    // self-move, so x stays under ROOT. After the undo, m is still a
    // self-move (c = p in do_op) and is skipped again: x has no entry.
    v.push(TreeUndoFixture {
        name: "E11 variant: the later move is a self-move, so x has no entry".into(),
        events: vec![
            create(1, A, 1, &[], ROOT, "p"),
            create(2, A, 2, &[1], ROOT, "x"),
            mv(3, A, 3, &[2], node(2), node(2), "self"),
            tree_undo(4, A, 90, &[3], A, 2),
        ],
        expected: out(
            nodes(&[(p, ROOT, "p")]),
            undone(&[(2, &[4])]),
            control(&[(4, A, &[2])]),
        ),
        checkpoints: vec![at(
            3,
            out(
                nodes(&[(p, ROOT, "p"), (node(2), ROOT, "x")]),
                vec![],
                vec![],
            ),
        )],
    });

    // E12. c (1, K = (A, 1)) creates x under ROOT; z (2, J = (A, 2))
    // creates z under x. u (3) undoes K. Filtered replay: z → x only; x has
    // no entry, and z is not an ancestor of x, so z → x is listed.
    v.push(TreeUndoFixture {
        name: "E12: a child of an unplaced node stays listed".into(),
        events: vec![
            create(1, A, 1, &[], ROOT, "x"),
            create(2, A, 2, &[1], x, "z"),
            tree_undo(3, A, 90, &[2], A, 1),
        ],
        expected: out(
            nodes(&[(z, x, "z")]),
            undone(&[(1, &[3])]),
            control(&[(3, A, &[1])]),
        ),
        checkpoints: vec![at(
            2,
            out(nodes(&[(x, ROOT, "x"), (z, x, "z")]), vec![], vec![]),
        )],
    });
    // E12 variant: z is also in K and the undo saw it: u covers both, the
    // filtered replay is empty.
    v.push(TreeUndoFixture {
        name: "E12 variant: both moves in the undone intent".into(),
        events: vec![
            create(1, A, 1, &[], ROOT, "x"),
            create(2, A, 1, &[1], x, "z"),
            tree_undo(3, A, 90, &[2], A, 1),
        ],
        expected: out(
            nodes(&[]),
            undone(&[(1, &[3]), (2, &[3])]),
            control(&[(3, A, &[1, 2])]),
        ),
        checkpoints: vec![],
    });

    // U14 Lamport vector 1: c → U(c) → R(U) → m and c → n. c (1) creates
    // the node named "c"; U (2) undoes c's intent; R (3) reverts U; m (4)
    // renames it "m" at {R}; n (5) renames it "n" at {c}. Full-DAG lamport:
    // c 1, U 2, R 3, m 4, n 2. U is cancelled, so no move is undone; replay
    // c (1,1), n (2,5), m (4,4): the name is "m". (On the filtered DAG m
    // and n both have lamport 2 and n, the larger id, would give "n".)
    let c = node(1);
    v.push(TreeUndoFixture {
        name: "U14 Lamport vector 1: c -> U(c) -> R(U) -> m and c -> n".into(),
        events: vec![
            create(1, A, 1, &[], ROOT, "c"),
            tree_undo(2, H, 90, &[1], A, 1),
            tree_revert(3, H, 91, &[2], &[2]),
            mv(4, A, 2, &[3], c, ROOT, "m"),
            mv(5, B, 3, &[1], c, ROOT, "n"),
        ],
        expected: out(
            nodes(&[(c, ROOT, "m")]),
            vec![],
            control(&[(2, H, &[]), (3, H, &[1])]),
        ),
        checkpoints: vec![
            at(
                2,
                out(nodes(&[]), undone(&[(1, &[2])]), control(&[(2, H, &[1])])),
            ),
            at(
                3,
                out(
                    nodes(&[(c, ROOT, "c")]),
                    vec![],
                    control(&[(2, H, &[]), (3, H, &[1])]),
                ),
            ),
        ],
    });

    // U14 Lamport vector 2: c → d → m and c → n, only d undone. c (1)
    // creates the node "c"; d (2, (A, 2)) renames it "d"; m (3) renames it
    // "m" at {d}; n (4, B) renames it "n" at {c}; u (5) undoes (A, 2) at
    // {m, n}, an ancestor of neither. Full-DAG lamport: c 1, d 2, m 3, n 2.
    // Replay without d: c (1,1), n (2,4), m (3,3): "m". (A mutant that
    // contracts the undone d gives m lamport 2, so n (2,4) replays last:
    // "n".)
    v.push(TreeUndoFixture {
        name: "U14 Lamport vector 2: c -> d -> m and c -> n, d undone".into(),
        events: vec![
            create(1, A, 1, &[], ROOT, "c"),
            mv(2, A, 2, &[1], c, ROOT, "d"),
            mv(3, A, 3, &[2], c, ROOT, "m"),
            mv(4, B, 4, &[1], c, ROOT, "n"),
            tree_undo(5, H, 90, &[3, 4], A, 2),
        ],
        expected: out(
            nodes(&[(c, ROOT, "m")]),
            undone(&[(2, &[5])]),
            control(&[(5, H, &[2])]),
        ),
        checkpoints: vec![at(4, out(nodes(&[(c, ROOT, "m")]), vec![], vec![]))],
    });

    // E19, tree part, with one tree move in K = (A, 5): cp (31, (B, 1))
    // creates p; t (32, K) creates k; u (33) undoes K with the undoer's
    // intent 95 shared with the two text Undos: covers t, k has no entry.
    // Without t, the same Undo is EmptyUndo (`tree_undo_errors`).
    v.push(TreeUndoFixture {
        name: "E19: multi-document intent with one tree move".into(),
        events: vec![
            create(31, B, 1, &[], ROOT, "p"),
            create(32, A, 5, &[31], ROOT, "k"),
            tree_undo(33, A, 95, &[32], A, 5),
        ],
        expected: out(
            nodes(&[(node(31), ROOT, "p")]),
            undone(&[(32, &[33])]),
            control(&[(33, A, &[32])]),
        ),
        checkpoints: vec![at(
            2,
            out(
                nodes(&[(node(31), ROOT, "p"), (node(32), ROOT, "k")]),
                vec![],
                vec![],
            ),
        )],
    });

    v
}

/// Tree V1 and V4 errors (spec §5) and their non-errors. Every probe has a
/// single fault and all of its parents present.
pub fn tree_undo_errors() -> Vec<TreeErrorFixture> {
    let mut v = Vec::new();
    let x = node(1);
    let cx = || create(1, A, 1, &[], ROOT, "x");
    let fixture = |name: &str, setup, probe, expected| TreeErrorFixture {
        name: name.to_owned(),
        setup,
        probe,
        expected,
    };

    v.push(fixture(
        "E19 / V1 EmptyUndo: a tree Undo of an intent with no tree move",
        vec![create(31, B, 1, &[], ROOT, "p")],
        tree_undo(33, A, 95, &[31], A, 5),
        Err(ReplayError::EmptyUndo(op(33))),
    ));
    v.push(fixture(
        "V1 EmptyUndo: the intent's only move is concurrent",
        vec![cx(), create(2, A, 2, &[], ROOT, "y")],
        tree_undo(3, A, 90, &[1], A, 2),
        Err(ReplayError::EmptyUndo(op(3))),
    ));
    v.push(fixture(
        "V1 InvalidRevert: empty tree target list",
        vec![cx(), tree_undo(2, A, 90, &[1], A, 1)],
        tree_revert(3, A, 91, &[2], &[]),
        Err(ReplayError::InvalidRevert(op(3))),
    ));
    v.push(fixture(
        "V1 InvalidRevert: the tree target is a move",
        vec![cx(), tree_undo(2, A, 90, &[1], A, 1)],
        tree_revert(3, A, 91, &[2], &[1]),
        Err(ReplayError::InvalidRevert(op(3))),
    ));

    v.push(fixture(
        "V4 UnknownNode: Existing child that no move created",
        vec![cx()],
        mv(2, A, 2, &[1], node(99), ROOT, "q"),
        Err(ReplayError::UnknownNode {
            event: op(2),
            node: node(99),
        }),
    ));
    v.push(fixture(
        "V4 UnknownNode: Existing child created concurrently, not in the past",
        vec![cx(), create(2, A, 2, &[], ROOT, "y")],
        mv(3, A, 3, &[1], node(2), ROOT, "y2"),
        Err(ReplayError::UnknownNode {
            event: op(3),
            node: node(2),
        }),
    ));
    v.push(fixture(
        "V4 UnknownNode: Existing child named by a non-creating move's id",
        vec![cx(), mv(2, A, 2, &[1], x, ROOT, "x2")],
        mv(3, A, 3, &[2], node(2), ROOT, "q"),
        Err(ReplayError::UnknownNode {
            event: op(3),
            node: node(2),
        }),
    ));
    v.push(fixture(
        "V4 UnknownNode: new_parent that no move created",
        vec![cx()],
        create(2, A, 2, &[1], node(99), "q"),
        Err(ReplayError::UnknownNode {
            event: op(2),
            node: node(99),
        }),
    ));
    v.push(fixture(
        "V4 UnknownNode: new_parent created concurrently, not in the past",
        vec![cx(), create(2, A, 2, &[], ROOT, "y")],
        create(3, A, 3, &[1], node(2), "q"),
        Err(ReplayError::UnknownNode {
            event: op(3),
            node: node(2),
        }),
    ));
    v.push(fixture(
        "V4: an Existing node whose creation is undone is still known",
        vec![cx(), tree_undo(2, A, 90, &[1], A, 1)],
        mv(3, A, 3, &[2], x, ROOT, "x"),
        Ok(()),
    ));
    v.push(fixture(
        "V4: TRASH is a valid new_parent",
        vec![cx()],
        mv(2, A, 2, &[1], x, TRASH, "x"),
        Ok(()),
    ));
    v.push(fixture(
        "V4: a node created in the past is a valid new_parent",
        vec![cx()],
        create(2, A, 2, &[1], x, "q"),
        Ok(()),
    ));
    v
}

fn output<R: TreeReplica>(replica: &R) -> TreeUndoOutput {
    out(replica.nodes(), replica.undone(), replica.control())
}

/// Runs every tree undo fixture in its list order, in up to `limit` causal
/// delivery orders, and at every checkpoint.
pub fn check_tree_undo_fixtures<R: TreeReplica>(limit: usize) {
    for f in tree_undo_fixtures() {
        let mut orders = delivery_orders(&f.events, limit);
        orders.push((0..f.events.len()).collect());
        for order in orders {
            let mut replica = R::default();
            for &i in &order {
                replica
                    .apply(&f.events[i])
                    .unwrap_or_else(|e| panic!("{}: order {order:?}: {e}", f.name));
            }
            assert_eq!(output(&replica), f.expected, "{}: order {order:?}", f.name);
        }
        for cp in &f.checkpoints {
            let mut replica = R::default();
            for e in &f.events[..cp.after] {
                replica
                    .apply(e)
                    .unwrap_or_else(|err| panic!("{}: after {}: {err}", f.name, cp.after));
            }
            assert_eq!(
                output(&replica),
                cp.expected,
                "{}: after {} events",
                f.name,
                cp.after
            );
        }
    }
}

/// Runs every tree validity fixture; an error must leave the output
/// unchanged.
pub fn check_tree_undo_errors<R: TreeReplica>() {
    for f in tree_undo_errors() {
        let mut replica = R::default();
        for e in &f.setup {
            replica
                .apply(e)
                .unwrap_or_else(|err| panic!("{}: setup: {err}", f.name));
        }
        let before = output(&replica);
        let got = replica.apply(&f.probe);
        assert_eq!(got, f.expected, "{}", f.name);
        if got.is_err() {
            assert_eq!(output(&replica), before, "{}: state changed", f.name);
        }
    }
}
