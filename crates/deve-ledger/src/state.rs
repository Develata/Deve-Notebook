//! The in-memory store of the ledger: one record per stored `OpId`, the
//! reverse dependency index the fixpoint walks, the retained control levels
//! and the revocation index, and the two notions of past (undo spec §1).
//! Arrival positions are private to the reference backend. The shared
//! rules read this store through the `OpId` probes of
//! [`Context`](crate::views::Context).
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
//! - **S4, waiting.** For every `x` that is not stored or is pending,
//!   `waiting[x]` lists, in arrival order, every record that names `x` in
//!   `parents` or `auth_deps`. A terminal `x` (admitted or rejected) never
//!   changes state again, so nothing waits on it: it has no entry once its
//!   dependents have been woken ([`Store::wake`]), and a record stored later
//!   does not register with it. The index therefore holds entries only for
//!   ops that can still change.
//! - **S5, retention.** Every admitted control op (`Undo`, `Revert`) has
//!   `level = Some(level(c))`, fixed when it was admitted (undo spec V3,
//!   retention); every other record has `None`.
//! - **S6, revocations.** `revocations[g]` lists every admitted
//!   `Revocation` naming `g`, in admission order. That can differ from
//!   arrival order, since the fixpoint admits ops woken together in `OpId`
//!   order.

use crate::reject::State;
use crate::rules::{OpHeader, OpKind};
use deve_model::{ActorId, Caps, Frontier, Grant, NodeKind, NodeRef, Op, OpId, Payload, TreeMove};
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
    #[cfg(feature = "testkit")]
    pub(crate) admissions: Vec<(deve_model::Target, OpId)>,
    index: HashMap<OpId, usize>,
    waiting: HashMap<OpId, Vec<usize>>,
    revocations: HashMap<OpId, Vec<usize>>,
    /// Past walks so far (`testkit` diagnostic, `Ledger::past_walks`).
    #[cfg(feature = "testkit")]
    walks: WalkCount,
}

/// A `Sync` counter for the `testkit` walk diagnostic: an atomic, so that
/// enabling the diagnostic keeps `Ledger: Sync` (L4 delta review). Relaxed
/// ordering suffices, because the count orders nothing. A clone copies the
/// current value.
#[cfg(feature = "testkit")]
#[derive(Debug, Default)]
struct WalkCount(std::sync::atomic::AtomicU64);

#[cfg(feature = "testkit")]
impl Clone for WalkCount {
    fn clone(&self) -> Self {
        Self(std::sync::atomic::AtomicU64::new(self.get()))
    }
}

