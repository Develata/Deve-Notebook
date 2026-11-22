//! A replica-free model of undo-aware text (`docs/work/1b-undo.md` §2–§3.2,
//! rules v1), so that the generators and the exhaustive enumeration can keep
//! positions in range without depending on either replica under test
//! (B3 U4, `docs/work/1b-b3.md`).
//!
//! It is test support, not a third replica: it favours brevity over speed
//! and recomputes the whole undo state at every query. It is checked
//! against the hand-derived undo fixtures (`tests/testkit.rs`) and, at
//! integration, against `ReferenceText` after every generated event.
//!
//! # Character order from a 1a shadow
//!
//! Undo never moves a character (spec §3.1): the FugueMax tree depends only
//! on the inserts and their origins. The model therefore keeps the tree in
//! a 1a [`ReferenceText`] that receives the inserts only (the *shadow*) and
//! keeps everything else itself. An insert at visible position `pos` of its
//! parent version `V` has the left origin `L`, the `(pos − 1)`-th
//! undo-aware visible character of `V` (or the root), and the right origin
//! the node after `L` in the traversal of `tree(V)`, invisible nodes
//! included (§3.2). The shadow gets the same insert at position
//! `1 + index of L` in that traversal (0 for the root), with the inserts of
//! `V` as parents. The shadow has no deletes, so its visible sequence at
//! the inserts of `V` *is* the traversal of `tree(V)`: its left origin is
//! `L`, its right origin is the same next node, and whether `L` has a right
//! child in `tree(V)` is the same question. So the shadow builds the same
//! nodes, with the same `CharId`s, values and authors, and its global order
//! restricted to `V` is the traversal of `tree(V)`.
//!
//! # Undo state (rules v1)
//!
//! The horizon is empty (D31). At a version `V`:
//!
//! - a control op is *effective* iff no effective `Revert` in `V` lists it.
//!   A `Revert` that lists `c` has `c` in its closure, so its closure is
//!   strictly larger; deciding control ops by decreasing closure size
//!   decides every `Revert` before its targets (the unique solution of §2);
//! - an `Undo u` covers a primary op `o` iff `key(o) = u.target` and
//!   `o ∈ closure(u)`; `o` is undone iff an effective `Undo` covers it;
//! - a character is visible iff its insert is in `V` and not undone, and no
//!   delete in `V` that is not undone targets it (§3.1). A delete's targets
//!   are fixed at its parent version when it is applied.

use crate::text::{ReferenceText, TextReplica, VisibleChar};
use crate::{ControlState, ReplayError, UndoneOp};
use deve_model::{ActorId, CharId, Frontier, IntentKey, OpId, TextEvent, TextOp};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

/// What the model records about an applied op.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Kind {
    /// An insert; its characters live in the shadow.
    Insert,
    /// A delete and the characters it targeted at its parent version.
    Delete(BTreeSet<CharId>),
    /// An `Undo` of an intent key.
    Undo(IntentKey),
    /// A `Revert` of control ops.
    Revert(Vec<OpId>),
}

/// One applied op.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Applied {
    author: ActorId,
    key: IntentKey,
    /// Causal closure over `text_parents`, the op included.
    closure: BTreeSet<OpId>,
    kind: Kind,
}

impl Applied {
    fn is_control(&self) -> bool {
        matches!(self.kind, Kind::Undo(_) | Kind::Revert(_))
    }
}

/// The undo state of one version.
struct State {
    /// Effective control ops.
    effective: BTreeSet<OpId>,
    /// Undone primary ops and the effective `Undo`s covering each,
    /// ascending.
    undone: BTreeMap<OpId, Vec<OpId>>,
}

/// The undo-aware text model (module docs). Accepts events in any causal
/// order through [`TextReplica`]; [`UndoTextModel::visible_at`] answers for
/// any causally closed version of the applied events.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct UndoTextModel {
    /// The 1a tree of every applied insert (module docs).
    shadow: ReferenceText,
    /// Every applied op.
    ops: BTreeMap<OpId, Applied>,
}

