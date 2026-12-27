//! Tests for the move-op tree: W3 (`docs/work/1a.md`) and U3
//! (`docs/work/1b-b3.md`: undo, redo and V4). Owned by U3.
//!
//! The oracle is [`definitional`], written here from the definitional
//! semantics of `docs/work/1b-undo.md` §2 and §4 and
//! `docs/work/1a-semantics.md` §3, independent of `MoveTree`'s code:
//!
//! - replay pasts as explicit closure sets;
//! - covering from those sets, effectiveness in reverse topological order
//!   (rules v1: a control op is effective iff no effective `Revert` lists
//!   it);
//! - Lamport numbers on the full tree DAG, control ops and undone moves
//!   included;
//! - the moves that are not undone, sorted by `(lamport, id)`, each run
//!   through `do_op` with no undo or redo.
//!
//! It gives all three U9 outputs (`nodes()`, `undone()`, `control()`).

mod common;

use common::order::delivery_orders;
use common::replay_past::RefPast;
use common::tree_fixtures::tree_fixtures;
use common::tree_undo_fixtures::{
    create, mv, node, nodes, tree_revert, tree_undo, tree_undo_fixtures,
};
use deve_crdt::testkit::{
    Rng, TreeHistoryConfig, TreeUndoConfig, UNDO_KEYS, tree_undo_history, with_listed_covers,
};
use deve_crdt::tree::{MoveTree, TreeEntry, TreeLoad, TreeReplica};
use deve_crdt::{ControlState, ReplayError, UndoneOp, causal_order};
use deve_model::{
    ActorId, Frontier, IntentId, IntentKey, NodeId, NodeRef, OpId, TreeEvent, TreeMove, TreeOp,
};
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::{Config, FileFailurePersistence, RngAlgorithm, RngSeed, TestRunner};
use std::collections::{BTreeMap, BTreeSet};

type Tree = BTreeMap<NodeId, TreeEntry>;

const ROOT: NodeId = NodeId::ROOT;
const TRASH: NodeId = NodeId::TRASH;
/// Author `A` of the undo fixtures.
const A: u64 = 1;
/// Author `B` of the undo fixtures.
const B: u64 = 2;

// ---------------------------------------------------------------------------
// The oracle
// ---------------------------------------------------------------------------

/// The U9 output of a tree replica.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Output {
    nodes: Tree,
    undone: Vec<UndoneOp>,
    control: Vec<ControlState>,
}

fn output<R: TreeReplica>(replica: &R) -> Output {
    Output {
        nodes: replica.nodes(),
        undone: replica.undone(),
        control: replica.control(),
    }
}

/// Which DAG the oracle derives Lamport numbers on. Only `Full` is the
/// spec (§4); the others are the two mutants of U14's Lamport row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Heights {
    /// The full tree DAG, control ops and undone moves included.
    Full,
    /// The filtered DAG: control ops and undone moves contracted.
    Filtered,
    /// Only undone moves contracted; control ops kept.
    DropUndone,
}

fn key_of(e: &TreeEvent) -> IntentKey {
    IntentKey {
        author: e.author,
        intent: e.intent,
    }
}

/// `(child, new_parent, name)` of a move; a creating move's node is its own
/// `OpId`. `None` for a control op.
fn move_parts(e: &TreeEvent) -> Option<(NodeId, NodeId, &str)> {
    match &e.op {
        TreeOp::Move(m) => {
            let child = match m.child {
                NodeRef::Existing(id) => id,
                NodeRef::New(_) => NodeId(e.id.0),
            };
            Some((child, m.new_parent, m.name.as_str()))
        }
        TreeOp::Undo { .. } | TreeOp::Revert { .. } => None,
    }
}

/// The definitional tree output of `events` (spec §2 and §4).
fn definitional(events: &[TreeEvent]) -> Output {
    definitional_with(events, Heights::Full)
}

fn definitional_with(events: &[TreeEvent], heights: Heights) -> Output {
    let order = causal_order(events).expect("oracle input is a valid event set");

    // replay_past(e): the closure of e's parents.
    let mut past: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    for e in &order {
        let mut closure = BTreeSet::new();
        for p in e.parents.iter() {
            closure.insert(*p);
            closure.extend(past[p].iter().copied());
        }
        past.insert(e.id, closure);
    }

    // covers(u) = { o move : key(o) = u.target, o ∈ replay_past(u) }.
    let mut covers: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    for u in &order {
        if let TreeOp::Undo { target } = &u.op {
            let set = order
                .iter()
                .filter(|o| move_parts(o).is_some() && key_of(o) == *target)
                .filter(|o| past[&u.id].contains(&o.id))
                .map(|o| o.id)
                .collect();
            covers.insert(u.id, set);
        }
    }

    // Effectiveness, in reverse topological order: every Revert that can
    // list `c` comes after `c`, so its value is already known.
    let mut effective: BTreeMap<OpId, bool> = BTreeMap::new();
    for c in order.iter().rev() {
        if move_parts(c).is_some() {
            continue;
        }
        let cancelled = order.iter().any(|r| match &r.op {
            TreeOp::Revert { targets } => targets.contains(&c.id) && effective[&r.id],
            _ => false,
        });
        effective.insert(c.id, !cancelled);
    }

    // o is undone iff an effective Undo covers it.
    let mut undone: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
    for (&u, set) in &covers {
        if effective[&u] {
            for &o in set {
                undone.entry(o).or_default().push(u);
            }
        }
    }
    for by in undone.values_mut() {
        by.sort_unstable();
    }

    // reach(Undo) = covers; reach(Revert) = union over its targets.
    let mut reach: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    for c in &order {
        match &c.op {
            TreeOp::Undo { .. } => {
                reach.insert(c.id, covers[&c.id].clone());
            }
            TreeOp::Revert { targets } => {
                let set = targets.iter().flat_map(|t| reach[t].clone()).collect();
                reach.insert(c.id, set);
            }
            TreeOp::Move(_) => {}
        }
    }

    // Heights: 1 + max over parents for a kept event; a contracted event
    // passes its parents' maximum through.
    let mut height: BTreeMap<OpId, u64> = BTreeMap::new();
    for e in &order {
        let is_move = move_parts(e).is_some();
        let is_undone = undone.contains_key(&e.id);
        let kept = match heights {
            Heights::Full => true,
            Heights::Filtered => is_move && !is_undone,
            Heights::DropUndone => !(is_move && is_undone),
        };
        let max = e.parents.iter().map(|p| height[p]).max().unwrap_or(0);
        height.insert(e.id, max + u64::from(kept));
    }

    // Sorted replay of the moves that are not undone.
    let mut moves: Vec<&TreeEvent> = order
        .iter()
        .copied()
        .filter(|e| move_parts(e).is_some() && !undone.contains_key(&e.id))
        .collect();
    moves.sort_by_key(|e| (height[&e.id], e.id));
    let mut tree = Tree::new();
    for e in moves {
        let (child, new_parent, name) = move_parts(e).unwrap();
        if !walks_up_to(&tree, new_parent, child) {
            tree.insert(child, at(new_parent, name));
        }
    }

    let mut controls: Vec<&TreeEvent> = order
        .iter()
        .copied()
        .filter(|e| move_parts(e).is_none())
        .collect();
    controls.sort_by_key(|e| e.id);
    Output {
        nodes: tree,
        undone: undone
            .into_iter()
            .map(|(op, covered_by)| UndoneOp { op, covered_by })
            .collect(),
        control: controls
            .into_iter()
            .map(|c| ControlState {
                id: c.id,
                author: c.author,
                effective_on: if effective[&c.id] {
                    reach[&c.id].iter().copied().collect()
                } else {
                    Vec::new()
                },
            })
            .collect(),
    }
}

/// Whether walking up from `from` (inclusive) reaches `target`.
fn walks_up_to(tree: &Tree, from: NodeId, target: NodeId) -> bool {
    let mut seen = BTreeSet::new();
    let mut cur = from;
    loop {
        if cur == target {
            return true;
        }
        assert!(seen.insert(cur), "oracle tree has a cycle");
        match tree.get(&cur) {
            Some(entry) => cur = entry.parent,
            None => return false,
        }
    }
}

