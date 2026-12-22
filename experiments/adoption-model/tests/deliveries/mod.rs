//! P1(b): what `MAIN` shows, in every causal delivery order, against the v1
//! kernels.

use crate::kernels::{same_text, same_tree, text_event, tree_event};
use adoption_model::judge::{Entry, History};
use adoption_model::op::{Dag, Ix, Key, Kind, MAIN, Node, Op, Piece, Set};
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_crdt::tree::{MoveTree, TreeReplica};
use std::collections::BTreeMap;

/// The most ops that one history may deliver to the kernels.
const DELIVERIES: usize = 200_000;

#[derive(Clone, Default)]
struct Replica {
    arrived: Set,
    /// What `MAIN` shows, applied to one kernel per graph.
    text: BTreeMap<Dag, EgWalkerText>,
    tree: MoveTree,
}

/// A history in v1 ops, and the ops that stand for each op of the original.
struct Lowered {
    h: History,
    of: Vec<Set>,
}

impl Lowered {
    fn all_of(&self, s: Set) -> Set {
        s.iter().fold(Set::EMPTY, |all, i| all | self.of[i])
    }
}

/// `h` in v1 ops. `None` if v1 has no equal: a decline of a part of an op,
/// or C3's undo and its copies of creating moves.
fn lower(h: &History) -> Option<Lowered> {
    let some = |f: fn(&Op) -> bool| h.all().iter().any(|i| f(h.op(i)));
    if h.has_copies() {
        let is_new = |op: &Op| {
            let creates = matches!(op.kind, Kind::Move { child: None, .. });
            op.is_control() || creates && op.branch != MAIN
        };
        if some(is_new) {
            return None;
        }
    }
    if some(|op| matches!(op.kind, Kind::Decline { .. })) {
        return expand(h);
    }
    let of = h.all().iter().map(Set::one).collect();
    Some(Lowered { h: h.clone(), of })
}

/// DESIGN.md §2, the oracle for `Decline`: every primary op gets an intent
/// of its own, and an `Undo` or a `Decline` becomes one `Undo` per primary
/// op that it covers or names, and one `Revert` for the control ops.
fn expand(h: &History) -> Option<Lowered> {
    let mut low = Lowered {
        h: History::new(adoption_model::rights::everything),
        of: Vec::new(),
    };
    let key = |i: Ix| Key {
        author: h.op(i).author,
        intent: i as u32,
    };
    for i in h.all().iter() {
        let op = h.op(i);
        let rank = h.all().filter(|o| h.op(o).id < op.id).len() as u64;
        let undo = |t: Ix| Kind::Undo { key: key(t) };
        let kinds: Vec<Kind> = match &op.kind {
            Kind::Undo { .. } => h.covers(i).iter().map(undo).collect(),
            Kind::Revert { targets } => vec![Kind::Revert {
                targets: low.all_of(*targets),
            }],
            Kind::Decline { pieces } => {
                let ops: Set = pieces.iter().map(|p| p.op).collect();
                let pieces_of = |t: Ix| match &h.op(t).kind {
                    Kind::Insert { text, .. } => text.chars().count(),
                    Kind::Delete { .. } => h.targets(t).len(),
                    _ => 1,
                };
                let has = |op: Ix, k: usize| pieces.contains(&Piece { op, k });
                if !ops.iter().all(|t| (0..pieces_of(t)).all(|k| has(t, k))) {
                    return None;
                }
                let controls = ops.filter(|t| h.op(t).is_control());
                let mut kinds: Vec<Kind> = (ops - controls).iter().map(undo).collect();
                if !controls.is_empty() {
                    let targets = low.all_of(controls);
                    kinds.push(Kind::Revert { targets });
                }
                kinds
            }
            // A receipt is no text or tree op.
            Kind::Receipt(_) => Vec::new(),
            kind => vec![kind.clone()],
        };
        let mut written = Set::EMPTY;
        for (n, kind) in kinds.into_iter().enumerate() {
            let own = Op {
                id: (rank + 1) * 64 + n as u64,
                author: op.author,
                intent: i as u32,
                branch: MAIN,
                dag: graph_of(&low, op.dag),
                parents: low.all_of(op.parents),
                auth: match graph_of(&low, op.dag) {
                    Dag::Text(Some(created)) => Set::one(created),
                    _ => Set::EMPTY,
                },
                kind: nodes_of(&low, kind),
                link: None,
            };
            written = written.with(low.h.push(own).expect("the expansion is valid v1"));
        }
        low.of.push(written);
    }
    Some(low)
}