impl UndoTextModel {
    /// The causal closure of `frontier` over applied ops.
    ///
    /// Precondition: every op of `frontier` has been applied.
    pub fn version(&self, frontier: &Frontier) -> BTreeSet<OpId> {
        frontier
            .iter()
            .flat_map(|op| &self.ops[op].closure)
            .copied()
            .collect()
    }

    fn state(&self, version: &BTreeSet<OpId>) -> State {
        let mut controls: Vec<OpId> = version
            .iter()
            .copied()
            .filter(|id| self.ops[id].is_control())
            .collect();
        // Every Revert before its targets (module docs).
        controls.sort_by_key(|id| Reverse(self.ops[id].closure.len()));
        let mut cancelled = BTreeSet::new();
        let mut effective = BTreeSet::new();
        for c in controls {
            if cancelled.contains(&c) {
                continue;
            }
            effective.insert(c);
            if let Kind::Revert(targets) = &self.ops[&c].kind {
                cancelled.extend(targets.iter().copied());
            }
        }
        let mut undone: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
        for &u in &effective {
            for o in self.covered(u) {
                undone.entry(o).or_default().push(u);
            }
        }
        for by in undone.values_mut() {
            by.sort_unstable();
        }
        State { effective, undone }
    }

    /// The primary ops the `Undo` `u` covers; empty for any other op.
    fn covered(&self, u: OpId) -> BTreeSet<OpId> {
        let Kind::Undo(target) = self.ops[&u].kind else {
            return BTreeSet::new();
        };
        self.ops[&u]
            .closure
            .iter()
            .copied()
            .filter(|o| !self.ops[o].is_control() && self.ops[o].key == target)
            .collect()
    }

    /// `reach(c)` (spec U9): what an `Undo` covers, or the union of the
    /// reach of a `Revert`'s targets.
    fn reach(&self, c: OpId) -> BTreeSet<OpId> {
        match &self.ops[&c].kind {
            Kind::Undo(_) => self.covered(c),
            Kind::Revert(targets) => targets.iter().flat_map(|&t| self.reach(t)).collect(),
            Kind::Insert | Kind::Delete(_) => BTreeSet::new(),
        }
    }

    /// The undo-aware visible characters of `version`, a causally closed
    /// set of applied ops, in document order.
    pub fn visible_at(&self, version: &BTreeSet<OpId>) -> Vec<VisibleChar> {
        let state = self.state(version);
        let deleted: BTreeSet<CharId> = version
            .iter()
            .filter(|d| !state.undone.contains_key(d))
            .filter_map(|d| match &self.ops[d].kind {
                Kind::Delete(targets) => Some(targets),
                _ => None,
            })
            .flatten()
            .copied()
            .collect();
        self.shadow
            .visible()
            .into_iter()
            .filter(|c| {
                version.contains(&c.id.op)
                    && !state.undone.contains_key(&c.id.op)
                    && !deleted.contains(&c.id)
            })
            .collect()
    }

    /// Every applied op.
    fn all(&self) -> BTreeSet<OpId> {
        self.ops.keys().copied().collect()
    }