/// The number of nodes on the ancestor chain from `from` up to `target`,
/// both included, if `walks_up_to`; that is, the length of the cycle a move
/// of `target` under `from` would close (1 for a self-move).
fn cycle_length(tree: &Tree, from: NodeId, target: NodeId) -> usize {
    let mut len = 1;
    let mut cur = from;
    while cur != target {
        cur = tree[&cur].parent;
        len += 1;
    }
    len
}

fn at(parent: NodeId, name: &str) -> TreeEntry {
    TreeEntry {
        parent,
        name: name.to_owned(),
    }
}

/// The tree invariants, checked on `nodes()` against the applied events:
///
/// - one parent per node: holds by the map type, so we check instead that
///   no reserved node is listed (a reserved node has no parent);
/// - no cycle;
/// - every parent chain ends at `ROOT`, `TRASH` or a node created by an
///   applied `New` move that is not placed now.
fn check_invariants(tree: &Tree, applied: &[TreeEvent]) {
    let created: BTreeSet<NodeId> = applied
        .iter()
        .filter(|e| matches!(&e.op, TreeOp::Move(m) if matches!(m.child, NodeRef::New(_))))
        .map(|e| NodeId(e.id.0))
        .collect();
    assert!(!tree.contains_key(&ROOT), "ROOT is listed");
    assert!(!tree.contains_key(&TRASH), "TRASH is listed");
    for &start in tree.keys() {
        assert!(created.contains(&start), "{start:?} was never created");
        let mut seen = BTreeSet::from([start]);
        let mut cur = tree[&start].parent;
        while let Some(entry) = tree.get(&cur) {
            assert!(seen.insert(cur), "cycle through {start:?}");
            cur = entry.parent;
        }
        assert!(
            cur == ROOT || cur == TRASH || created.contains(&cur),
            "chain from {start:?} ends at {cur:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Running histories
// ---------------------------------------------------------------------------

/// Applies `events` in `order` to a fresh `MoveTree`, checking after every
/// prefix that its U9 output equals the oracle's for that prefix and that
/// the invariants hold. With `inject_errors`, also tries invalid events at
/// every prefix and checks that each fails with the right error and leaves
/// the whole replica unchanged.
fn run_order(events: &[TreeEvent], order: &[usize], inject_errors: bool) -> Output {
    output(&run_order_state(events, order, inject_errors))
}

/// [`run_order`], returning the whole replica.
fn run_order_state(events: &[TreeEvent], order: &[usize], inject_errors: bool) -> MoveTree {
    let mut replica = MoveTree::default();
    let mut applied: Vec<TreeEvent> = Vec::new();
    for (step, &i) in order.iter().enumerate() {
        if inject_errors {
            inject_invalid(&mut replica, events, &applied, step);
        }
        replica
            .apply(&events[i])
            .unwrap_or_else(|e| panic!("order {order:?}, step {step}: {e}"));
        applied.push(events[i].clone());
        let got = output(&replica);
        assert_eq!(
            got,
            definitional(&applied),
            "order {order:?}, prefix {step}"
        );
        check_invariants(&got.nodes, &applied);
    }
    if inject_errors {
        inject_invalid(&mut replica, events, &applied, order.len());
    }
    replica
}

/// A fresh op ID for an injected event: above every ID tests use.
fn fresh(step: usize, j: u64) -> OpId {
    OpId::from_u64(1_000_000 + 16 * step as u64 + j)
}

fn raw(id: OpId, parents: Frontier, op: TreeOp) -> TreeEvent {
    TreeEvent {
        id,
        author: ActorId::from_u64(9),
        intent: IntentId::from_u64(9),
        parents,
        op,
    }
}

fn raw_move(child: NodeRef, new_parent: NodeId) -> TreeOp {
    TreeOp::Move(TreeMove {
        child,
        new_parent,
        name: "bad".to_owned(),
    })
}

/// Tries invalid events against `replica`; each must fail with its error
/// and change nothing. All have fresh IDs; unless stated, their parents
/// are every applied event.
///
/// - a duplicate, if some event is applied;
/// - a not-yet-ready event, if some unapplied event has an unapplied
///   parent;
/// - a reserved child (`ROOT` or `TRASH`, by step parity), also with an
///   unknown new parent, which it precedes;
/// - an `Existing` child that no move created, also with an unknown new
///   parent, which the child precedes;
/// - a `New` move under a node that no move created;
/// - a created node named at the empty version, where its creation is not
///   in the past (V4 is relative to the replay past, not to the replica);
/// - an `Undo` of an intent key with no move, and an `Undo` at the empty
///   version of the key of an applied move;
/// - a `Revert` with no targets, of an applied move, of an applied control
///   op at the empty version, with two targets in the wrong order, with a
///   repeated target (`[u, u]` at `{u}`), and with sorted targets of which
///   one is not in its past (`[u, v]` at `{u}`, `v` not below `u`). The
///   last two each break only the `>=` and the `all` of the production
///   check respectively; valid histories never contain them.
fn inject_invalid(
    replica: &mut MoveTree,
    events: &[TreeEvent],
    applied: &[TreeEvent],
    step: usize,
) {
    let before = replica.clone();
    let applied_ids: BTreeSet<OpId> = applied.iter().map(|e| e.id).collect();
    let all: Frontier = applied_ids.iter().copied().collect();
    let ghost = NodeId::from_u64(999_999);
    let mut expect = |e: TreeEvent, err: ReplayError| {
        assert_eq!(replica.apply(&e), Err(err.clone()), "{e:?}");
        assert_eq!(*replica, before, "{err:?} changed the replica");
    };

    if let Some(dup) = applied.iter().max_by_key(|e| e.id) {
        expect(dup.clone(), ReplayError::DuplicateEvent(dup.id));
    }
    if let Some(early) = events.iter().find(|e| {
        !applied_ids.contains(&e.id) && e.parents.iter().any(|p| !applied_ids.contains(p))
    }) {
        let smallest = *early
            .parents
            .iter()
            .find(|p| !applied_ids.contains(p))
            .unwrap();
        expect(
            early.clone(),
            ReplayError::MissingParent {
                event: early.id,
                parent: smallest,
            },
        );
    }

    let reserved = if step.is_multiple_of(2) { ROOT } else { TRASH };
    let id = fresh(step, 0);
    expect(
        raw(
            id,
            all.clone(),
            raw_move(NodeRef::Existing(reserved), ghost),
        ),
        ReplayError::ReservedNode {
            event: id,
            node: reserved,
        },
    );
    let id = fresh(step, 1);
    expect(
        raw(id, all.clone(), raw_move(NodeRef::Existing(ghost), ghost)),
        ReplayError::UnknownNode {
            event: id,
            node: ghost,
        },
    );
    let id = fresh(step, 2);
    expect(
        raw(
            id,
            all.clone(),
            raw_move(NodeRef::New(deve_model::NodeKind::Dir), ghost),
        ),
        ReplayError::UnknownNode {
            event: id,
            node: ghost,
        },
    );
    if let Some(c) = applied
        .iter()
        .find(|e| matches!(&e.op, TreeOp::Move(m) if matches!(m.child, NodeRef::New(_))))
    {
        let created = NodeId(c.id.0);
        let id = fresh(step, 3);
        expect(
            raw(
                id,
                Frontier::root(),
                raw_move(NodeRef::Existing(created), ROOT),
            ),
            ReplayError::UnknownNode {
                event: id,
                node: created,
            },
        );
        let id = fresh(step, 4);
        expect(
            raw(
                id,
                Frontier::root(),
                raw_move(NodeRef::New(deve_model::NodeKind::Dir), created),
            ),
            ReplayError::UnknownNode {
                event: id,
                node: created,
            },
        );
    }

    let id = fresh(step, 5);
    let nobody = IntentKey {
        author: ActorId::from_u64(77),
        intent: IntentId::from_u64(77),
    };
    expect(
        raw(id, all.clone(), TreeOp::Undo { target: nobody }),
        ReplayError::EmptyUndo(id),
    );
    if let Some(m) = applied.iter().find(|e| move_parts(e).is_some()) {
        let id = fresh(step, 6);
        let target = key_of(m);
        expect(
            raw(id, Frontier::root(), TreeOp::Undo { target }),
            ReplayError::EmptyUndo(id),
        );
        let id = fresh(step, 7);
        let targets = vec![m.id];
        expect(
            raw(id, all.clone(), TreeOp::Revert { targets }),
            ReplayError::InvalidRevert(id),
        );
    }
    let id = fresh(step, 8);
    let targets = Vec::new();
    expect(
        raw(id, all.clone(), TreeOp::Revert { targets }),
        ReplayError::InvalidRevert(id),
    );
    let controls: Vec<OpId> = applied
        .iter()
        .filter(|e| move_parts(e).is_none())
        .map(|e| e.id)
        .collect();
    if let Some(&c) = controls.first() {
        let id = fresh(step, 9);
        let targets = vec![c];
        expect(
            raw(id, Frontier::root(), TreeOp::Revert { targets }),
            ReplayError::InvalidRevert(id),
        );
    }
    if let [c0, c1, ..] = controls[..] {
        let id = fresh(step, 10);
        let targets = vec![c0.max(c1), c0.min(c1)];
        expect(
            raw(id, all.clone(), TreeOp::Revert { targets }),
            ReplayError::InvalidRevert(id),
        );
    }
    if let Some(&u) = controls.first() {
        let id = fresh(step, 11);
        expect(
            raw(
                id,
                [u].into_iter().collect(),
                TreeOp::Revert {
                    targets: vec![u, u],
                },
            ),
            ReplayError::InvalidRevert(id),
        );
    }
    // Some control op `u` with another control op `v` outside its past.
    for &u in &controls {
        let past = closure(applied, [u]);
        if let Some(&v) = controls.iter().find(|v| !past.contains(v)) {
            let id = fresh(step, 12);
            let targets = vec![u.min(v), u.max(v)];
            expect(
                raw(id, [u].into_iter().collect(), TreeOp::Revert { targets }),
                ReplayError::InvalidRevert(id),
            );
            break;
        }
    }
}

/// `roots` and every op below them in `applied`.
fn closure<const N: usize>(applied: &[TreeEvent], roots: [OpId; N]) -> BTreeSet<OpId> {
    let parents: BTreeMap<OpId, &Frontier> = applied.iter().map(|e| (e.id, &e.parents)).collect();
    let mut seen = BTreeSet::new();
    let mut stack = Vec::from(roots);
    while let Some(op) = stack.pop() {
        if seen.insert(op) {
            stack.extend(parents[&op].iter().copied());
        }
    }
    seen
}

/// Checks `events` in every causal delivery order (up to `limit`), with
/// error injection, and returns the common final output. The whole
/// replica state, not only its output, must be the same in every order:
/// it is a function of the applied set.
fn check_all_orders(events: &[TreeEvent], limit: usize) -> Output {
    let expected = definitional(events);
    let orders = delivery_orders(events, limit);
    assert!(!orders.is_empty());
    let mut first: Option<MoveTree> = None;
    for order in orders {
        let replica = run_order_state(events, &order, true);
        assert_eq!(output(&replica), expected);
        match &first {
            None => first = Some(replica),
            Some(f) => assert_eq!(&replica, f, "state differs in order {order:?}"),
        }
    }
    expected
}

// ---------------------------------------------------------------------------
// Paper fixtures, undo fixtures and small hand-written histories
// ---------------------------------------------------------------------------

#[test]
fn paper_fixtures_in_every_delivery_order() {
    common::tree_fixtures::check_tree_fixtures::<MoveTree>(10_000);
}

#[test]
fn undo_fixtures_in_every_delivery_order() {
    common::tree_undo_fixtures::check_tree_undo_fixtures::<MoveTree>(10_000);
}

#[test]
fn undo_error_fixtures() {
    common::tree_undo_fixtures::check_tree_undo_errors::<MoveTree>();
}

/// The oracle agrees with the paper's expected trees, and the incremental
/// replica agrees with the oracle after every prefix of every delivery
/// order of every fixture (the "every causal delivery order of small
/// histories" differential of W3).
#[test]
fn paper_fixtures_match_the_oracle_after_every_prefix() {
    for fixture in tree_fixtures() {
        let want = definitional(&fixture.events);
        assert_eq!(
            want.nodes, fixture.expected,
            "oracle vs paper: {}",
            fixture.name
        );
        assert_eq!(
            check_all_orders(&fixture.events, 10_000),
            want,
            "{}",
            fixture.name
        );
    }
}

/// The same differential on the undo fixtures (U10, with control ops):
/// the oracle gives the fixtures' hand-derived outputs, and `MoveTree`
/// equals the oracle after every prefix of every delivery order.
#[test]
fn undo_fixtures_match_the_oracle_after_every_prefix() {
    for f in tree_undo_fixtures() {
        let want = definitional(&f.events);
        assert_eq!(want.nodes, f.expected.nodes, "oracle: {}", f.name);
        assert_eq!(want.undone, f.expected.undone, "oracle: {}", f.name);
        assert_eq!(want.control, f.expected.control, "oracle: {}", f.name);
        assert_eq!(check_all_orders(&f.events, 10_000), want, "{}", f.name);
    }
}

/// U14, Lamport row: both vectors pass with heights on the full DAG, and
/// each stated mutant gives the other name. Vector 1 kills the filtered
/// DAG (control ops and undone moves contracted); vector 2 also kills the
/// mutant that contracts only undone moves and keeps control ops, which
/// vector 1 cannot see (nothing is undone there at the end).
#[test]
fn lamport_vectors_kill_their_mutants() {
    let fixtures = tree_undo_fixtures();
    let find = |prefix: &str| {
        fixtures
            .iter()
            .find(|f| f.name.starts_with(prefix))
            .unwrap_or_else(|| panic!("no fixture {prefix}"))
    };
    let c = node(1);
    let name = |events: &[TreeEvent], h| definitional_with(events, h).nodes[&c].name.clone();
    let v1 = find("U14 Lamport vector 1");
    let v2 = find("U14 Lamport vector 2");
    for v in [v1, v2] {
        assert_eq!(name(&v.events, Heights::Full), "m", "{}", v.name);
        assert_eq!(name(&v.events, Heights::Filtered), "n", "{}", v.name);
    }
    assert_eq!(name(&v1.events, Heights::DropUndone), "m");
    assert_eq!(name(&v2.events, Heights::DropUndone), "n");
    // And the incremental replica sides with the full DAG in every order.
    for v in [v1, v2] {
        for order in delivery_orders(&v.events, 10_000) {
            let mut r = MoveTree::default();
            for &i in &order {
                r.apply(&v.events[i]).unwrap();
            }
            assert_eq!(r.nodes()[&c].name, "m", "{}: order {order:?}", v.name);
        }
    }
}

/// Before V4 a node could leave `nodes()` when a lower-timestamp move
/// arrived late (it had been "created" by a move of a never-placed ID).
/// Under V4 a created node stays placed in a **move-only** history: no
/// move with a lower timestamp than its creation can name it, and a late
/// move cannot unplace a node that is already listed. With control ops a
/// node can leave through an undo, as here: a late `Undo` of its creation
/// unplaces `x`, and `z` stays listed under it (E12). It can also leave
/// without any undone bit changing; see
/// [`a_late_move_unplaces_a_node_with_no_bit_change`].
#[test]
fn a_late_undo_unplaces_a_node() {
    let (x, z) = (node(1), node(2));
    let events = vec![
        create(1, A, 1, &[], ROOT, "x"),
        create(2, A, 2, &[1], x, "z"),
        tree_undo(3, B, 90, &[1], A, 1),
    ];
    let want = check_all_orders(&events, 10_000);
    assert_eq!(want.nodes, nodes(&[(z, x, "z")]));

    let mut replica = MoveTree::default();
    replica.apply(&events[0]).unwrap();
    replica.apply(&events[1]).unwrap();
    assert_eq!(replica.nodes()[&x], at(ROOT, "x"));
    replica.apply(&events[2]).unwrap();
    assert_eq!(output(&replica), want);
}

/// With an undone creation, a late ordinary move can unplace a node: `x`
/// (1) and `y` (2) are created under `ROOT`, `5` undoes only the creation
/// of `x`, and `3` (`y` under `x`) and `4` (`x` under `y`) both have the
/// parents `{1, 2}`, so they are concurrent, `3` sorted before `4`.
/// Delivered as `1, 2, 5, 4, 3`: after `4`, `x` is unplaced by the undo and
/// `4` places it under `y`; the late `3` replays before `4` and puts `y`
/// under the unplaced `x`, so `4` closes a cycle, is skipped, and `x`
/// leaves `nodes()` although no undone bit changed.
#[test]
fn a_late_move_unplaces_a_node_with_no_bit_change() {
    let (x, y) = (node(1), node(2));
    let events = vec![
        create(1, A, 1, &[], ROOT, "x"),
        create(2, A, 2, &[], ROOT, "y"),
        mv(3, A, 3, &[1, 2], y, x, "y"),
        mv(4, A, 4, &[1, 2], x, y, "x"),
        tree_undo(5, B, 90, &[1], A, 1),
    ];
    let mut replica = MoveTree::default();
    let mut applied = Vec::new();
    let mut seen = Vec::new();
    for id in [1, 2, 5, 4, 3] {
        let e = events.iter().find(|e| e.id == OpId::from_u64(id)).unwrap();
        replica.apply(e).unwrap();
        applied.push(e.clone());
        assert_eq!(output(&replica), definitional(&applied), "after {id}");
        seen.push((replica.nodes(), replica.undone()));
    }
    // After 5: x is undone and unplaced. After 4: x is placed under y.
    assert_eq!(seen[2].0, nodes(&[(y, ROOT, "y")]));
    assert_eq!(seen[3].0, nodes(&[(y, ROOT, "y"), (x, y, "x")]));
    // After 3: x is gone and y hangs under it, with the undone set as before.
    assert_eq!(seen[4].0, nodes(&[(y, x, "y")]));
    assert_eq!(seen[4].1, seen[3].1);
    assert_eq!(check_all_orders(&events, 10_000).nodes, seen[4].0);
}

/// `InvalidRevert` probes that valid histories cannot contain (they would
/// otherwise reach `apply` only by chance): with `c` created and two
/// concurrent `Undo`s `u1` and `u2` of it, both applied, a `Revert` of
/// `[u1, u1]` at `{u1}` (a repeated target) and one of the sorted
/// `[u1, u2]` at `{u1}` (`u2` is not in its past) fail and change nothing.
#[test]
fn invalid_reverts_with_repeated_or_future_targets() {
    let events = vec![
        create(1, A, 1, &[], ROOT, "c"),
        tree_undo(2, A, 90, &[1], A, 1),
        tree_undo(3, B, 91, &[1], A, 1),
    ];
    let mut replica = MoveTree::default();
    for e in &events {
        replica.apply(e).unwrap();
    }
    let before = replica.clone();
    let (u1, u2) = (OpId::from_u64(2), OpId::from_u64(3));
    for (n, targets) in [vec![u1, u1], vec![u1, u2]].into_iter().enumerate() {
        let id = OpId::from_u64(10 + n as u64);
        let probe = raw(id, [u1].into_iter().collect(), TreeOp::Revert { targets });
        assert_eq!(replica.apply(&probe), Err(ReplayError::InvalidRevert(id)));
        assert_eq!(replica, before);
    }
    // The valid neighbours: `[u1]` at `{u1}` and `[u1, u2]` at `{u1, u2}`.
    for (n, (parents, targets)) in [(vec![u1], vec![u1]), (vec![u1, u2], vec![u1, u2])]
        .into_iter()
        .enumerate()
    {
        let mut r = before.clone();
        let id = OpId::from_u64(20 + n as u64);
        let ok = raw(
            id,
            parents.into_iter().collect(),
            TreeOp::Revert { targets },
        );
        r.apply(&ok).unwrap();
    }
}

/// Three replicas, three-way concurrent cycle among a, b, c (all created
/// under ROOT). In timestamp order, 5 (b under c) and 6 (c under a) are
/// applied, and only 7 (a under b), which would close the cycle, is
/// skipped.
#[test]
fn three_way_cycle_in_every_order() {
    let (a, b, c) = (node(1), node(2), node(3));
    let events = vec![
        create(1, A, 1, &[], ROOT, "A"),
        create(2, A, 2, &[1], ROOT, "B"),
        create(3, A, 3, &[2], ROOT, "C"),
        mv(7, A, 7, &[3], a, b, "A"), // a under b
        mv(5, A, 5, &[3], b, c, "B"), // b under c (lowest)
        mv(6, B, 6, &[3], c, a, "C"), // c under a
    ];
    let want = nodes(&[(a, ROOT, "A"), (b, c, "B"), (c, a, "C")]);
    assert_eq!(check_all_orders(&events, 10_000).nodes, want);
}

/// Late lower-timestamp events must force redo to recompute the undo
/// record. After the creations of x, a and b, three concurrent moves (all
/// lamport 4) are ordered by ID: 4 puts x under a, 5 (a under x) is
/// skipped as a cycle, 6 puts x under b.
///
/// Delivered as 6, 4, 5: event 4 makes redo of 6 record `Was(x under a)`.
/// If redo kept 6's stale `Was(x under ROOT)` record instead, applying 5
/// would undo 6 by putting x back under ROOT, accept "a under x", and
/// wrongly move a.
#[test]
fn redo_recomputes_the_undo_record() {
    let (x, a, b) = (node(1), node(2), node(3));
    let events = vec![
        create(1, A, 1, &[], ROOT, "X"),
        create(2, A, 2, &[1], ROOT, "A"),
        create(3, A, 3, &[2], ROOT, "B"),
        mv(4, A, 4, &[3], x, a, "X"),
        mv(5, A, 5, &[3], a, x, "A"),
        mv(6, A, 6, &[3], x, b, "X"),
    ];
    let want = nodes(&[(x, b, "X"), (a, ROOT, "A"), (b, ROOT, "B")]);
    assert_eq!(run_order(&events, &[0, 1, 2, 5, 3, 4], true).nodes, want);
    assert_eq!(check_all_orders(&events, 10_000).nodes, want);
}

/// Trash and unplaced parents: moving under TRASH keeps the subtree; a
/// move under a created node whose creation is undone is applied as is
/// (the node stays unplaced, its child listed under it); and a move under
/// a node that no move created is `UnknownNode` (V4), where 1a applied it.
#[test]
fn trash_and_unplaced_parents() {
    let (a, b, g) = (node(1), node(2), node(3));
    let events = vec![
        create(1, A, 1, &[], ROOT, "A"),
        create(2, A, 2, &[1], a, "B"),
        create(3, B, 3, &[1], ROOT, "G"),
        mv(4, A, 4, &[2, 3], a, TRASH, "A"),
        tree_undo(5, A, 90, &[3], B, 3),
        mv(6, A, 6, &[2, 5], b, g, "B"),
        mv(7, A, 7, &[2], a, a, "self"),
    ];
    let want = nodes(&[(a, TRASH, "A"), (b, g, "B")]);
    assert_eq!(check_all_orders(&events, 10_000).nodes, want);

    let mut r = MoveTree::default();
    r.apply(&events[0]).unwrap();
    let before = r.clone();
    let ghost = NodeId::from_u64(77);
    assert_eq!(
        r.apply(&mv(9, A, 9, &[1], a, ghost, "A")),
        Err(ReplayError::UnknownNode {
            event: OpId::from_u64(9),
            node: ghost
        })
    );
    assert_eq!(r, before);
}

/// A second concurrent `Undo` of an already undone move changes no undone
/// bit: the tree stays, and only the audit (`undone()`, `control()`)
/// records the second undoer (spec §4).
#[test]
fn a_redundant_undo_changes_only_the_audit() {
    let x = node(1);
    let events = vec![
        create(1, A, 1, &[], ROOT, "x"),
        create(2, A, 2, &[1], ROOT, "y"),
        tree_undo(3, A, 90, &[2], A, 1),
        tree_undo(4, B, 91, &[2], A, 1),
    ];
    let mut r = MoveTree::default();
    for e in &events[..3] {
        r.apply(e).unwrap();
    }
    let tree_before = r.nodes();
    let replayed = r.replayed_entries();
    r.apply(&events[3]).unwrap();
    assert_eq!(r.nodes(), tree_before);
    // Equal output would also come from replaying the whole log; the count
    // shows that nothing was replayed.
    assert_eq!(r.replayed_entries(), replayed);
    assert!(!r.nodes().contains_key(&x));
    let undone = r.undone();
    assert_eq!(undone.len(), 1);
    assert_eq!(
        undone[0].covered_by,
        vec![OpId::from_u64(3), OpId::from_u64(4)]
    );
    assert_eq!(check_all_orders(&events, 10_000), output(&r));
}

/// Where a replay starts, observed through `replayed_entries` (the output
/// of replaying from the start is the same). Moves `1` to `4` are created
/// in order, so each replays only itself; the log then has `ts` `(1,1)`,
/// `(2,2)`, `(3,3)`, `(4,4)`.
///
/// - `Undo` of move `2`'s key changes one bit, at `(2,2)`: it replays the
///   three entries with `ts ≥ (2,2)`, the earliest included;
/// - a second, concurrent `Undo` of it changes no bit: nothing replays;
/// - a `Revert` of only one of the two keeps it undone: nothing replays;
/// - a `Revert` of both brings the move back: the same three entries;
/// - `Undo` of move `1`'s key: all four entries;
/// - a late move at `(2,9)`, delivered after the four, has two newer
///   entries and replays them and itself: three.
#[test]
fn replay_starts_at_the_earliest_changed_timestamp() {
    let (x, y) = (node(1), node(2));
    let events = vec![
        create(1, A, 1, &[], ROOT, "x"),
        create(2, A, 2, &[1], ROOT, "y"),
        create(3, A, 3, &[2], ROOT, "z"),
        mv(4, A, 4, &[3], x, TRASH, "x"),
        tree_undo(5, B, 90, &[4], A, 2),
        tree_undo(6, B, 91, &[4], A, 2),
        tree_revert(7, A, 92, &[5], &[5]),
        tree_revert(8, A, 93, &[6, 7], &[6]),
        tree_undo(9, B, 94, &[8], A, 1),
        mv(10, A, 10, &[1], x, ROOT, "late"),
    ];
    let by_id = |id: u64| events.iter().find(|e| e.id == OpId::from_u64(id)).unwrap();
    let mut r = MoveTree::default();
    let mut applied = Vec::new();
    // (event, entries replayed by it)
    let steps = [
        (1, 1),
        (2, 1),
        (3, 1),
        (4, 1),
        (5, 3),
        (6, 0),
        (7, 0),
        (8, 3),
        (9, 4),
        (10, 3),
    ];
    for (id, delta) in steps {
        let before = r.replayed_entries();
        r.apply(by_id(id)).unwrap();
        applied.push(by_id(id).clone());
        assert_eq!(r.replayed_entries() - before, delta, "event {id}");
        assert_eq!(output(&r), definitional(&applied), "event {id}");
    }
    // 2 is back (5 and 6 are both cancelled); `x`'s creation is undone by 9
    // but move 4 places it, and it sorts after the late move 10.
    assert_eq!(r.nodes()[&y], at(ROOT, "y"));
    assert_eq!(r.nodes()[&x], at(TRASH, "x"));
}

/// A `Revert` of one of two concurrent `Undo`s of a move leaves it undone
/// (E10 on the tree); reverting the other brings it back; reverting that
/// `Revert` hides it again (a three-level chain, E14 on the tree).
#[test]
fn revert_chains_on_the_tree() {
    let (x, y) = (node(1), node(3));
    let events = vec![
        create(1, A, 1, &[], ROOT, "x"),
        mv(2, A, 2, &[1], x, ROOT, "x2"),
        create(3, B, 3, &[1], ROOT, "y"),
        tree_undo(4, A, 90, &[2, 3], A, 2),
        tree_undo(5, B, 91, &[2, 3], A, 2),
        tree_revert(6, A, 92, &[4], &[4]),
        tree_revert(7, B, 93, &[5, 6], &[5]),
        tree_revert(8, A, 94, &[7], &[7]),
    ];
    let mut r = MoveTree::default();
    let mut names = Vec::new();
    for e in &events {
        r.apply(e).unwrap();
        names.push(r.nodes()[&x].name.clone());
    }
    assert_eq!(
        names,
        ["x", "x2", "x2", "x", "x", "x", "x2", "x"],
        "after each event"
    );
    assert_eq!(r.nodes()[&y], at(ROOT, "y"));
    assert_eq!(check_all_orders(&events, 2_000), output(&r));
}

/// A control op listed by two `Revert`s stays cancelled while either is
/// effective (E15 and E18 on the tree). `u` undoes `x`'s creation; `r1`
/// reverts `u`; `r2` reverts `u` and `r1`; `r3` reverts `r2`. Then `r1`
/// is effective again (its only lister `r2` is cancelled), so `u` is
/// cancelled and `x` is placed. A replica that let only `u`'s newest
/// lister decide (`r2`, cancelled) would undo `x` again. Found by that
/// mutant's proptest shrink (2026-11-23).
#[test]
fn a_target_stays_cancelled_while_any_lister_is_effective() {
    let x = node(1);
    let events = vec![
        create(1, A, 1, &[], ROOT, "x"),
        tree_undo(2, A, 90, &[1], A, 1),
        tree_revert(3, A, 91, &[2], &[2]),
        tree_revert(4, A, 92, &[3], &[2, 3]),
        tree_revert(5, A, 93, &[4], &[4]),
    ];
    let out = check_all_orders(&events, 10_000);
    assert_eq!(out.nodes, nodes(&[(x, ROOT, "x")]));
    assert!(out.undone.is_empty());
    let effective: Vec<bool> = out
        .control
        .iter()
        .map(|c| !c.effective_on.is_empty())
        .collect();
    assert_eq!(effective, [false, true, false, true]);
}

// ---------------------------------------------------------------------------
// Error cases
// ---------------------------------------------------------------------------

fn seeded() -> MoveTree {
    let mut r = MoveTree::default();
    r.apply(&create(1, A, 1, &[], ROOT, "A")).unwrap();
    r.apply(&create(2, A, 2, &[1], node(1), "B")).unwrap();
    r
}

#[test]
fn duplicate_event_is_rejected_and_changes_nothing() {
    let mut r = seeded();
    let before = r.clone();
    assert_eq!(
        r.apply(&create(2, A, 2, &[1], node(1), "B")),
        Err(ReplayError::DuplicateEvent(OpId::from_u64(2)))
    );
    // Same ID, different content: still a duplicate.
    assert_eq!(
        r.apply(&tree_undo(1, A, 90, &[], A, 1)),
        Err(ReplayError::DuplicateEvent(OpId::from_u64(1)))
    );
    assert_eq!(r, before);
}

#[test]
fn missing_parent_names_the_smallest_missing_parent() {
    let mut r = seeded();
    let before = r.clone();
    assert_eq!(
        r.apply(&create(9, A, 9, &[5, 3], ROOT, "C")),
        Err(ReplayError::MissingParent {
            event: OpId::from_u64(9),
            parent: OpId::from_u64(3)
        })
    );
    assert_eq!(
        r.apply(&tree_undo(9, A, 90, &[1, 7, 4, 2], A, 1)),
        Err(ReplayError::MissingParent {
            event: OpId::from_u64(9),
            parent: OpId::from_u64(4)
        })
    );
    // An event naming itself as a parent.
    assert_eq!(
        r.apply(&tree_revert(8, A, 90, &[8], &[8])),
        Err(ReplayError::MissingParent {
            event: OpId::from_u64(8),
            parent: OpId::from_u64(8)
        })
    );
    assert_eq!(r, before);
}

#[test]
fn reserved_child_is_rejected_and_changes_nothing() {
    let mut r = seeded();
    let before = r.clone();
    for reserved in [ROOT, TRASH] {
        assert_eq!(
            r.apply(&mv(3, A, 3, &[2], reserved, node(1), "R")),
            Err(ReplayError::ReservedNode {
                event: OpId::from_u64(3),
                node: reserved
            })
        );
    }
    // A `New` move whose ID decodes to a reserved node.
    let mut bad = create(3, A, 3, &[2], ROOT, "R");
    bad.id = OpId(TRASH.0);
    assert_eq!(
        r.apply(&bad),
        Err(ReplayError::ReservedNode {
            event: bad.id,
            node: TRASH
        })
    );
    assert_eq!(r, before);
}

/// Precedence (`docs/work/1b-b3.md`, U0): duplicate, missing parent, then
/// for moves `ReservedNode`, then `UnknownNode` for the child, then for
/// the new parent; for control ops `EmptyUndo` or `InvalidRevert`.
#[test]
fn error_precedence() {
    let mut r = seeded();
    let before = r.clone();
    let ghost = NodeId::from_u64(77);
    let other = NodeId::from_u64(78);
    let e = |id| OpId::from_u64(id);
    let cases = [
        // Duplicate + missing parent + reserved child.
        (
            mv(2, A, 2, &[5], ROOT, ghost, "R"),
            ReplayError::DuplicateEvent(e(2)),
        ),
        // Missing parent + reserved child.
        (
            mv(3, A, 3, &[5], TRASH, ghost, "R"),
            ReplayError::MissingParent {
                event: e(3),
                parent: e(5),
            },
        ),
        // Missing parent + empty undo.
        (
            tree_undo(3, A, 90, &[5], B, 7),
            ReplayError::MissingParent {
                event: e(3),
                parent: e(5),
            },
        ),
        // Reserved child + unknown new parent.
        (
            mv(3, A, 3, &[2], ROOT, ghost, "R"),
            ReplayError::ReservedNode {
                event: e(3),
                node: ROOT,
            },
        ),
        // Unknown child + unknown new parent: the child is reported.
        (
            mv(3, A, 3, &[2], other, ghost, "R"),
            ReplayError::UnknownNode {
                event: e(3),
                node: other,
            },
        ),
        // Known child + unknown new parent.
        (
            mv(3, A, 3, &[2], node(2), ghost, "R"),
            ReplayError::UnknownNode {
                event: e(3),
                node: ghost,
            },
        ),
        // A `New` move under its own (not yet created) node.
        (
            create(3, A, 3, &[2], node(3), "R"),
            ReplayError::UnknownNode {
                event: e(3),
                node: node(3),
            },
        ),
    ];
    for (event, err) in cases {
        assert_eq!(r.apply(&event), Err(err), "{event:?}");
        assert_eq!(r, before);
    }
}

#[test]
fn replica_still_works_after_errors() {
    let mut r = seeded();
    let _ = r.apply(&create(2, A, 2, &[1], node(1), "B"));
    let _ = r.apply(&create(9, A, 9, &[5], ROOT, "C"));
    let _ = r.apply(&mv(3, A, 3, &[2], ROOT, node(1), "R"));
    let _ = r.apply(&mv(3, A, 3, &[2], node(9), node(1), "R"));
    let _ = r.apply(&tree_undo(3, A, 90, &[2], B, 9));
    let _ = r.apply(&tree_revert(3, A, 90, &[2], &[1]));
    let tail = [
        mv(3, A, 3, &[2], node(1), node(2), "A"),
        create(4, A, 4, &[2], node(2), "C"),
        tree_undo(5, A, 90, &[3, 4], A, 2),
    ];
    for e in &tail {
        r.apply(e).unwrap();
    }
    let mut all = vec![
        create(1, A, 1, &[], ROOT, "A"),
        create(2, A, 2, &[1], node(1), "B"),
    ];
    all.extend(tail);
    assert_eq!(output(&r), definitional(&all));
}

// ---------------------------------------------------------------------------
// Randomized multi-replica histories with control ops
// ---------------------------------------------------------------------------

/// Most events per history.
const MAX_EVENTS: usize = 40;
/// Random delivery orders sampled per history (plus the creation order).
const ORDERS: usize = 4;
/// Intent keys of generated ops, with the author derived from the key
/// (U11): `(A, 0)`, `(A, 1)`, `(B, 0)`.
const KEYS: [(u64, u64); 3] = [(A, 0), (A, 1), (B, 0)];

/// One generator step, read by [`build_history`].
#[derive(Clone, Debug)]
struct Step {
    replica: usize,
    kind: u8,
    a: u64,
    b: u64,
}

/// A generated history: the events in creation order (a causal order) and
/// seeds for random delivery orders.
#[derive(Clone, Debug)]
struct History {
    events: Vec<TreeEvent>,
    order_seeds: Vec<u64>,
}

fn pick<T: Copy>(items: &[T], r: u64) -> T {
    items[(r % items.len() as u64) as usize]
}

/// Turns generator steps into a valid multi-replica history.
///
/// Each replica knows a causally closed set of events. A new event's
/// parents are that replica's heads; a sync step merges another replica's
/// known set. With `known` the nodes created by known `New` moves and
/// `places` = `ROOT`, `TRASH` and `known`, an op step chooses by `kind`:
///
/// - 0–1: `New` under one of `places`;
/// - 2–3: `Existing(n)` for `n` in `known`, under one of `places` (`n`
///   itself included: a self-move);
/// - 4–5: a cycle attempt: `Existing(n)` under one of its descendants in the
///   replica's current view (the oracle's tree of its known events), or
///   under itself if it has none;
/// - 6: an `Undo` of the intent key of a known move;
/// - 7: a `Revert` of a non-empty, sorted subset of the known control ops;
/// - 8–10: sync from replica `b`.
///
/// A step whose choice is empty (no known node, move or control op) falls
/// back to a `New` move under `ROOT`. Every op takes its intent key, and
/// so its author, from [`KEYS`]; control ops too, so that some share a key
/// with moves (control ops are never covered). Op IDs come from `ids`, a
/// permutation, so ID order is unrelated to creation order.
fn build_history(replicas: usize, steps: &[Step], ids: &[u64], order_seeds: Vec<u64>) -> History {
    let mut events: Vec<TreeEvent> = Vec::new();
    let mut known: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); replicas];
    for step in steps {
        if events.len() == MAX_EVENTS {
            break;
        }
        let r = step.replica % replicas;
        if step.kind >= 8 {
            let from = known[(step.b % replicas as u64) as usize].clone();
            known[r].extend(from);
            continue;
        }
        let view: Vec<&TreeEvent> = known[r].iter().map(|&i| &events[i]).collect();
        let created: Vec<NodeId> = view
            .iter()
            .filter(|e| matches!(&e.op, TreeOp::Move(m) if matches!(m.child, NodeRef::New(_))))
            .map(|e| NodeId(e.id.0))
            .collect();
        let mut places = vec![ROOT, TRASH];
        places.extend(&created);
        let move_keys: Vec<IntentKey> = view
            .iter()
            .filter(|e| move_parts(e).is_some())
            .map(|e| key_of(e))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let controls: Vec<OpId> = view
            .iter()
            .filter(|e| move_parts(e).is_none())
            .map(|e| e.id)
            .collect();
        let id = ids[events.len()];
        let name = format!("n{id}");
        let kind = deve_crdt::testkit::derived_kind(id);
        let fallback = TreeOp::Move(TreeMove {
            child: NodeRef::New(kind),
            new_parent: ROOT,
            name: name.clone(),
        });
        let op = match step.kind {
            0 | 1 => TreeOp::Move(TreeMove {
                child: NodeRef::New(kind),
                new_parent: pick(&places, step.b),
                name,
            }),
            2 | 3 if !created.is_empty() => TreeOp::Move(TreeMove {
                child: NodeRef::Existing(pick(&created, step.a)),
                new_parent: pick(&places, step.b),
                name,
            }),
            4 | 5 if !created.is_empty() => {
                let child = pick(&created, step.a);
                let owned: Vec<TreeEvent> = view.iter().map(|&e| e.clone()).collect();
                let tree = definitional(&owned).nodes;
                let below: Vec<NodeId> = tree
                    .keys()
                    .copied()
                    .filter(|&n| n != child && walks_up_to(&tree, n, child))
                    .collect();
                let new_parent = if below.is_empty() {
                    child
                } else {
                    pick(&below, step.b)
                };
                TreeOp::Move(TreeMove {
                    child: NodeRef::Existing(child),
                    new_parent,
                    name,
                })
            }
            6 if !move_keys.is_empty() => TreeOp::Undo {
                target: pick(&move_keys, step.b),
            },
            7 if !controls.is_empty() => {
                let mut targets: Vec<OpId> = controls
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| (step.b >> (i % 64)) & 1 == 1)
                    .map(|(_, &c)| c)
                    .collect();
                if targets.is_empty() {
                    targets.push(pick(&controls, step.b));
                }
                targets.sort_unstable();
                TreeOp::Revert { targets }
            }
            _ => fallback,
        };
        let (author, intent) = KEYS[(step.a >> 32) as usize % KEYS.len()];
        let parents: Frontier = known[r]
            .iter()
            .copied()
            .filter(|&i| {
                known[r]
                    .iter()
                    .all(|&j| !events[j].parents.contains(&events[i].id))
            })
            .map(|i| events[i].id)
            .collect();
        events.push(TreeEvent {
            id: OpId::from_u64(id),
            author: ActorId::from_u64(author),
            intent: IntentId::from_u64(intent),
            parents,
            op,
        });
        known[r].insert(events.len() - 1);
    }
    History {
        events,
        order_seeds,
    }
}

