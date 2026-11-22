//! Move-op fixtures from Kleppmann et al., "A highly-available move
//! operation for replicated trees" (IEEE TPDS 2021), with timestamps derived
//! as in `docs/work/1a-semantics.md` §3: `(lamport, op id)`, where
//! lamport = 1 + max over parents.

use super::order::delivery_orders;
use deve_crdt::tree::{TreeEntry, TreeReplica};
use deve_model::{ActorId, Frontier, IntentId, NodeId, NodeRef, OpId, TreeEvent, TreeMove, TreeOp};
use std::collections::BTreeMap;

/// One fixture: an event set and the tree every replica must reach.
pub struct TreeFixture {
    /// Name, with the paper locator.
    pub name: &'static str,
    /// The events, in no particular order.
    pub events: Vec<TreeEvent>,
    /// Expected `nodes()` after all events.
    pub expected: BTreeMap<NodeId, TreeEntry>,
}

fn mv(id: u64, parents: &[u64], child: NodeId, new_parent: NodeId, name: &str) -> TreeEvent {
    TreeEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        parents: parents
            .iter()
            .map(|&p| OpId::from_u64(p))
            .collect::<Frontier>(),
        op: TreeOp::Move(TreeMove {
            child: NodeRef::Existing(child),
            new_parent,
            name: name.to_owned(),
        }),
    }
}

fn at(parent: NodeId, name: &str) -> TreeEntry {
    TreeEntry {
        parent,
        name: name.to_owned(),
    }
}

const ROOT: NodeId = NodeId::ROOT;
const TRASH: NodeId = NodeId::TRASH;
const A: NodeId = NodeId::from_u64(101);
const B: NodeId = NodeId::from_u64(102);
const C: NodeId = NodeId::from_u64(103);
const A1: NodeId = NodeId::from_u64(111);
const A2: NodeId = NodeId::from_u64(112);
const A3: NodeId = NodeId::from_u64(113);

/// Fig. 1 setup (p. 3): root -> {A, B, C}, A -> {a1, a2, a3}, as a chain of
/// moves with lamport 1..=6 (ids 1..=6).
fn fig1_setup() -> Vec<TreeEvent> {
    vec![
        mv(1, &[], A, ROOT, "A"),
        mv(2, &[1], B, ROOT, "B"),
        mv(3, &[2], C, ROOT, "C"),
        mv(4, &[3], A1, A, "a1"),
        mv(5, &[4], A2, A, "a2"),
        mv(6, &[5], A3, A, "a3"),
    ]
}

fn fig1_expected(a_parent: NodeId) -> BTreeMap<NodeId, TreeEntry> {
    BTreeMap::from([
        (A, at(a_parent, "A")),
        (B, at(ROOT, "B")),
        (C, at(ROOT, "C")),
        (A1, at(A, "a1")),
        (A2, at(A, "a2")),
        (A3, at(A, "a3")),
    ])
}

/// Fig. 2 setup (p. 3): root -> {A, B}, A -> C, lamport 1..=3.
fn fig2_setup() -> Vec<TreeEvent> {
    vec![
        mv(1, &[], A, ROOT, "A"),
        mv(2, &[1], B, ROOT, "B"),
        mv(3, &[2], C, A, "C"),
    ]
}

/// All tree fixtures.
pub fn tree_fixtures() -> Vec<TreeFixture> {
    let mut out = Vec::new();

    // Fig. 1 / §3.5 p. 7: concurrent moves of A; the greater timestamp wins.
    // Both moves have lamport 7, so the op id decides.
    let mut ev = fig1_setup();
    ev.push(mv(7, &[6], A, B, "A")); // replica 1: A under B
    ev.push(mv(8, &[6], A, C, "A")); // replica 2: A under C (greater)
    out.push(TreeFixture {
        name: "move-op Fig. 1, outcome (d): replica 2 has the greater timestamp",
        events: ev,
        expected: fig1_expected(C),
    });
    let mut ev = fig1_setup();
    ev.push(mv(8, &[6], A, B, "A")); // replica 1 (greater)
    ev.push(mv(7, &[6], A, C, "A")); // replica 2
    out.push(TreeFixture {
        name: "move-op Fig. 1, outcome (c): replica 1 has the greater timestamp",
        events: ev,
        expected: fig1_expected(B),
    });

    // Fig. 2 / §3.5 p. 7: a cycle; the move with the lower timestamp wins
    // and the other is skipped.
    let mut ev = fig2_setup();
    ev.push(mv(4, &[3], B, A, "B")); // replica 1: B under A (lower)
    ev.push(mv(5, &[3], A, B, "A")); // replica 2: A under B
    out.push(TreeFixture {
        name: "move-op Fig. 2, outcome (c): replica 1 has the lower timestamp",
        events: ev,
        expected: BTreeMap::from([(A, at(ROOT, "A")), (B, at(A, "B")), (C, at(A, "C"))]),
    });
    let mut ev = fig2_setup();
    ev.push(mv(5, &[3], B, A, "B")); // replica 1
    ev.push(mv(4, &[3], A, B, "A")); // replica 2: A under B (lower)
    out.push(TreeFixture {
        name: "move-op Fig. 2, outcome (d): replica 2 has the lower timestamp",
        events: ev,
        expected: BTreeMap::from([(A, at(B, "A")), (B, at(ROOT, "B")), (C, at(A, "C"))]),
    });

    // §3.6 p. 7: deleting a node can make a previously skipped move with a
    // greater timestamp take effect. m3: B under A; m4 (concurrent, lower
    // id) moves B to trash; m5: A under B, skipped without m4, applied
    // with it.
    out.push(TreeFixture {
        name: "move-op §3.6: a deletion unblocks a skipped move",
        events: vec![
            mv(1, &[], A, ROOT, "A"),
            mv(2, &[1], B, ROOT, "B"),
            mv(3, &[2], B, A, "B"),
            mv(4, &[3], B, TRASH, "B"),
            mv(5, &[3], A, B, "A"),
        ],
        expected: BTreeMap::from([(A, at(B, "A")), (B, at(TRASH, "B"))]),
    });

    // §3.3 p. 6: moving a node under itself is a no-op; a new node so
    // moved is never placed.
    out.push(TreeFixture {
        name: "move-op §3.3: a move under itself is ignored",
        events: vec![mv(1, &[], A, ROOT, "A"), mv(2, &[1], A, A, "A2")],
        expected: BTreeMap::from([(A, at(ROOT, "A"))]),
    });

    out
}

/// Runs every fixture in every causal delivery order (up to `limit` orders
/// each) and checks `nodes()` against the expected tree.
pub fn check_tree_fixtures<R: TreeReplica>(limit: usize) {
    for fixture in tree_fixtures() {
        for order in delivery_orders(&fixture.events, limit) {
            let mut replica = R::default();
            for &i in &order {
                replica
                    .apply(&fixture.events[i])
                    .unwrap_or_else(|e| panic!("{}: order {order:?}: {e}", fixture.name));
            }
            assert_eq!(
                replica.nodes(),
                fixture.expected,
                "{}: order {order:?}",
                fixture.name
            );
        }
    }
}