fn single(low: &Lowered, i: Ix) -> Ix {
    low.of[i].iter().next().expect("a primary op")
}

fn graph_of(low: &Lowered, dag: Dag) -> Dag {
    match dag {
        Dag::Text(Some(created)) => Dag::Text(Some(single(low, created))),
        other => other,
    }
}

fn nodes_of(low: &Lowered, kind: Kind) -> Kind {
    let node = |n: Node| match n {
        Node::Of(i) => Node::Of(single(low, i)),
        other => other,
    };
    match kind {
        Kind::Move {
            child,
            parent,
            name,
        } => Kind::Move {
            child: child.map(node),
            parent: node(parent),
            name,
        },
        other => other,
    }
}

/// In every causal delivery order: after each op, the kernels that got the
/// ops as `MAIN` came to show them equal the definition at that version.
/// Returns how many ops were delivered, or `None` if v1 cannot say it.
pub fn every_delivery_agrees(h: &History) -> Option<usize> {
    let low = lower(h)?;
    let mut budget = DELIVERIES;
    deliver(h, &low, &Replica::default(), &mut budget);
    Some(DELIVERIES - budget)
}

fn deliver(h: &History, low: &Lowered, at: &Replica, budget: &mut usize) {
    let ready = |&i: &usize| !at.arrived.has(i) && h.past(i).within(at.arrived);
    for i in h.all().iter().filter(ready) {
        *budget = budget.checked_sub(1).expect("too many delivery orders");
        let mut next = at.clone();
        next.arrived = at.arrived.with(i);
        let view = h.view(next.arrived, MAIN);
        let shown = low.all_of(view);
        for o in (shown - low.all_of(h.view(at.arrived, MAIN))).iter() {
            match low.h.op(o).dag {
                Dag::Tree => {
                    let event = tree_event(&low.h, low.h.op(o));
                    next.tree.apply(&event).expect("a replayable view");
                }
                dag => {
                    let event = text_event(&low.h, low.h.op(o));
                    let doc = next.text.entry(dag).or_default();
                    doc.apply(&event).expect("a replayable view");
                }
            }
        }
        for (&dag, doc) in &next.text {
            same_text(&low.h, low.h.in_dag(shown, dag), dag, doc);
        }
        same_tree(&low.h, low.h.in_dag(shown, Dag::Tree), &next.tree);
        same_shown(h, view, low, shown);
        deliver(h, low, &next, budget);
    }
}

/// What the definition shows for the history and for its v1 form.
fn same_shown(h: &History, view: Set, low: &Lowered, shown: Set) {
    let (own, lowered) = (h.shown(view), low.h.shown(shown));
    for (dag, chars) in &own.text {
        let other = lowered.text.get(&graph_of(low, *dag));
        let other = other.map_or(String::new(), |c| low.h.string(c));
        assert_eq!(h.string(chars), other, "{dag:?} at {view:?}");
    }
    let node = |n: Node| match n {
        Node::Of(i) => Node::Of(single(low, i)),
        other => other,
    };
    let tree = own.tree.iter().map(|(&n, e)| {
        let entry = Entry {
            parent: node(e.parent),
            name: e.name.clone(),
        };
        (node(n), entry)
    });
    assert_eq!(
        tree.collect::<BTreeMap<_, _>>(),
        lowered.tree,
        "tree at {view:?}"
    );
}