/// SplitMix64, for sampling delivery orders from a proptest-chosen seed
/// without a `rand` dependency.
fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A uniformly chosen ready event at each step: a random linear extension.
fn sample_order(events: &[TreeEvent], seed: u64) -> Vec<usize> {
    let index: BTreeMap<OpId, usize> = events.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
    let mut placed = vec![false; events.len()];
    let mut order = Vec::with_capacity(events.len());
    let mut state = seed;
    while order.len() < events.len() {
        let ready: Vec<usize> = (0..events.len())
            .filter(|&i| !placed[i] && events[i].parents.iter().all(|p| placed[index[p]]))
            .collect();
        let pick = ready[(splitmix(&mut state) % ready.len() as u64) as usize];
        placed[pick] = true;
        order.push(pick);
    }
    order
}

fn history_strategy() -> impl Strategy<Value = History> {
    (3usize..=6)
        .prop_flat_map(|replicas| {
            let step = (0..replicas, 0u8..11, any::<u64>(), any::<u64>()).prop_map(
                |(replica, kind, a, b)| Step {
                    replica,
                    kind,
                    a,
                    b,
                },
            );
            (
                Just(replicas),
                prop::collection::vec(step, 1..=64),
                Just((1..=MAX_EVENTS as u64).collect::<Vec<u64>>()).prop_shuffle(),
                prop::collection::vec(any::<u64>(), ORDERS),
            )
        })
        .prop_map(|(replicas, steps, ids, seeds)| build_history(replicas, &steps, &ids, seeds))
}

