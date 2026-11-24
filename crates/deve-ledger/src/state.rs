//! The in-memory store of the ledger: one record per stored `OpId`, the
//! reverse dependency index the fixpoint walks, the retained control levels
//! and the revocation index, and the two notions of past (undo spec §1).
//!
//! # Invariants (between calls of the ledger's public methods)
//!
//! - **S1, append only.** `records[i]` is never removed; `index` maps
//!   exactly the stored `OpId`s to their position, which is also their
//!   arrival order.
//! - **S2, originals.** Every record passed stages 1–6 with its stored
//!   `signature`, the first copy of that body that verified (§A.4).
//! - **S3, resolved links.** A record in state `Admitted` has `parents`
//!   and `deps` filled with the positions of its own-DAG parents and of all
//!   its dependencies (`parents ∪ auth_deps`), each of them `Admitted` too.
//!   Records in any other state have both lists empty.
//! - **S4, waiting.** `waiting[x]` lists, in arrival order, every record
//!   that names `x` in `parents` or `auth_deps`, whether or not `x` is
//!   stored.
//! - **S5, retention.** Every admitted control op (`Undo`, `Revert`) has
//!   `level = Some(level(c))`, fixed when it was admitted (undo spec V3,
//!   retention); every other record has `None`.
//! - **S6, revocations.** `revocations[g]` lists every admitted
//!   `Revocation` naming `g`.

use crate::reject::State;
use deve_model::{ActorId, Caps, Op, OpId, Payload};
use std::collections::{HashMap, HashSet};

/// The capability level of a control op (undo spec V3). Ordered:
/// `UndoAny` is the higher level and implies `UndoOwn`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Level {
    /// `undo-own`: the op acts on its own author's intents and control ops.
    UndoOwn,
    /// `undo-any`: anyone's.
    UndoAny,
}

impl Level {
    /// The capability bit a grant needs for this level (§B.4).
    pub const fn cap(self) -> u16 {
        match self {
            Self::UndoOwn => Caps::UNDO_OWN,
            Self::UndoAny => Caps::UNDO_ANY,
        }
    }
}

/// One stored op.
#[derive(Clone, Debug)]
pub(crate) struct Record {
    pub(crate) id: OpId,
    pub(crate) op: Op,
    /// The body bytes, the kept original with `signature` (§A.4).
    pub(crate) body: Vec<u8>,
    pub(crate) signature: [u8; 64],
    pub(crate) state: State,
    /// Positions of the own-DAG parents (S3).
    pub(crate) parents: Vec<usize>,
    /// Positions of every dependency (S3).
    pub(crate) deps: Vec<usize>,
    /// The retained level of an admitted control op (S5).
    pub(crate) level: Option<Level>,
}

impl Record {
    /// Every dependency of the op: its own-DAG parents, then `auth_deps`.
    pub(crate) fn dependencies(&self) -> impl Iterator<Item = &OpId> {
        self.op.parents.iter().chain(self.op.auth_deps.iter())
    }
}

/// A set of admitted records: a version closed under the dependency sets
/// it was computed over.
pub(crate) struct Past(HashSet<usize>);

impl Past {
    pub(crate) fn contains(&self, i: usize) -> bool {
        self.0.contains(&i)
    }
}

/// The records and their indices (module docs, S1–S6).
#[derive(Clone, Debug, Default)]
pub(crate) struct Store {
    pub(crate) records: Vec<Record>,
    index: HashMap<OpId, usize>,
    waiting: HashMap<OpId, Vec<usize>>,
    revocations: HashMap<OpId, Vec<usize>>,
}

impl Store {
    /// The position of a stored op.
    pub(crate) fn lookup(&self, id: &OpId) -> Option<usize> {
        self.index.get(id).copied()
    }

    /// The record of a stored op.
    pub(crate) fn get(&self, id: &OpId) -> Option<&Record> {
        self.lookup(id).map(|i| &self.records[i])
    }

    /// The position of a dependency of an op that passed stage 7, which is
    /// therefore stored and admitted.
    pub(crate) fn admitted(&self, id: &OpId) -> usize {
        let i = self
            .lookup(id)
            .expect("stage 7 passed: every dependency is stored");
        debug_assert_eq!(self.records[i].state, State::Admitted);
        i
    }