    /// Checks `event` (the V1 shape rules and the 1a checks, in the error
    /// precedence of `docs/work/1b-b3.md` U0) and computes what it adds,
    /// without changing `self`.
    fn prepare(&self, event: &TextEvent) -> Result<(Applied, Option<TextEvent>), ReplayError> {
        if self.ops.contains_key(&event.id) {
            return Err(ReplayError::DuplicateEvent(event.id));
        }
        if let Some(&parent) = event
            .text_parents
            .iter()
            .find(|p| !self.ops.contains_key(p))
        {
            return Err(ReplayError::MissingParent {
                event: event.id,
                parent,
            });
        }
        let base = self.version(&event.text_parents);
        let mut shadow_event = None;
        let kind = match &event.op {
            TextOp::Insert { pos, text } => {
                if text.is_empty() {
                    return Err(ReplayError::EmptyOperation(event.id));
                }
                if u64::try_from(text.chars().count()).unwrap_or(u64::MAX) > u64::from(u32::MAX) {
                    return Err(ReplayError::InsertTooLong(event.id));
                }
                let visible = self.visible_at(&base);
                let p = usize::try_from(*pos).unwrap_or(usize::MAX);
                if p > visible.len() {
                    return Err(out_of_range(event.id, *pos, 0, visible.len()));
                }
                // The traversal of tree(base), invisible nodes included.
                let all: Vec<CharId> = self
                    .shadow
                    .visible()
                    .into_iter()
                    .map(|c| c.id)
                    .filter(|c| base.contains(&c.op))
                    .collect();
                let shadow_pos = match p {
                    0 => 0,
                    _ => {
                        let left = visible[p - 1].id;
                        1 + all.iter().position(|&c| c == left).expect("visible ⊆ all")
                    }
                };
                shadow_event = Some(TextEvent {
                    text_parents: base
                        .iter()
                        .copied()
                        .filter(|o| self.ops[o].kind == Kind::Insert)
                        .collect(),
                    op: TextOp::Insert {
                        pos: u32::try_from(shadow_pos).expect("a u32 document"),
                        text: text.clone(),
                    },
                    ..event.clone()
                });
                Kind::Insert
            }
            TextOp::Delete { pos, len } => {
                if *len == 0 {
                    return Err(ReplayError::EmptyOperation(event.id));
                }
                let visible = self.visible_at(&base);
                let end = u64::from(*pos) + u64::from(*len);
                if end > u64::try_from(visible.len()).unwrap_or(u64::MAX) {
                    return Err(out_of_range(event.id, *pos, *len, visible.len()));
                }
                let (start, end) = (*pos as usize, end as usize);
                Kind::Delete(visible[start..end].iter().map(|c| c.id).collect())
            }
            TextOp::Undo { target } => {
                let covers = base
                    .iter()
                    .any(|o| !self.ops[o].is_control() && self.ops[o].key == *target);
                if !covers {
                    return Err(ReplayError::EmptyUndo(event.id));
                }
                Kind::Undo(*target)
            }
            TextOp::Revert { targets } => {
                let sorted = targets.windows(2).all(|w| w[0] < w[1]);
                let in_past = targets
                    .iter()
                    .all(|t| base.contains(t) && self.ops[t].is_control());
                if targets.is_empty() || !sorted || !in_past {
                    return Err(ReplayError::InvalidRevert(event.id));
                }
                Kind::Revert(targets.clone())
            }
        };
        let mut closure = base;
        closure.insert(event.id);
        let applied = Applied {
            author: event.author,
            key: IntentKey {
                author: event.author,
                intent: event.intent,
            },
            closure,
            kind,
        };
        Ok((applied, shadow_event))
    }
}

fn out_of_range(event: OpId, pos: u32, len: u32, visible: usize) -> ReplayError {
    ReplayError::OutOfRange {
        event,
        pos,
        len,
        visible: u32::try_from(visible).unwrap_or(u32::MAX),
    }
}

impl TextReplica for UndoTextModel {
    /// All checks run before any mutation, so an error leaves `self`
    /// unchanged.
    fn apply(&mut self, event: &TextEvent) -> Result<(), ReplayError> {
        let (applied, shadow_event) = self.prepare(event)?;
        if let Some(e) = shadow_event {
            self.shadow
                .apply(&e)
                .expect("the shadow insert is valid at the shadow version (module docs)");
        }
        self.ops.insert(event.id, applied);
        Ok(())
    }

    fn visible(&self) -> Vec<VisibleChar> {
        self.visible_at(&self.all())
    }

    fn undone(&self) -> Vec<UndoneOp> {
        self.state(&self.all())
            .undone
            .into_iter()
            .map(|(op, covered_by)| UndoneOp { op, covered_by })
            .collect()
    }

    fn control(&self) -> Vec<ControlState> {
        let state = self.state(&self.all());
        self.ops
            .iter()
            .filter(|(_, a)| a.is_control())
            .map(|(&id, a)| ControlState {
                id,
                author: a.author,
                effective_on: if state.effective.contains(&id) {
                    self.reach(id).into_iter().collect()
                } else {
                    Vec::new()
                },
            })
            .collect()
    }
}