/// Pinned proptest configuration: fixed seed and algorithm, so every run
/// explores the same cases; failures persist to
/// `crates/deve-crdt/proptest-regressions/tree_moveop.txt` (cargo runs
/// integration tests from the crate directory).
fn pinned_config(cases: u32) -> Config {
    Config {
        cases,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(0x6d6f_7665_6f70_0002),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "proptest-regressions/tree_moveop.txt",
        ))),
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(pinned_config(512))]

    #[test]
    fn borrowed_placements_match_nodes_after_every_prefix(
        history in history_strategy(),
        absent in (MAX_EVENTS as u64 + 1)..u64::MAX,
    ) {
        for &seed in &history.order_seeds {
            let mut replica = MoveTree::default();
            for i in sample_order(&history.events, seed) {
                replica.apply(&history.events[i]).unwrap();
                let nodes = replica.nodes();
                prop_assert!(replica.iter().eq(nodes.iter().map(|(&id, entry)| (id, entry))));
                for id in nodes.keys().copied().chain([ROOT, TRASH, NodeId::from_u64(absent)]) {
                    prop_assert_eq!(replica.node(id), nodes.get(&id));
                }
            }
        }
    }

    /// Incremental undo–do–redo equals the definitional replay after every
    /// prefix of several causal delivery orders, on histories with control
    /// ops; invariants hold after every prefix; invalid events fail and
    /// change nothing; all orders converge (U8, U10).
    #[test]
    fn incremental_equals_definitional_replay(history in history_strategy()) {
        let events = &history.events;
        let expected = definitional(events);
        let creation: Vec<usize> = (0..events.len()).collect();
        prop_assert_eq!(run_order(events, &creation, true), expected.clone());
        for &seed in &history.order_seeds {
            let order = sample_order(events, seed);
            prop_assert_eq!(run_order(events, &order, true), expected.clone());
        }
    }
}

