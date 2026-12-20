//! `undo.intent` and `redo.ops` in Claude's command oracle (P5-6, step 5), from
//! `docs/work/2-s2.md` §2.1, §2.3 (control ops in a request), §2.4, §2.6 and
//! §2.7, `docs/work/2-p5.md` (6d, owner item 3 (d), (f), (h) and (i)),
//! `docs/work/2-s1.md` §3 (tag `0x0003`) and `docs/work/1b-undo.md` §1, §2 and
//! §5 (V1 to V3), never from the builder.
//!
//! Under rules v1 no horizon exists, so an op's undo state is one bit.

use super::{Call, Decision, World, visible};
use deve_ledger::store::codec::Detail;
use deve_ledger::{encode, op_id};
use deve_model::{ActorId, Caps, CharId, IntentKey, NodeId, Op, OpId, Payload, Target};
use std::collections::{BTreeMap, BTreeSet};

/// What a control command asks for.
#[derive(Clone, Copy, Debug)]
pub enum Control<'a> {
    Undo(IntentKey),
    Redo(&'a BTreeSet<OpId>),
}

pub struct ControlChange<'a> {
    pub call: Call<'a>,
    pub control: Control<'a>,
    /// The longest body a frame may have (G9).
    pub body_limit: usize,
}

/// One DAG of a control request, the tree before every document, and the
/// documents by raw ID.
type Dag = Option<NodeId>;

fn target(dag: Dag) -> Target {
    dag.map_or(Target::Tree, Target::Doc)
}

fn primary(op: &Op) -> bool {
    matches!(
        op.payload,
        Payload::Insert { .. } | Payload::Delete { .. } | Payload::Move(_)
    )
}

/// `1b-undo.md` §1 and §2 at the version `v` of one DAG: the primary ops that
/// an effective `Undo` covers. A control op is effective when no effective
/// `Revert` of `v` lists it.
pub fn undone(view: &BTreeMap<OpId, &Op>, v: &BTreeSet<OpId>) -> BTreeSet<OpId> {
    fn effective(c: OpId, reverts: &[(OpId, &[OpId])], memo: &mut BTreeMap<OpId, bool>) -> bool {
        if let Some(&known) = memo.get(&c) {
            return known;
        }
        let listing = reverts.iter().filter(|(_, targets)| targets.contains(&c));
        let cancelled = listing
            .map(|(r, _)| *r)
            .collect::<Vec<_>>()
            .into_iter()
            .any(|r| effective(r, reverts, memo));
        memo.insert(c, !cancelled);
        !cancelled
    }
    let reverts: Vec<(OpId, &[OpId])> = v
        .iter()
        .filter_map(|id| match &view[id].payload {
            Payload::Revert { targets } => Some((*id, targets.as_slice())),
            _ => None,
        })
        .collect();
    let mut memo = BTreeMap::new();
    let mut out = BTreeSet::new();
    for id in v {
        let Payload::Undo { target } = &view[id].payload else {
            continue;
        };
        if !effective(*id, &reverts, &mut memo) {
            continue;
        }
        // What the undo covers: the intent's primary ops in its replay past.
        let mut seen = BTreeSet::new();
        let mut stack = vec![*id];
        while let Some(o) = stack.pop() {
            if !seen.insert(o) {
                continue;
            }
            let op = view[&o];
            stack.extend(op.parents.iter().copied());
            if primary(op) && op.author == target.author && op.intent == target.intent {
                out.insert(o);
            }
        }
    }
    out
}

impl World {
    /// V3: the level of an admitted control op, as a capability.
    fn level(&self, id: OpId) -> u16 {
        let op = &self.ops[&id];
        match &op.payload {
            Payload::Undo { target } if target.author == op.author => Caps::UNDO_OWN,
            Payload::Undo { .. } => Caps::UNDO_ANY,
            Payload::Revert { targets } => {
                let edges = targets.iter().map(|t| self.edge(op.author, *t));
                edges.max().unwrap()
            }
            other => panic!("no level: {other:?}"),
        }
    }

    /// V3's `edge(a, t)`.
    fn edge(&self, author: ActorId, t: OpId) -> u16 {
        if self.ops[&t].author == author {
            self.level(t)
        } else {
            Caps::UNDO_ANY
        }
    }

    /// The document's visible characters, each with its value and author.
    fn attributed(view: &BTreeMap<OpId, &Op>) -> Vec<(CharId, char, ActorId)> {
        let text = Self::text(view).into_iter();
        text.map(|(c, value)| (c, value, view[&c.op].author))
            .collect()
    }