    /// Stores a verified op as `Parked`, before its first judgement, and
    /// registers it with the dependencies it waits on (S4). O(deps).
    ///
    /// **Precondition:** `id` is not stored.
    pub(crate) fn insert(&mut self, id: OpId, op: Op, body: Vec<u8>, signature: [u8; 64]) -> usize {
        debug_assert!(!self.index.contains_key(&id));
        let i = self.records.len();
        for d in op.parents.iter().chain(op.auth_deps.iter()) {
            self.waiting.entry(*d).or_default().push(i);
        }
        self.records.push(Record {
            id,
            op,
            body,
            signature,
            state: State::Parked,
            parents: Vec::new(),
            deps: Vec::new(),
            level: None,
        });
        self.index.insert(id, i);
        i
    }

    /// The stored ops that name `id` as a dependency and are still pending,
    /// in arrival order (S4).
    pub(crate) fn pending_dependents(&self, id: &OpId) -> impl Iterator<Item = usize> + '_ {
        self.waiting
            .get(id)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&i| self.records[i].state.is_pending())
    }

    /// Every pending record in state `Held`, in arrival order. O(n).
    pub(crate) fn held(&self) -> impl Iterator<Item = usize> + '_ {
        self.records
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r.state, State::Held(_)))
            .map(|(i, _)| i)
    }

    /// Records the new state of `records[i]`. On admission it resolves the
    /// links (S3), keeps the control level (S5) and indexes a revocation
    /// (S6). O(deps).
    ///
    /// **Precondition:** the record is pending, and if `state` is
    /// `Admitted` every dependency is admitted.
    pub(crate) fn set_state(&mut self, i: usize, state: State, level: Option<Level>) {
        debug_assert!(self.records[i].state.is_pending());
        if state == State::Admitted {
            let r = &self.records[i];
            let parents: Vec<usize> = r.op.parents.iter().map(|p| self.admitted(p)).collect();
            let deps: Vec<usize> = r.dependencies().map(|d| self.admitted(d)).collect();
            let revoked = match &r.op.payload {
                Payload::Revocation(rv) => Some(rv.grant),
                _ => None,
            };
            if let Some(g) = revoked {
                self.revocations.entry(g).or_default().push(i);
            }
            let r = &mut self.records[i];
            r.parents = parents;
            r.deps = deps;
            r.level = level;
        }
        self.records[i].state = state;
    }

    /// The admitted revocations naming `grant`, in arrival order (S6).
    pub(crate) fn revocations_of(&self, grant: &OpId) -> &[usize] {
        self.revocations.get(grant).map_or(&[], Vec::as_slice)
    }

    /// The closure of `roots` under the own-DAG parents (`own_dag`, giving
    /// `replay_past`) or under every dependency (`ledger_past`).
    ///
    /// **Precondition:** every root is admitted, so by S3 so is everything
    /// reachable. Cost: O(|closure| + its links), by one depth-first walk.
    pub(crate) fn past(&self, roots: impl IntoIterator<Item = usize>, own_dag: bool) -> Past {
        let mut seen = HashSet::new();
        let mut stack: Vec<usize> = roots.into_iter().collect();
        while let Some(i) = stack.pop() {
            if seen.insert(i) {
                let r = &self.records[i];
                debug_assert_eq!(r.state, State::Admitted);
                stack.extend(if own_dag { &r.parents } else { &r.deps });
            }
        }
        Past(seen)
    }

    /// `ledger_past(op)`: the closure of its dependencies under both
    /// dependency sets. **Precondition:** `op` passed stage 7.
    pub(crate) fn ledger_past(&self, op: &Op) -> Past {
        let roots: Vec<usize> = op
            .parents
            .iter()
            .chain(op.auth_deps.iter())
            .map(|d| self.admitted(d))
            .collect();
        self.past(roots, false)
    }

    /// `replay_past(op)`: the closure of its own-DAG parents.
    /// **Precondition:** `op` passed stage 7.
    pub(crate) fn replay_past(&self, op: &Op) -> Past {
        let roots: Vec<usize> = op.parents.iter().map(|p| self.admitted(p)).collect();
        self.past(roots, true)
    }

    /// The retained level and author of an admitted control op (S5).
    pub(crate) fn level(&self, i: usize) -> Option<(Level, ActorId)> {
        let r = &self.records[i];
        r.level.map(|l| (l, r.op.author))
    }
}