/// Long covers (D114): with covers of at most 0, 1 and 8 moves listed, every
/// entry and the load give the definitional output after every prefix of
/// histories that undo one or two intents again and again, in creation order
/// and in random ones, where moves arrive late.
#[test]
fn long_covers_equal_definitional_replay() {
    const KEYS: [&[IntentKey]; 2] = [&[UNDO_KEYS[0]], &[UNDO_KEYS[0], UNDO_KEYS[2]]];
    for limit in [0, 1, 8] {
        // Passes over a stored undo's past, live and in the load.
        let (mut live, mut load) = (0, 0);
        with_listed_covers(limit, || {
            for seed in 0..24 {
                let config = TreeUndoConfig {
                    tree: TreeHistoryConfig {
                        replicas: 2 + seed as usize % 3,
                        steps: 70,
                        ..TreeHistoryConfig::default()
                    },
                    control_percent: 30,
                    keys: KEYS[seed as usize % 2],
                    ..TreeUndoConfig::default()
                };
                let events = tree_undo_history(&mut Rng::new(0xd114_0000 + seed), &config);
                for order in [(0..events.len()).collect(), sample_order(&events, seed)] {
                    let visits = long_cover_run(&events, &order);
                    live += visits.0;
                    load += visits.1;
                }
            }
        });
        assert!(live > 0 && load > 0, "{limit}: {live} {load}");
    }
}

