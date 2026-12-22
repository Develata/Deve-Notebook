//! From the model to the v1 kernels: events, and the outputs that must be
//! equal.

use adoption_model::judge::History;
use adoption_model::op::{Dag, Ix, Key, Kind, Node, Op, Set};
use deve_crdt::text::{TextReplica, VisibleChar};
use deve_crdt::tree::{MoveTree, TreeEntry, TreeReplica};
use deve_crdt::{ControlState, UndoneOp};
use deve_model::{
    ActorId, CharId, Frontier, IntentId, IntentKey, NodeId, NodeKind, NodeRef, OpId, TextEvent,
    TextOp, TreeEvent, TreeMove, TreeOp,
};
use std::collections::BTreeMap;

fn op_id(h: &History, i: Ix) -> OpId {
    OpId::from_u64(h.op(i).id)
}

fn frontier(h: &History, s: Set) -> Frontier {
    s.iter().map(|i| op_id(h, i)).collect()
}

fn intent_key(k: Key) -> IntentKey {
    IntentKey {
        author: ActorId::from_u64(k.author.0.into()),
        intent: IntentId::from_u64(k.intent.into()),
    }
}

fn node_id(h: &History, n: Node) -> NodeId {
    match n {
        Node::Root => NodeId::ROOT,
        Node::Trash => NodeId::TRASH,
        Node::Of(i) => NodeId(op_id(h, i).0),
    }
}

/// `Revert` targets are sorted by op ID on the wire. The model's are a set.
fn targets(h: &History, s: Set) -> Vec<OpId> {
    let mut ids: Vec<OpId> = s.iter().map(|i| op_id(h, i)).collect();
    ids.sort_unstable();
    ids
}

fn u32_of(n: usize) -> u32 {
    n.try_into().expect("a small number")
}

/// `op` is given apart from `h`, because it may be one that `h` refuses.
pub fn text_event(h: &History, op: &Op) -> TextEvent {
    let key = intent_key(op.key());
    TextEvent {
        id: OpId::from_u64(op.id),
        author: key.author,
        intent: key.intent,
        text_parents: frontier(h, op.parents),
        auth_deps: Frontier::root(),
        op: match &op.kind {
            Kind::Insert { pos, text } => TextOp::Insert {
                pos: u32_of(*pos),
                text: text.clone(),
            },
            Kind::Delete { pos, len } => TextOp::Delete {
                pos: u32_of(*pos),
                len: u32_of(*len),
            },
            Kind::Undo { key } => TextOp::Undo {
                target: intent_key(*key),
            },
            Kind::Revert { targets: t } => TextOp::Revert {
                targets: targets(h, *t),
            },
            other => panic!("not a text op: {other:?}"),
        },
    }
}

pub fn tree_event(h: &History, op: &Op) -> TreeEvent {
    let key = intent_key(op.key());
    TreeEvent {
        id: OpId::from_u64(op.id),
        author: key.author,
        intent: key.intent,
        parents: frontier(h, op.parents),
        op: match &op.kind {
            Kind::Move {
                child,
                parent,
                name,
            } => TreeOp::Move(TreeMove {
                child: match child {
                    None => NodeRef::New(NodeKind::Dir),
                    Some(n) => NodeRef::Existing(node_id(h, *n)),
                },
                new_parent: node_id(h, *parent),
                name: name.clone(),
            }),
            Kind::Undo { key } => TreeOp::Undo {
                target: intent_key(*key),
            },
            Kind::Revert { targets: t } => TreeOp::Revert {
                targets: targets(h, *t),
            },
            other => panic!("not a tree op: {other:?}"),
        },
    }
}

fn visible(h: &History, s: Set, dag: Dag) -> Vec<VisibleChar> {
    let shown = h.visible(s, dag).into_iter().map(|c| VisibleChar {
        id: CharId {
            op: op_id(h, c.op),
            offset: u32_of(c.k),
        },
        value: h.value(c),
        author: ActorId::from_u64(h.author(c).0.into()),
    });
    shown.collect()
}

fn undone(h: &History, s: Set) -> Vec<UndoneOp> {
    let state = h.state(s);
    let undoes = |u: Ix, o: Ix| matches!(h.op(u).kind, Kind::Undo { .. }) && h.covers(u).has(o);
    let mut out: Vec<UndoneOp> = state
        .undone
        .iter()
        .map(|o| UndoneOp {
            op: op_id(h, o),
            covered_by: targets(h, state.effective.filter(|u| undoes(u, o))),
        })
        .collect();
    out.sort_by_key(|u| u.op);
    out
}

fn control(h: &History, s: Set) -> Vec<ControlState> {
    let effective = h.state(s).effective;
    let mut out: Vec<ControlState> = s
        .filter(|c| h.op(c).is_control())
        .iter()
        .map(|c| ControlState {
            id: op_id(h, c),
            author: ActorId::from_u64(h.op(c).author.0.into()),
            effective_on: if effective.has(c) {
                targets(h, h.reach(c))
            } else {
                Vec::new()
            },
        })
        .collect();
    out.sort_by_key(|c| c.id);
    out
}

fn nodes(h: &History, s: Set) -> BTreeMap<NodeId, TreeEntry> {
    let tree = h.tree(s).into_iter().map(|(n, e)| {
        let parent = node_id(h, e.parent);
        let entry = TreeEntry {
            parent,
            name: e.name,
        };
        (node_id(h, n), entry)
    });
    tree.collect()
}

pub fn same_text<R: TextReplica>(h: &History, s: Set, dag: Dag, replica: &R) {
    assert_eq!(visible(h, s, dag), replica.visible(), "visible() at {s:?}");
    assert_eq!(undone(h, s), replica.undone(), "undone() at {s:?}");
    assert_eq!(control(h, s), replica.control(), "control() at {s:?}");
}

pub fn same_tree(h: &History, s: Set, replica: &MoveTree) {
    assert_eq!(nodes(h, s), replica.nodes(), "nodes() at {s:?}");
    assert_eq!(undone(h, s), replica.undone(), "undone() at {s:?}");
    assert_eq!(control(h, s), replica.control(), "control() at {s:?}");
}
