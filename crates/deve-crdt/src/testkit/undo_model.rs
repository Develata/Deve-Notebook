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
//!
//! # Capacity
//!
//! A valid visible position maps to a shadow position at least as large,
//! since hidden characters may precede it; when that exceeds `u32::MAX`,
//! the largest position a [`TextOp`] can name, `apply` returns
//! `CapacityExceeded` after every validity check and leaves the model
//! unchanged (a replica limit, `docs/work/1a-semantics.md` §2).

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
    /// Test-only bound on shadow positions below `u32::MAX`, so that
    /// `CapacityExceeded` can be tested without four billion characters.
    #[cfg(test)]
    limit: Option<u32>,
}

impl UndoTextModel {
    /// The largest shadow position: `u32::MAX`, the largest position a
    /// [`TextOp`] can name (lower in unit tests).
    fn shadow_limit(&self) -> u32 {
        #[cfg(test)]
        if let Some(limit) = self.limit {
            return limit;
        }
        u32::MAX
    }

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
    ///
    /// An explicit worklist with a `visited` set: every control op that `c`
    /// reaches through `Revert` targets is expanded once per query, however
    /// many target paths lead to it (a recursive union expands it once per
    /// path, exponentially many on a chain of `Revert`s of the previous
    /// two), and the depth of the chain costs no stack.
    fn reach(&self, c: OpId) -> BTreeSet<OpId> {
        let mut reach = BTreeSet::new();
        let mut visited = BTreeSet::from([c]);
        let mut work = vec![c];
        while let Some(x) = work.pop() {
            match &self.ops[&x].kind {
                Kind::Undo(_) => reach.extend(self.covered(x)),
                Kind::Revert(targets) => {
                    work.extend(targets.iter().copied().filter(|&t| visited.insert(t)));
                }
                Kind::Insert | Kind::Delete(_) => {}
            }
        }
        reach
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
                // A valid visible position can map past `u32::MAX` when
                // hidden characters precede it: a replica limit, reported
                // after every validity check (`1a-semantics.md` §2) and
                // before any mutation.
                let shadow_pos = u32::try_from(shadow_pos)
                    .ok()
                    .filter(|&q| q <= self.shadow_limit())
                    .ok_or(ReplayError::CapacityExceeded(event.id))?;
                shadow_event = Some(TextEvent {
                    text_parents: base
                        .iter()
                        .copied()
                        .filter(|o| self.ops[o].kind == Kind::Insert)
                        .collect(),
                    op: TextOp::Insert {
                        pos: shadow_pos,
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

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::IntentId;

    const A: ActorId = ActorId::from_u64(1);

    fn event(id: u64, parent: Option<u64>, intent: u64, op: TextOp) -> TextEvent {
        TextEvent {
            id: OpId::from_u64(id),
            author: A,
            intent: IntentId::from_u64(intent),
            text_parents: parent.into_iter().map(OpId::from_u64).collect(),
            auth_deps: Frontier::root(),
            op,
        }
    }

    fn insert(pos: u32, text: &str) -> TextOp {
        TextOp::Insert {
            pos,
            text: text.to_owned(),
        }
    }

    /// The U4 review's Fibonacci-shaped chain: an insert `x` (op 1), its
    /// `Undo` `c_0` (op 2), `c_1 = Revert [c_0]` and, for `i ≥ 2`,
    /// `c_i = Revert [c_(i−2), c_(i−1)]`, each on the previous event. A
    /// recursive `reach` expands `c_i` once per path to it, Fibonacci many
    /// times; the worklist visits it once per query.
    ///
    /// Expected, by induction from the last op down: `c_n` is effective,
    /// and `c_i` is effective iff neither `c_(i+1)` nor `c_(i+2)` (the ops
    /// that list it) is, so iff `n − i ≡ 0 (mod 3)`. Every `reach` is
    /// `{x}`. With `n = 39`, `c_0` is effective and `x` is undone.
    #[test]
    fn reach_of_a_fibonacci_revert_chain_is_linear() {
        const N: u64 = 39;
        let mut model = UndoTextModel::default();
        model.apply(&event(1, None, 1, insert(0, "x"))).unwrap();
        let key = IntentKey {
            author: A,
            intent: IntentId::from_u64(1),
        };
        model
            .apply(&event(2, Some(1), 100, TextOp::Undo { target: key }))
            .unwrap();
        let c = |i: u64| OpId::from_u64(2 + i);
        for i in 1..=N {
            let targets = if i == 1 {
                vec![c(0)]
            } else {
                vec![c(i - 2), c(i - 1)]
            };
            model
                .apply(&event(
                    2 + i,
                    Some(1 + i),
                    100 + i,
                    TextOp::Revert { targets },
                ))
                .unwrap();
        }
        let x = OpId::from_u64(1);
        let want: Vec<ControlState> = (0..=N)
            .map(|i| ControlState {
                id: c(i),
                author: A,
                effective_on: if (N - i).is_multiple_of(3) {
                    vec![x]
                } else {
                    vec![]
                },
            })
            .collect();
        assert_eq!(model.control(), want);
        assert_eq!(
            model.undone(),
            vec![UndoneOp {
                op: x,
                covered_by: vec![c(0)],
            }]
        );
        assert!(model.visible().is_empty());
    }

    /// The U4 review's overflow, scaled down to a shadow limit `L = 3`:
    /// `L` characters, `z` appended by another intent at position `L`
    /// (shadow position `L`, allowed), then the first insert undone. Only
    /// `z` is visible, so visible position 1 is valid, but it maps to
    /// shadow position `L + 1`: `CapacityExceeded`, and the model is
    /// unchanged. Position 0 still works.
    #[test]
    fn a_shadow_position_past_the_limit_is_a_capacity_error() {
        let mut model = UndoTextModel {
            limit: Some(3),
            ..UndoTextModel::default()
        };
        model.apply(&event(1, None, 1, insert(0, "abc"))).unwrap();
        model.apply(&event(2, Some(1), 2, insert(3, "z"))).unwrap();
        let key = IntentKey {
            author: A,
            intent: IntentId::from_u64(1),
        };
        model
            .apply(&event(3, Some(2), 9, TextOp::Undo { target: key }))
            .unwrap();
        let shown: Vec<char> = model.visible().iter().map(|c| c.value).collect();
        assert_eq!(shown, ['z']);
        let before = model.clone();
        assert_eq!(
            model.apply(&event(4, Some(3), 4, insert(1, "y"))),
            Err(ReplayError::CapacityExceeded(OpId::from_u64(4)))
        );
        assert_eq!(model, before);
        model.apply(&event(4, Some(3), 4, insert(0, "y"))).unwrap();
        let shown: Vec<char> = model.visible().iter().map(|c| c.value).collect();
        assert_eq!(shown, ['y', 'z']);
    }
}