/// The one sequence that needs every part of D114 at once: an undo of nine
/// moves, a concurrent move of the same intent that sorts among them and
/// comes late, the undo cancelled, in force again and cancelled again. The
/// late move comes at every place in the sequence, also while the undo is
/// not in force. Of eight moves the undo keeps a list and never needs a
/// pass. The numbers are those of D114, not the constant's.
#[test]
fn a_late_move_then_cancelled_and_in_force_again() {
    for (moves, pass) in [(8, 0), (9, 9)] {
        let undo = moves + 1;
        let chain = (1..=moves).map(|i| {
            let parents: Vec<u64> = (i > 1).then(|| i - 1).into_iter().collect();
            create(i, A, 7, &parents, ROOT, "n")
        });
        let moved: Vec<TreeEvent> = chain.collect();
        let sequence = [
            tree_undo(undo, B, 50, &[moves], A, 7),
            tree_revert(undo + 1, B, 51, &[undo], &[undo]),
            tree_revert(undo + 2, B, 52, &[undo + 1], &[undo + 1]),
            tree_revert(undo + 3, B, 53, &[undo + 2], &[undo + 2]),
        ];
        // Beside the second move, and after it by its ID.
        let late = create(90, A, 7, &[1], ROOT, "late");
        for place in 0..=sequence.len() {
            let mut rest = sequence.to_vec();
            rest.insert(place, late.clone());
            let mut events = moved.clone();
            let mut past = RefPast::of_tree(moved.iter().chain(&rest));
            let [mut walked, mut checked, mut admitted] = [(); 3].map(|()| MoveTree::default());
            for e in &moved {
                walked.apply(e).unwrap();
                checked.apply_checked(e, &mut past).unwrap().unwrap();
                admitted.apply_admitted(e, &mut past).unwrap();
            }
            let mut in_force = false;
            for (i, e) in rest.iter().enumerate() {
                let ctx = format!("{moves} moves, the late one at {place}, step {i}");
                let before = walked.replay_counters().stored_cover_steps;
                walked.apply(e).unwrap();
                checked.apply_checked(e, &mut past).unwrap().unwrap();
                admitted.apply_admitted(e, &mut past).unwrap();
                events.push(e.clone());
                let late_is_here = i >= place;
                let is_revert = matches!(e.op, TreeOp::Revert { .. });
                in_force ^= i != place;

                assert_eq!(output(&walked), definitional(&events), "{ctx}");
                assert!(walked == checked && walked == admitted, "{ctx}");
                // The late move is never undone, the others all are or none.
                let undone: Vec<OpId> = walked.undone().into_iter().map(|u| u.op).collect();
                let want: Vec<OpId> = moved.iter().map(|e| e.id).collect();
                assert_eq!(undone, if in_force { want } else { vec![] }, "{ctx}");
                // Each turn of the undo makes one pass, once the late move
                // is there.
                let turned = is_revert && late_is_here;
                let visits = walked.replay_counters().stored_cover_steps - before;
                assert_eq!(visits, if turned { pass } else { 0 }, "{ctx}");

                let mut load = TreeLoad::default();
                for e in &events {
                    load.apply_admitted(e, &mut past).unwrap();
                }
                let loaded = load.finish().unwrap();
                assert!(loaded == walked, "{ctx}");
                let visits = loaded.replay_counters().stored_cover_steps;
                let passes = in_force && late_is_here;
                assert_eq!(visits, if passes { pass } else { 0 }, "{ctx}");
            }
        }
    }
}