    /// `undo.intent` and `redo.ops`, in owner item 3 (d)'s order for a control
    /// request.
    pub fn control(&self, change: &ControlChange<'_>) -> Decision {
        let c = &change.call;
        let past = match self.admit(c) {
            Ok(past) => past,
            Err(refusal) => return *refusal,
        };

        // The targets in `B = view(closure_L(base), branch)`.
        let in_b = |id: &OpId| {
            let op = self.ops.get(id)?;
            (past.contains(id) && visible(op, c.branch)).then_some(op)
        };
        let dag = |op: &Op| match op.target {
            Target::Tree => None,
            Target::Doc(doc) => Some(doc),
            Target::Repository => panic!("no branch view"),
        };
        let mut payloads: BTreeMap<Dag, Payload> = BTreeMap::new();
        let level = match change.control {
            Control::Undo(target) => {
                for op in self.ops.keys().filter_map(in_b) {
                    if primary(op) && op.author == target.author && op.intent == target.intent {
                        payloads.insert(dag(op), Payload::Undo { target });
                    }
                }
                if payloads.is_empty() {
                    return Decision::Refused("EmptyUndo", Detail::None);
                }
                if target.author == c.author {
                    Caps::UNDO_OWN
                } else {
                    Caps::UNDO_ANY
                }
            }
            Control::Redo(targets) => {
                let mut groups: BTreeMap<Dag, BTreeSet<OpId>> = BTreeMap::new();
                for id in targets {
                    match in_b(id) {
                        Some(op) if matches!(op.payload, Payload::Undo { .. }) => {
                            groups.entry(dag(op)).or_default().insert(*id);
                        }
                        _ => return Decision::Refused("InvalidRevert", Detail::None),
                    }
                }
                let Some(level) = targets.iter().map(|t| self.edge(c.author, *t)).max() else {
                    return Decision::Refused("InvalidRevert", Detail::None);
                };
                for (dag, group) in groups {
                    let targets = group.into_iter().collect();
                    payloads.insert(dag, Payload::Revert { targets });
                }
                level
            }
        };

        let grant = match self.select_grant(c.host_key, c.author, c.branch, level, c.now_ms) {
            Ok(g) => g,
            Err(refusal) => return *refusal,
        };

        // One op per DAG on that DAG's exact heads at `B`.
        let view = |set: Option<&BTreeSet<OpId>>, dag: Dag| match dag {
            None => self.tree_view(set, c.branch),
            Some(doc) => self.text_view(set, c.branch, doc),
        };
        let ops: Vec<(Dag, Op)> = payloads
            .into_iter()
            .map(|(dag, payload)| {
                let parents = Self::heads(&view(Some(&past), dag)).into_iter().collect();
                let witnesses = dag.map(|doc| OpId(doc.0)).into_iter().chain([grant]);
                let auth_deps = self.auth_deps(&parents, &witnesses.collect());
                let op = Self::op(c, target(dag), grant, parents, auth_deps, payload);
                (dag, op)
            })
            .collect();
        for (_, op) in &ops {
            if let Some(refusal) = Self::fits(op, change.body_limit) {
                return refusal;
            }
        }

        // The preview: each DAG of `C` with the request's own op. A map by ID
        // holds an op that `C` already has once.
        let after = |dag: Dag| {
            let own = ops.iter().find(|(d, _)| *d == dag);
            let mut v = view(None, dag);
            v.extend(own.map(|(_, op)| (op_id(&encode(op)), op)));
            v
        };
        let tree_b = Self::replay(&view(Some(&past), None));
        let (before_tree, after_tree) =
            (Self::replay(&view(None, None)), Self::replay(&after(None)));
        for doc in ops.iter().filter_map(|(dag, _)| *dag) {
            if Self::breaker(&after_tree, doc).is_none() {
                continue;
            }
            if let Some(refusal) = self.document_state(c, doc, &tree_b, &before_tree) {
                return refusal;
            }
        }
        let changed = |dag: Dag| match dag {
            None => before_tree != after_tree,
            Some(_) => Self::attributed(&view(None, dag)) != Self::attributed(&after(dag)),
        };
        let flags = ops.iter().map(|(dag, _)| (target(*dag), changed(*dag)));
        let detail = Detail::VisibleChanged(flags.collect());
        Decision::Plan(ops.into_iter().map(|(_, op)| op).collect(), detail)
    }
}