#[cfg(feature = "testkit")]
impl WalkCount {
    fn get(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn bump(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Store {
    /// The number of past walks ([`Store::past`]) so far (`testkit`).
    #[cfg(feature = "testkit")]
    pub(crate) fn walks(&self) -> u64 {
        self.walks.get()
    }

    /// The number of `waiting` entries (`testkit`): ops that something
    /// waits on and that can still change.
    #[cfg(feature = "testkit")]
    pub(crate) fn waiting_entries(&self) -> usize {
        self.waiting.len()
    }

    /// The position of a stored op.
    pub(crate) fn lookup(&self, id: &OpId) -> Option<usize> {
        self.index.get(id).copied()
    }

    /// The record of a stored op.
    pub(crate) fn get(&self, id: &OpId) -> Option<&Record> {
        self.lookup(id).map(|i| &self.records[i])
    }

    pub(crate) fn op_state(&self, id: &OpId) -> Option<State> {
        self.get(id).map(|r| r.state)
    }

    /// The facts retained in a stored header (S1 §3).
    pub(crate) fn header(&self, id: &OpId) -> Option<OpHeader> {
        let op = &self.get(id)?.op;
        let kind = match op.payload {
            Payload::Insert { .. } => OpKind::Insert,
            Payload::Delete { .. } => OpKind::Delete,
            Payload::Move(_) => OpKind::Move,
            Payload::Undo { .. } => OpKind::Undo,
            Payload::Revert { .. } => OpKind::Revert,
            Payload::Anchor(_) => OpKind::Anchor,
            Payload::Grant(_) => OpKind::Grant,
            Payload::Revocation(_) => OpKind::Revocation,
        };
        Some(OpHeader {
            rules: op.rules,
            target: op.target,
            branch: op.branch,
            kind,
            creates: created_kind(&op.payload),
        })
    }

    pub(crate) fn grant(&self, id: &OpId) -> Option<&Grant> {
        match &self.get(id)?.op.payload {
            Payload::Grant(grant) => Some(grant),
            _ => None,
        }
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
    /// registers it with the dependencies that can still change (S4).
    /// O(deps).
    ///
    /// **Precondition:** `id` is not stored.
    pub(crate) fn insert(&mut self, id: OpId, op: Op, body: Vec<u8>, signature: [u8; 64]) -> usize {
        debug_assert!(!self.index.contains_key(&id));
        let i = self.records.len();
        for d in op.parents.iter().chain(op.auth_deps.iter()) {
            let can_change = self.get(d).is_none_or(|r| r.state.is_pending());
            if can_change {
                self.waiting.entry(*d).or_default().push(i);
            }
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

    /// Called after `records[i]` was stored or changed state: the pending
    /// ops that name it as a dependency, in arrival order, which the
    /// fixpoint must re-run (S4); the fixpoint itself orders them by
    /// `OpId`. If `records[i]` is now terminal its entry is dropped, since
    /// it will never change again.
    ///
    /// Cost: O(length of its entry). An entry gets O(1) per registered
    /// dependency, and an op changes state a bounded number of times
    /// between raises (`ledger.rs`, "Termination"), so the wakes of one
    /// such period cost O(total dependencies) plus the re-runs they cause.
    pub(crate) fn wake(&mut self, i: usize) -> Vec<usize> {
        let r = &self.records[i];
        let woken = self.waiting.get(&r.id).map_or_else(Vec::new, |w| {
            w.iter()
                .copied()
                .filter(|&j| self.records[j].state.is_pending())
                .collect()
        });
        if !r.state.is_pending() {
            let id = r.id;
            self.waiting.remove(&id);
        }
        woken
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
            #[cfg(feature = "testkit")]
            self.admissions.push((r.op.target, r.id));
            let parents: Vec<usize> = r.op.parents.iter().map(|p| self.admitted(p)).collect();
            let deps: Vec<usize> = r.dependencies().map(|d| self.admitted(d)).collect();
            let revoked = match &r.op.payload {
                Payload::Revocation(rv) => Some(rv.grant),
                _ => None,
            };
            if let Some(g) = revoked {
                // Appended in admission order, O(1). Stage 10 only asks
                // whether any is in an op's past; the public query
                // (`Ledger::revocations_of`) sorts by position.
                self.revocations.entry(g).or_default().push(i);
            }
            let r = &mut self.records[i];
            r.parents = parents;
            r.deps = deps;
            r.level = level;
        }
        self.records[i].state = state;
    }

    /// The admitted revocations naming `grant`, in admission order (S6).
    pub(crate) fn revocations_of(&self, grant: &OpId) -> &[usize] {
        self.revocations.get(grant).map_or(&[], Vec::as_slice)
    }

    /// The closure of `roots` under the own-DAG parents (`own_dag`, giving
    /// `replay_past`) or under every dependency (`ledger_past`).
    ///
    /// **Precondition:** every root is admitted, so by S3 so is everything
    /// reachable. Cost: O(|closure| + its links), by one depth-first walk.
    pub(crate) fn past(&self, roots: impl IntoIterator<Item = usize>, own_dag: bool) -> Past {
        #[cfg(feature = "testkit")]
        self.walks.bump();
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

    /// An admitted frontier is an antichain iff a single walk from the
    /// dependencies of its members reaches none of the members.
    pub(crate) fn is_antichain(&self, frontier: &Frontier) -> bool {
        let positions: Vec<_> = frontier.iter().map(|id| self.admitted(id)).collect();
        let below = self.past(
            positions
                .iter()
                .flat_map(|&i| self.records[i].deps.iter().copied()),
            false,
        );
        positions.iter().all(|&i| !below.contains(i))
    }

    /// The retained level and author of an admitted control op (S5).
    pub(crate) fn level(&self, id: &OpId) -> Option<(Level, ActorId)> {
        let r = self.get(id)?;
        r.level.map(|l| (l, r.op.author))
    }
}

/// The node kind recorded by a creating move.
pub(crate) fn created_kind(payload: &Payload) -> Option<NodeKind> {
    match payload {
        Payload::Move(TreeMove {
            child: NodeRef::New(kind),
            ..
        }) => Some(*kind),
        _ => None,
    }
}