/// A load of any part of a history is the live tree and the oracle's, and so
/// it stays when the rest arrives late: branches, reverts of reverts, and
/// several reverts of one target, whose order by ID is not that of arrival.
#[test]
fn a_load_of_nested_reverts_equals_definitional_replay() {
    let cfg = TreeUndoConfig {
        control_percent: 65,
        revert_percent: 70,
        max_revert_targets: 5,
        ..TreeUndoConfig::default()
    };
    let (mut nested, mut shared, mut out_of_order) = (0, 0, 0);
    for seed in 0..80 {
        let events = tree_undo_history(&mut Rng::new(0x0d11_4000 + seed), &cfg);
        for order_seed in 0..2 {
            let order = sample_order(&events, seed * 2 + order_seed);
            let arrived: Vec<TreeEvent> = order.iter().map(|&i| events[i].clone()).collect();
            let mut past = RefPast::of_tree(&events);
            let mut listers: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
            let mut reverts = BTreeSet::new();
            for e in &arrived {
                if let TreeOp::Revert { targets } = &e.op {
                    reverts.insert(e.id);
                    nested += targets.iter().filter(|t| reverts.contains(t)).count();
                    for t in targets {
                        listers.entry(*t).or_default().push(e.id);
                    }
                }
            }
            shared += listers.values().filter(|l| l.len() > 1).count();
            out_of_order += listers.values().filter(|l| !l.is_sorted()).count();
            for cut in [arrived.len() / 3, arrived.len() * 2 / 3, arrived.len()] {
                let ctx = format!("seed {seed}, order {order_seed}, cut {cut}");
                let (mut live, mut load) = (MoveTree::default(), TreeLoad::default());
                for e in &arrived[..cut] {
                    live.apply(e).unwrap();
                    load.apply_admitted(e, &mut past).unwrap();
                }
                let mut loaded = load.finish().unwrap();
                assert!(loaded == live, "{ctx}");
                assert_eq!(output(&loaded), definitional(&arrived[..cut]), "{ctx}");
                for e in &arrived[cut..] {
                    live.apply(e).unwrap();
                    loaded.apply_admitted(e, &mut past).unwrap();
                    assert!(loaded == live, "{ctx}, late {:?}", e.id);
                }
                assert_eq!(output(&loaded), definitional(&arrived), "{ctx}");
            }
        }
    }
    let seen = [nested, shared, out_of_order];
    assert!(seen.iter().all(|&n| n > 100), "{seen:?}");
}

/// One order of [`long_covers_equal_definitional_replay`]: the events visited
/// by the passes of a live replica, and by those of its loads.
fn long_cover_run(events: &[TreeEvent], order: &[usize]) -> (u64, u64) {
    let mut past = RefPast::of_tree(events);
    let [mut walked, mut checked, mut admitted] = [(); 3].map(|()| MoveTree::default());
    let mut load = 0;
    let mut applied: Vec<TreeEvent> = Vec::new();
    for &i in order {
        let e = &events[i];
        let before = checked.replay_counters().stored_cover_steps;
        walked.apply(e).unwrap();
        checked.apply_checked(e, &mut past).unwrap().unwrap();
        admitted.apply_admitted(e, &mut past).unwrap();
        applied.push(e.clone());
        assert_eq!(output(&walked), definitional(&applied), "{order:?}");
        assert!(walked == checked && walked == admitted, "{order:?}");
        let counters = [&walked, &checked, &admitted].map(|t| t.replay_counters());
        for c in &counters {
            assert_eq!(c.stored_cover_steps, counters[0].stored_cover_steps);
        }
        for c in &counters[1..] {
            assert_eq!(c.past_walk_steps.total(), 0, "an entry walked: {:?}", e.id);
        }
        // Only a revert finds a stored cover again.
        if !matches!(e.op, TreeOp::Revert { .. }) {
            assert_eq!(counters[0].stored_cover_steps, before, "{:?}", e.id);
        }
        let mut loading = TreeLoad::default();
        for e in &applied {
            loading.apply_admitted(e, &mut past).unwrap();
        }
        assert_eq!(loading.replay_counters().stored_cover_steps, 0);
        let loaded = loading.finish().unwrap();
        assert!(loaded == walked, "{order:?}");
        load += loaded.replay_counters().stored_cover_steps;
    }
    (walked.replay_counters().stored_cover_steps, load)
}

/// The generator reaches the paths that matter: skipped moves (cycles and
/// self-moves), concurrency, delivery orders that are not in timestamp
/// order, undone moves, cancelled undos, and control ops that change the
/// tree. Sampled with the pinned seed.
#[test]
fn generator_covers_skips_undo_and_reordering() {
    let mut runner = TestRunner::new(pinned_config(1));
    let strategy = history_strategy();
    let mut hits: BTreeMap<&str, usize> = BTreeMap::new();
    let samples = 200;
    for _ in 0..samples {
        let history = strategy.new_tree(&mut runner).unwrap().current();
        let events = &history.events;
        let order = causal_order(events).unwrap();
        let mut lamport: BTreeMap<OpId, u64> = BTreeMap::new();
        for e in &order {
            let l = 1 + e.parents.iter().map(|p| lamport[p]).max().unwrap_or(0);
            lamport.insert(e.id, l);
        }
        let out = definitional(events);
        let undone: BTreeSet<OpId> = out.undone.iter().map(|u| u.op).collect();
        let mut moves: Vec<&TreeEvent> = order
            .iter()
            .copied()
            .filter(|e| move_parts(e).is_some() && !undone.contains(&e.id))
            .collect();
        moves.sort_by_key(|e| (lamport[&e.id], e.id));
        let mut tree = Tree::new();
        let (mut skip, mut cycle, mut long_cycle) = (false, false, false);
        for e in moves {
            let (child, new_parent, name) = move_parts(e).unwrap();
            if walks_up_to(&tree, new_parent, child) {
                skip = true;
                cycle |= new_parent != child;
                long_cycle |= cycle_length(&tree, new_parent, child) >= 3;
            } else {
                tree.insert(child, at(new_parent, name));
            }
        }
        let mut levels = BTreeMap::<u64, usize>::new();
        for l in lamport.values() {
            *levels.entry(*l).or_default() += 1;
        }
        let ts = |i: usize| (lamport[&events[i].id], events[i].id);
        let o = sample_order(events, history.order_seeds[0]);
        // A control op that changes the tree: compare the output just
        // before and after it in creation order.
        let tree_changed_by_control = (0..events.len()).any(|i| {
            move_parts(&events[i]).is_none()
                && definitional(&events[..i]).nodes != definitional(&events[..=i]).nodes
        });
        for (name, hit) in [
            ("skipped", skip),
            ("cycle", cycle),
            ("cycle of 3 or more nodes", long_cycle),
            ("concurrent", levels.values().any(|&n| n > 1)),
            ("reordered", o.windows(2).any(|w| ts(w[0]) > ts(w[1]))),
            ("undone", !undone.is_empty()),
            (
                "cancelled",
                out.control.iter().any(|c| c.effective_on.is_empty()),
            ),
            (
                "revert",
                events.iter().any(|e| matches!(e.op, TreeOp::Revert { .. })),
            ),
            ("control changes tree", tree_changed_by_control),
            ("trash", out.nodes.values().any(|e| e.parent == TRASH)),
        ] {
            *hits.entry(name).or_default() += usize::from(hit);
        }
    }
    eprintln!("of {samples} histories: {hits:?}");
    for (name, n) in &hits {
        // Cycles of 3 or more nodes need a chain of two placed moves under
        // a third node, so they are rarer than the others.
        let min = if name.starts_with("cycle of") {
            samples / 40
        } else {
            samples / 4 + 1
        };
        assert!(*n >= min, "too few histories with {name}: {n}");
    }
}
