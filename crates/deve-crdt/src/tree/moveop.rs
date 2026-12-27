//! The move operation (work item W3, `docs/work/1a.md`), with undo, redo
//! and node-creation validity (work item U3, `docs/work/1b-b3.md`).
//!
//! A direct transcription of Kleppmann, Mulligan, Gomes and Beresford, "A
//! highly-available move operation for replicated trees" (IEEE TPDS 2021),
//! Fig. 4, with the timestamps of `docs/work/1a-semantics.md` §3, extended
//! by the tree rules of `docs/work/1b-undo.md` §4 and §5 (rules v1: the
//! undo horizon is empty, D31).
//!
//! # Correspondence with Fig. 4
//!
//! | Paper | Here |
//! |---|---|
//! | `tree :: (n × m × n) set` with `unique_parent` | `MoveTree::tree`: `child ↦ (parent, name)` |
//! | `log :: log_op list`, head = greatest `t` | `MoveTree::log`, index 0 = greatest `t` |
//! | `LogMove t oldp p m c` | `LogMove`, with `oldp` refined to `Undo` |
//! | `get_parent tree c` | the entry `tree.insert` displaces in `do_op` |
//! | `ancestor tree a c` | `is_ancestor` |
//! | `do_op`, `undo_op`, `redo_op`, `apply_op` | `do_op`, `undo_op`, `MoveTree::replay_prefix`, `MoveTree::apply` |
//!
//! A map keyed by child makes `unique_parent` (Fig. 4 lines 54–56) hold by
//! construction: every child has at most one entry.
//!
//! # Undo (spec §2, §4)
//!
//! The tree at a version `V` is the sorted replay of the moves in `V` that
//! are not undone at `V`. Timestamps are `(lamport, id)` on the **full**
//! tree DAG: control ops and undone moves keep their Lamport numbers, and
//! a move is filtered only where `do_op` would run. A control op changes
//! some moves' undone bits; `apply` then undoes the log down to the
//! smallest changed timestamp, inclusive, and redoes it with the new bits.
//! When no bit changes, the tree and the log stay as they are and only the
//! audit state (`undone()`, `control()`) moves.
//!
//! Under rules v1 a control op is effective iff no effective `Revert`
//! lists it, so one bit per control op is the whole pair relation of §2.
//!
//! # Validity (spec §5 V1, V4)
//!
//! Every rule reads only the op and its replay past, the closure of its
//! tree parents. [`MoveTree::in_past`] answers that by a walk over parent
//! links, never from the current node map or from the set of all applied
//! ops: a node created on a concurrent branch is unknown to a move, even
//! though this replica has applied its creation.

mod cover;

use super::{TreeEntry, TreeReplica};
use crate::replay::{ApplyError, Entry, ReplayMetrics, Step, WalkSource, checked_result};
use crate::{ControlState, LogCorrupt, ReplayError, ReplayPast, UndoneOp};
use cover::{Cover, Fresh};
use deve_model::{
    ActorId, Frontier, IntentKey, NodeId, NodeRef, OpId, TreeEvent, TreeMove, TreeOp,
};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// A timestamp `(lamport, op id)`, ordered lexicographically
/// (`docs/work/1a-semantics.md` §3). Total, because op IDs are unique, and
/// consistent with causality, because a parent has a smaller `lamport`.
/// Every tree event has one, control ops included (spec §4).
type Timestamp = (u64, OpId);

/// How to revert one logged move: a refinement of Fig. 4's `oldp`.
///
/// The paper records `oldp = get_parent tree c` for every move, skipped or
/// not, and undo restores it. For a move that left the tree unchanged that
/// restore is a no-op, so `Skipped` and `Filtered` record nothing instead
/// of a copy of the current entry and its name. For an applied move,
/// `Unplaced` is the paper's `None` and `Was(e)` its `Some e`.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Undo {
    /// `do_op` skipped the move (a self-move or a cycle); the tree is
    /// unchanged.
    Skipped,
    /// The move is undone at this version, so the replay never ran
    /// `do_op` on it (spec §4); the tree is unchanged.
    Filtered,
    /// The move was applied and the child was not placed before it.
    Unplaced,
    /// The move was applied and the child's entry before it was this.
    Was(TreeEntry),
}

/// One entry of the move log: Fig. 4's `LogMove t oldp p m c`.
///
/// The requested move (`new_parent`, `name`) is kept even when it was
/// skipped or filtered, because redo reruns `do_op` on it and it may apply
/// then.
#[derive(Clone, PartialEq, Eq, Debug)]
struct LogMove {
    /// `t`: the move's timestamp. `ts.1` is the move's op ID.
    ts: Timestamp,
    /// `oldp`, refined: how to revert this move in the current tree.
    undo: Undo,
    /// `p`: the requested new parent.
    new_parent: NodeId,
    /// `m`: the requested name.
    name: String,
    /// `c`: the moved child. Never a reserved node.
    child: NodeId,
}

/// What an applied event is, as far as validity needs it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A move of an `Existing` node.
    Move,
    /// A move that says `New`: it creates the node `NodeId(id.0)` (V4).
    Create,
    /// An `Undo` or a `Revert`.
    Control,
}

/// What the replica keeps of every applied event.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Applied {
    /// `1 + max` over the parents, on the full tree DAG.
    lamport: u64,
    /// The event's tree parents, for replay-past queries.
    parents: Frontier,
    /// Its kind.
    kind: Kind,
    /// For a move: how many effective `Undo`s cover it.
    undone_by: usize,
}

/// The payload of a control op, as validated.
#[derive(Clone, PartialEq, Eq, Debug)]
enum ControlOp {
    /// An `Undo` and the moves it covers: every move of its target intent
    /// key in its replay past (§1). Non-empty (V1), fixed at apply time
    /// because the replay past is.
    Undo { cover: Cover },
    /// A `Revert` and its targets: control ops in its replay past,
    /// non-empty and strictly ascending (V1).
    Revert { targets: Vec<OpId> },
}

/// One applied control op.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Control {
    /// Its author, reported by `control()`.
    author: ActorId,
    /// What it does.
    op: ControlOp,
    /// The applied `Revert`s that list it, ascending.
    listed_by: Vec<OpId>,
    /// Whether no effective `Revert` lists it (spec §2, rules v1).
    effective: bool,
}

/// Where a new `Revert` goes in the `listed_by` of its targets.
#[derive(Clone, Copy)]
enum Listing {
    /// To its place, for a replica that anyone may read.
    InPlace,
    /// To the end. A load orders each list once, in `settle`.
    Last,
}

/// What a recorded event leaves to do.
enum Pending {
    /// Place this move. Its record says `Filtered` until then.
    Move(LogMove),
    /// Count this new `Undo`, which is effective, for the moves it covers.
    Undo(Fresh),
    /// Cancel the targets of this new `Revert`.
    Revert(OpId),
}

/// A count of the log entries [`MoveTree::replay_prefix`] has redone, for
/// tests that must tell "replayed from the earliest change" from "replayed
/// from the start" (the results are equal). It is not part of the state:
/// all counters compare equal, so `MoveTree`'s `PartialEq` still says
/// whether two replicas are in the same state, whatever work led there.
#[derive(Clone, Copy, Default)]
struct ReplayCount(u64);

/// Hidden from `MoveTree`'s `Debug`, so two replicas in the same state
/// print the same (B3 delta review); read it with
/// [`MoveTree::replayed_entries`].
impl std::fmt::Debug for ReplayCount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("..")
    }
}

impl PartialEq for ReplayCount {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for ReplayCount {}

/// The move-op tree replica.
///
/// # State invariants
///
/// Between calls to [`TreeReplica::apply`] (they may be broken only inside
/// it, where no step fails after its validation), with `A` the set of
/// applied events. After an `Err` from [`MoveTree::apply_admitted`], or
/// an outer `Err` from [`MoveTree::apply_checked`], they need not hold,
/// and the caller discards the replica. Inside a [`TreeLoad`] only 1, 6 and
/// the members of `listed_by`, not yet their order, hold until it finishes;
/// nothing outside it sees that tree.
///
/// 1. **Events.** `events` has exactly the IDs of `A`, each with its
///    Lamport number on the full tree DAG of `A`, its parents and its
///    kind. `by_intent[k]` lists, ascending in `ts`, exactly the moves of
///    `A` (creating or not) whose `(author, intent)` is `k`, and
///    `newest_undo[k]` is the `Undo` of `k` with the greatest `ts`.
/// 2. **Control state.** `controls` has exactly the control ops of `A`.
///    `listed_by` of each is exactly the applied `Revert`s that list it.
///    `effective` is the unique solution of "no effective `Revert` lists
///    it", which is well defined because a `Revert` lists only ops in its
///    past (spec §2).
/// 3. **Undone bits.** `events[o].undone_by` is exactly the number of
///    effective `Undo`s that cover the move `o`, and 0 for a control op:
///    `o` is undone iff it is not 0. Each `Undo`'s [`Cover`] stands for
///    exactly the moves of its intent in its replay past.
/// 4. **Log order and content.** `log` is strictly descending in `ts` and
///    holds exactly one entry per move of `A`, undone and skipped moves
///    included (Kleppmann et al. §3.5: a later lower-timestamp move can
///    make a skipped move valid; spec §4: so can an undo).
/// 5. **Sorted replay.** `tree` equals the result of starting from the
///    empty tree and running `do_op` over the moves of `A` that are not
///    undone, in increasing `ts`; and each `log[i].undo` describes that
///    replay at `log[i]`: `Filtered` iff the move is undone, else
///    `Skipped` iff it was skipped there, else `Unplaced` or `Was(e)` for
///    the child's entry (none, or `e`) just before it.
/// 6. **Tree shape.** No reserved node is a key of `tree`; there is no
///    cycle; and walking parent links from any node ends at a node with no
///    entry: `ROOT`, `TRASH` or a node created by an applied `New` move
///    that is not placed now (V4 admits no other parent). One parent per
///    node holds by construction (see the module docs).
///
/// Invariant 5 is the definitional semantics of spec §4. Invariant 6
/// follows from 5 and V4, because `do_op` never creates a cycle
/// (Kleppmann et al. §4, theorem `apply_ops_acyclic`), and every `child`
/// and `new_parent` of an applied move is reserved or created.
///
/// `Clone` and `PartialEq` compare the whole state, so tests can check that
/// a failed `apply` changed nothing.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct MoveTree {
    /// `child ↦ (parent, name)` for every currently placed node.
    tree: BTreeMap<NodeId, TreeEntry>,
    /// The move log, strictly descending in `ts` (invariant 4). A deque,
    /// so that the common case, a move newer than every logged one, is an
    /// O(1) `push_front` rather than an O(n) shift of a `Vec`.
    log: VecDeque<LogMove>,
    /// Every applied event (invariant 1). Doubles as the set of applied IDs
    /// for the duplicate and missing-parent checks.
    events: BTreeMap<OpId, Applied>,
    /// The applied moves of each intent key (invariant 1).
    by_intent: BTreeMap<IntentKey, Vec<OpId>>,
    /// The newest `Undo` of each intent key that has one (invariant 1).
    newest_undo: BTreeMap<IntentKey, OpId>,
    /// Every applied control op (invariant 2).
    controls: BTreeMap<OpId, Control>,
    /// Log entries redone so far; observation only, outside the state
    /// invariants and ignored by `==`.
    replayed: ReplayCount,
    #[cfg(feature = "testkit")]
    replay_metrics: ReplayMetrics,
}

type Before = BTreeMap<NodeId, Option<TreeEntry>>;

/// Tracks the net placement changes of a batch on one replica. The exclusive
/// borrow keeps other writes out of the batch. Dropping the tracker drops
/// only the record, without rolling back the events.
///
/// The first write of a child displaces exactly its pre-batch placement.
/// Record it once, including absence, at both writes of the sorted replay
/// (undo and do). A late move can change which other moves close cycles.
/// Filtering against the final placement then removes every round trip.
pub struct TreeUpdate<'a> {
    tree: &'a mut MoveTree,
    before: Before,
}

impl<'a> TreeUpdate<'a> {
    /// Start with no writes recorded.
    pub fn new(tree: &'a mut MoveTree) -> Self {
        Self {
            tree,
            before: Before::new(),
        }
    }

    /// Like [`MoveTree::apply_admitted`]. On error discard the batch and replica.
    pub fn apply_admitted(
        &mut self,
        event: &TreeEvent,
        past: &mut impl ReplayPast,
    ) -> Result<(), LogCorrupt> {
        self.tree
            .run(event, Entry::Admitted(past), Some(&mut self.before))
            .map_err(|error| error.corrupt(event.id))
    }

    /// Like [`MoveTree::apply_checked`]. A refusal records nothing. On an
    /// outer error discard the batch and replica.
    pub fn apply_checked(
        &mut self,
        event: &TreeEvent,
        past: &mut impl ReplayPast,
    ) -> Result<Result<(), ReplayError>, LogCorrupt> {
        checked_result(
            self.tree
                .run(event, Entry::Checked(past), Some(&mut self.before)),
            event.id,
        )
    }

    /// Return the previous placement of exactly the changed nodes, in ID
    /// order. A missing old placement is `None`. Read the new placement
    /// through [`MoveTree::node`] before advancing the replica again.
    pub fn finish(mut self) -> BTreeMap<NodeId, Option<TreeEntry>> {
        self.before
            .retain(|&id, old| old.as_ref() != self.tree.node(id));
        self.before
    }
}

#[cfg(test)]
thread_local! {
    /// How often a timestamp was looked up, for the bound of a search.
    static TIMESTAMPS_READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How many listers made room for a new one in a `listed_by`. Saturates,
    /// so that the count cannot fail an event, on a 32-bit target either.
    static LISTERS_SHIFTED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl MoveTree {
    /// Borrows the current placement of `id`, or `None` for a reserved or unplaced node.
    pub fn node(&self, id: NodeId) -> Option<&TreeEntry> {
        self.tree.get(&id)
    }

    /// Borrows all current placements in ascending [`NodeId`] order.
    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &TreeEntry)> + '_ {
        self.tree.iter().map(|(&id, entry)| (id, entry))
    }

    /// The placed nodes of [Self::iter] whose IDs lie in `bounds`, sought in
    /// the tree and not filtered from its start.
    ///
    /// # Panics
    ///
    /// As [BTreeMap::range] does, on bounds that end before they start.
    pub fn range(
        &self,
        bounds: impl std::ops::RangeBounds<NodeId>,
    ) -> impl Iterator<Item = (NodeId, &TreeEntry)> + '_ {
        self.tree.range(bounds).map(|(&id, entry)| (id, entry))
    }

    /// How many log entries every replay has redone since this replica was
    /// created: a move that finds `k` newer entries adds `k + 1`, a control
    /// op that changes an undone bit adds the entries with `ts ≥` the
    /// earliest changed one, and a control op that changes none adds
    /// nothing. A [`TreeLoad`] adds one per move of the log, undone ones
    /// included. Tests use it to check where a replay starts; not part of
    /// the replica's state, so it is ignored by `==`.
    #[doc(hidden)]
    pub fn replayed_entries(&self) -> u64 {
        self.replayed.0
    }

    /// Judges `event` as [`TreeReplica::apply`] does, with every past
    /// question (V4, an `Undo`'s cover, a `Revert`'s targets) asked of
    /// `past` instead of a walk of the replica's own past.
    ///
    /// On a sound replica, with `past` exact for `event`, the inner result
    /// is `apply`'s answer, with the same error, and the replica ends in
    /// `apply`'s state. `Ok(Err(e))` is a refusal and leaves the replica
    /// unchanged. The outer `Err` means the replica broke an invariant or
    /// `past` answered something it cannot hold (or failed itself): the
    /// caller must discard the replica. This entry never panics.
    pub fn apply_checked(
        &mut self,
        event: &TreeEvent,
        past: &mut impl ReplayPast,
    ) -> Result<Result<(), ReplayError>, LogCorrupt> {
        checked_result(self.run(event, Entry::Checked(past), None), event.id)
    }

    /// Replays an admitted event using exact membership in its replay past.
    /// Parents must have been applied first. Discard the replica on error.
    /// To load a whole log, use [`TreeLoad`], which redoes no move.
    pub fn apply_admitted(
        &mut self,
        event: &TreeEvent,
        past: &mut impl ReplayPast,
    ) -> Result<(), LogCorrupt> {
        self.run(event, Entry::Admitted(past), None)
            .map_err(|error| error.corrupt(event.id))
    }

    /// Diagnostics for admission and trusted replay.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn replay_counters(&self) -> crate::testkit::ReplayCounters {
        self.replay_metrics.0
    }

    fn run(
        &mut self,
        event: &TreeEvent,
        entry: Entry<'_>,
        before: Option<&mut Before>,
    ) -> Result<(), ApplyError> {
        self.counting(|tree, metrics| {
            let pending = tree.record(event, entry, Listing::InPlace, metrics)?;
            Ok(tree.place(pending, metrics, before)?)
        })
    }

    /// Runs `f` with the replica's counters. It works on a copy, written
    /// back on every answer: the counters are cumulative, and a call that
    /// panics keeps the counts before it.
    fn counting<T>(&mut self, f: impl FnOnce(&mut Self, &mut ReplayMetrics) -> T) -> T {
        #[cfg(feature = "testkit")]
        let mut metrics = self.replay_metrics.clone();
        #[cfg(not(feature = "testkit"))]
        let mut metrics = ReplayMetrics::default();
        let result = f(self, &mut metrics);
        #[cfg(feature = "testkit")]
        {
            self.replay_metrics = metrics;
        }
        result
    }

    /// Validates `event` and records it: invariant 1, its [`ControlOp`] and
    /// `listed_by`. What follows from it for `effective`, the undone bits,
    /// `tree` and `log` is [`MoveTree::place`]'s, or a [`TreeLoad`]'s for
    /// all events together.
    fn record(
        &mut self,
        event: &TreeEvent,
        entry: Entry<'_>,
        listing: Listing,
        metrics: &mut ReplayMetrics,
    ) -> Result<Pending, ApplyError> {
        let admission = entry.judges();
        if admission {
            metrics.judgment();
            if self.events.contains_key(&event.id) {
                return Err(ReplayError::DuplicateEvent(event.id).into());
            }
        }
        let lamport = self.check_parents(event, admission)?;
        Ok(match &event.op {
            TreeOp::Move(m) => {
                let child = self.check_move(event, m, lamport, entry, metrics)?;
                let kind = match m.child {
                    NodeRef::New(_) => Kind::Create,
                    NodeRef::Existing(_) => Kind::Move,
                };
                self.register(event, lamport, kind)?;
                Pending::Move(self.record_move(event, m, child, lamport))
            }
            TreeOp::Undo { target } => {
                let fresh = self.cover(event, target, lamport, entry, metrics)?;
                self.register(event, lamport, Kind::Control)?;
                self.record_undo(event, target, lamport, self.keep(&fresh));
                Pending::Undo(fresh)
            }
            TreeOp::Revert { targets } => {
                self.check_revert(event, targets, lamport, entry, metrics)?;
                self.register(event, lamport, Kind::Control)?;
                self.record_revert(event, targets, listing)?;
                Pending::Revert(event.id)
            }
        })
    }

    fn register(&mut self, event: &TreeEvent, lamport: u64, kind: Kind) -> Step<()> {
        use std::collections::btree_map::Entry;
        let Entry::Vacant(slot) = self.events.entry(event.id) else {
            return Err("tree register: duplicate event");
        };
        slot.insert(Applied {
            lamport,
            parents: event.parents.clone(),
            kind,
            undone_by: 0,
        });
        Ok(())
    }

    /// Maps parents in ID order and computes the Lamport number.
    fn check_parents(&self, event: &TreeEvent, admission: bool) -> Result<u64, ApplyError> {
        // lamport(e) = 1 + max{lamport(p) : p ∈ parents}, max ∅ = 0.
        let mut max = 0;
        for parent in event.parents.iter() {
            match self.events.get(parent) {
                Some(applied) => max = max.max(applied.lamport),
                None if admission => {
                    return Err(ReplayError::MissingParent {
                        event: event.id,
                        parent: *parent,
                    }
                    .into());
                }
                None => return Err("tree parents: missing parent".into()),
            }
        }
        // A Lamport number grows by one per causal step, so it is bounded
        // by the number of applied events; it cannot overflow a u64.
        Ok(max.checked_add(1).ok_or("tree parents: Lamport overflow")?)
    }

    /// V4 and the reserved-node rule for a move, after the parent checks.
    /// Returns the decoded child.
    ///
    /// Precedence (`docs/work/1b-b3.md`, U0): `ReservedNode` for the
    /// decoded child, then `UnknownNode` for the child, then `UnknownNode`
    /// for the new parent. A `New` move's own node is not in its past, so a
    /// `New` move under itself is `UnknownNode`.
    fn check_move(
        &self,
        event: &TreeEvent,
        m: &TreeMove,
        lamport: u64,
        mut entry: Entry<'_>,
        metrics: &mut ReplayMetrics,
    ) -> Result<NodeId, ApplyError> {
        let child = child_of(event.id, m);
        if child.is_reserved() {
            return Err(if entry.judges() {
                ReplayError::ReservedNode {
                    event: event.id,
                    node: child,
                }
                .into()
            } else {
                "tree move: reserved child".into()
            });
        }
        for (node, reason) in [
            (
                matches!(m.child, NodeRef::Existing(_)).then_some(child),
                "tree move: child creator",
            ),
            (
                (!m.new_parent.is_reserved()).then_some(m.new_parent),
                "tree move: parent creator",
            ),
        ] {
            let Some(node) = node else { continue };
            let creator = OpId(node.0);
            let created = self.events.get(&creator).filter(|e| e.kind == Kind::Create);
            let unknown = ReplayError::UnknownNode {
                event: event.id,
                node,
            };
            match &mut entry {
                Entry::Walking => {
                    metrics.judgment();
                    if created.is_none() || !self.in_past(&event.parents, creator, metrics) {
                        return Err(unknown.into());
                    }
                }
                Entry::Checked(past) => {
                    // V4 asked of `past`, after the cheap applied-creation
                    // test, so the questions and the error are `apply`'s.
                    // The Lamport guard stays beside the answer, as in the
                    // trusted entry: a creator in the past has a smaller
                    // Lamport number, so it fails only on a wrong answer.
                    metrics.judgment();
                    let Some(created) = created else {
                        return Err(unknown.into());
                    };
                    if !metrics.question(&mut **past, event.id, creator)? {
                        return Err(unknown.into());
                    }
                    if created.lamport >= lamport {
                        return Err("tree move: creator Lamport order".into());
                    }
                }
                Entry::Admitted(_) => {
                    if !created.is_some_and(|e| e.lamport < lamport) {
                        return Err(reason.into());
                    }
                }
            }
        }
        Ok(child)
    }

    /// V1 for a `Revert`: one or more strictly ascending targets, each a
    /// tree control op in the `Revert`'s replay past.
    ///
    /// The reach rule of V1 needs no check under rules v1: with an empty
    /// horizon nothing is frozen, and every target's reach is non-empty
    /// (an `Undo` covers at least one move, and a `Revert` has a target).
    fn check_revert(
        &self,
        event: &TreeEvent,
        targets: &[OpId],
        lamport: u64,
        entry: Entry<'_>,
        metrics: &mut ReplayMetrics,
    ) -> Result<(), ApplyError> {
        let admission = entry.judges();
        let invalid = |reason| {
            if admission {
                ApplyError::Admission(ReplayError::InvalidRevert(event.id))
            } else {
                ApplyError::Materialize(reason)
            }
        };
        if admission {
            metrics.judgment();
        }
        if targets.is_empty() {
            return Err(invalid("tree revert: empty targets"));
        }
        if targets.windows(2).any(|w| w[0] >= w[1]) {
            return Err(invalid("tree revert: target order"));
        }
        let control = |target: &OpId| {
            self.events
                .get(target)
                .filter(|e| e.kind == Kind::Control)
                .map(|e| e.lamport)
        };
        match entry {
            Entry::Admitted(past) => {
                for &target in targets {
                    let level = control(&target).ok_or("tree revert: target control lookup")?;
                    if !metrics.question(past, event.id, target)? {
                        return Err("tree revert: target outside past".into());
                    }
                    if level >= lamport {
                        return Err("tree revert: target Lamport order".into());
                    }
                }
                Ok(())
            }
            Entry::Checked(past) => {
                // `apply`'s order: every target looked up first, then its
                // membership, asked of `past` instead of `past_from`. The
                // Lamport guard stays beside each answer, as in the trusted
                // entry: a target in the past has a smaller Lamport number.
                let mut levels = Vec::with_capacity(targets.len());
                for t in targets {
                    levels.push(
                        control(t).ok_or_else(|| invalid("tree revert: target control lookup"))?,
                    );
                }
                for (&target, level) in targets.iter().zip(levels) {
                    if !metrics.question(past, event.id, target)? {
                        return Err(invalid("tree revert: target outside past"));
                    }
                    if level >= lamport {
                        return Err("tree revert: target Lamport order".into());
                    }
                }
                Ok(())
            }
            Entry::Walking => {
                let mut floor = u64::MAX;
                for t in targets {
                    let level =
                        control(t).ok_or_else(|| invalid("tree revert: target control lookup"))?;
                    floor = floor.min(level);
                }
                let past = self.past_from(&event.parents, floor, WalkSource::Revert, metrics);
                if targets.iter().all(|t| past.contains(t)) {
                    Ok(())
                } else {
                    Err(invalid("tree revert: target outside past"))
                }
            }
        }
    }

    /// Whether the applied op `target` is in the closure of `parents`.
    ///
    /// Cost: O((P + E) log n), with `P` = `parents.len()` and `E` = the
    /// parent edges of the ops the walk expands, one pass per op in the
    /// closure with a Lamport number above `target`'s (`seen` makes each
    /// op expand at most once). Each edge pushes an op and pops it with an
    /// O(log n) `events` lookup, so the bound counts **edges**, not ops: a
    /// layer of `k` ops that all name the `k` ops of the layer below as
    /// parents is `k²` edges for `2k` ops. The walk stops as soon as it
    /// finds `target`.
    fn in_past(&self, parents: &Frontier, target: OpId, metrics: &mut ReplayMetrics) -> bool {
        let floor = self.events[&target].lamport;
        let mut seen = BTreeSet::new();
        let mut stack: Vec<OpId> = parents.iter().copied().collect();
        while let Some(op) = stack.pop() {
            metrics.visit(WalkSource::V4);
            if op == target {
                return true;
            }
            let applied = &self.events[&op];
            // Every op strictly between `op` and `target` on a parent path
            // has a Lamport number above `target`'s, so no path to it runs
            // through an op at or below that level.
            if applied.lamport > floor && seen.insert(op) {
                stack.extend(applied.parents.iter().copied());
            }
        }
        false
    }

    /// Every op in the closure of `parents` whose Lamport number is at
    /// least `floor`.
    ///
    /// Correct by the same argument as [`MoveTree::in_past`]: a path from a
    /// parent down to an op `o` with `lamport(o) ≥ floor` passes only ops
    /// above `lamport(o)`, all of which the walk expands. Cost:
    /// O((P + E) log n), as for [`MoveTree::in_past`], with `E` the parent
    /// edges of the ops expanded: those in the closure strictly above
    /// `floor`.
    fn past_from(
        &self,
        parents: &Frontier,
        floor: u64,
        source: WalkSource,
        metrics: &mut ReplayMetrics,
    ) -> BTreeSet<OpId> {
        let mut found = BTreeSet::new();
        let mut stack: Vec<OpId> = parents.iter().copied().collect();
        while let Some(op) = stack.pop() {
            metrics.visit(source);
            let applied = &self.events[&op];
            if applied.lamport >= floor && found.insert(op) && applied.lamport > floor {
                stack.extend(applied.parents.iter().copied());
            }
        }
        found
    }

    fn ts(&self, op: OpId) -> Timestamp {
        #[cfg(test)]
        TIMESTAMPS_READ.set(TIMESTAMPS_READ.get() + 1);
        (self.events[&op].lamport, op)
    }

    /// Brings the rest of the state up to date with a recorded event: the
    /// undone bits, then `log` and `tree` by undo–do–redo (Kleppmann et al.
    /// Fig. 4 lines 42–49, §3.4).
    ///
    /// For a move, with `k` = the number of logged moves with a greater
    /// timestamp: the record is inserted at index `k` as `Filtered` (true of
    /// the current tree, which does not reflect it yet), which keeps
    /// invariant 4, and [`MoveTree::replay_prefix`]`(k + 1)` undoes the `k`
    /// newer moves and redoes them after it. For a control op, the log is
    /// replayed from the smallest timestamp whose undone bit changed,
    /// inclusive; when no bit changed, the tree and the log stay as they are.
    fn place(
        &mut self,
        pending: Pending,
        metrics: &mut ReplayMetrics,
        placements: Option<&mut Before>,
    ) -> Step<()> {
        let changed = match pending {
            Pending::Move(entry) => {
                // Invariant 4 makes `ts > t` a prefix of the log. `ts` itself
                // is not logged (the duplicate check), so no entry equals it.
                let k = self.log.partition_point(|logged| logged.ts > entry.ts);
                self.log.insert(k, entry);
                return self.replay_live(k + 1, placements);
            }
            Pending::Undo(fresh) => {
                let mut before = BTreeMap::new();
                let covered = fresh.moves(&self.by_intent);
                turn(&mut self.events, covered, true, &mut before)?;
                self.earliest_change(before)
            }
            Pending::Revert(id) => self.cancel(id, metrics)?,
        };
        match changed {
            // Invariant 4: the entries with `ts ≥ t0` are a prefix, and `t0`
            // itself is logged, so the prefix is non-empty.
            Some(t0) => {
                self.replay_live(self.log.partition_point(|entry| entry.ts >= t0), placements)
            }
            None => Ok(()),
        }
    }

    /// [`MoveTree::replay_prefix`] for one event, whose failure is reported
    /// at that event.
    fn replay_live(&mut self, k: usize, before: Option<&mut Before>) -> Step<()> {
        self.replay_prefix(k, before)
            .map_err(|corrupt| corrupt.reason)
    }

    /// Records a validated move under its intent key and returns its log
    /// entry.
    ///
    /// A new move is never undone: an `Undo` covers only moves in its past,
    /// so any `Undo` that could cover this one is applied after it.
    fn record_move(
        &mut self,
        event: &TreeEvent,
        m: &TreeMove,
        child: NodeId,
        lamport: u64,
    ) -> LogMove {
        let key = IntentKey {
            author: event.author,
            intent: event.intent,
        };
        // Moves of one intent can arrive in any order; keep them ascending
        // in `ts`. The common case, a move newer than all, compares once.
        let ts = (lamport, event.id);
        let older = |o: &OpId| (self.events[o].lamport, *o) < ts;
        let moves = self.by_intent.entry(key).or_default();
        let at = match moves.last() {
            Some(last) if !older(last) => moves.partition_point(older),
            _ => moves.len(),
        };
        moves.insert(at, event.id);

        LogMove {
            ts,
            undo: Undo::Filtered,
            new_parent: m.new_parent,
            // The log owns its copy of the name: the event is only
            // borrowed, and the log outlives it.
            name: m.name.clone(),
            child,
        }
    }

    /// Records a validated `Undo`.
    fn record_undo(&mut self, event: &TreeEvent, target: &IntentKey, lamport: u64, cover: Cover) {
        self.insert_control(event, ControlOp::Undo { cover });
        let newest = self.newest_undo.entry(*target).or_insert(event.id);
        if (self.events[&*newest].lamport, *newest) < (lamport, event.id) {
            *newest = event.id;
        }
    }

    /// Records a validated `Revert`, and lists it with its targets.
    fn record_revert(&mut self, event: &TreeEvent, targets: &[OpId], listing: Listing) -> Step<()> {
        for t in targets {
            let target = self.controls.get_mut(t);
            let listed_by = &mut target.ok_or("tree list: target control lookup")?.listed_by;
            // Listers arrive in any order; keep them ascending, so that the
            // state does not depend on the delivery order.
            let at = match listing {
                Listing::InPlace => listed_by.partition_point(|&r| r < event.id),
                Listing::Last => listed_by.len(),
            };
            #[cfg(test)]
            LISTERS_SHIFTED.set(
                LISTERS_SHIFTED
                    .get()
                    .saturating_add((listed_by.len() - at) as u64),
            );
            listed_by.insert(at, event.id);
        }
        let targets = targets.to_vec();
        self.insert_control(event, ControlOp::Revert { targets });
        Ok(())
    }

    /// A new control op is effective: no applied op lists it yet, because a
    /// `Revert` lists only ops in its past.
    fn insert_control(&mut self, event: &TreeEvent, op: ControlOp) {
        self.controls.insert(
            event.id,
            Control {
                author: event.author,
                op,
                listed_by: Vec::new(),
                effective: true,
            },
        );
    }

    /// Brings `effective` and the undone bits up to date with the recorded
    /// `Revert` `id` (spec §4, incremental semantics), and returns the
    /// smallest timestamp whose undone bit it changed.
    ///
    /// It recomputes effectiveness below `id` ([`MoveTree::propagate`]) and
    /// counts every `Undo` whose value changed. The bits are compared
    /// before and after the whole event, so that a move that flips back
    /// within one event counts as unchanged.
    fn cancel(&mut self, id: OpId, metrics: &mut ReplayMetrics) -> Step<Option<Timestamp>> {
        let ControlOp::Revert { targets } = &self.controls[&id].op else {
            return Err("tree cancel: not a revert");
        };
        let work = targets.iter().map(|&t| self.ts(t)).collect();
        let mut before = BTreeMap::new();
        for (undo, effective) in self.propagate(work) {
            let ControlOp::Undo { cover } = &self.controls[&undo].op else {
                return Err("tree cancel: not an undo");
            };
            let covered = self.covered_exactly(undo, cover, metrics)?;
            turn(&mut self.events, covered, effective, &mut before)?;
        }
        Ok(self.earliest_change(before))
    }

    /// The smallest timestamp among the moves whose undone bit is no longer
    /// the one in `before`.
    fn earliest_change(&self, before: BTreeMap<OpId, bool>) -> Option<Timestamp> {
        before
            .into_iter()
            .filter(|(o, was)| (self.events[o].undone_by > 0) != *was)
            .map(|(o, _)| self.ts(o))
            .min()
    }

    /// Recomputes `effective` for the control ops in `work` and, where one
    /// changes, for its targets, transitively. Returns each `Undo` whose
    /// value changed, with the new value.
    ///
    /// Pre: invariant 2 holds except for the ops in `work`, which are the
    /// targets of the one new `Revert`, and their own targets, recursively.
    /// Post: invariant 2 holds.
    ///
    /// `work` is popped greatest timestamp first. An op's value depends
    /// only on its listers, which have greater timestamps; anything pushed
    /// later is a target of an op already popped, so it has a smaller
    /// timestamp than everything popped so far. Hence each op is popped at
    /// most once, after all of its listers have their final values, and
    /// only where a value changed is the change propagated (spec §3.3,
    /// applied to the tree).
    fn propagate(&mut self, mut work: BTreeSet<Timestamp>) -> Vec<(OpId, bool)> {
        let mut changed_undos = Vec::new();
        while let Some((_, c)) = work.pop_last() {
            let control = &self.controls[&c];
            let effective = !control.listed_by.iter().any(|r| self.controls[r].effective);
            if effective == control.effective {
                continue;
            }
            let control = self.controls.get_mut(&c).expect("popped ops are applied");
            control.effective = effective;
            match &control.op {
                ControlOp::Undo { .. } => changed_undos.push((c, effective)),
                ControlOp::Revert { targets } => {
                    for t in targets {
                        work.insert((self.events[t].lamport, *t));
                    }
                }
            }
        }
        changed_undos
    }

    /// Undoes `log[0..k]`, greatest first, then redoes it smallest first
    /// with the current undone bits (Fig. 4 lines 42–49).
    ///
    /// Pre: invariants 1–4 hold, `tree` and every record in `log[0..k]`
    /// describe one sorted replay (invariant 5 for some earlier bits), and
    /// the bits of the moves in `log[k..]` are unchanged since it.
    /// Post: invariant 5 holds for the current bits.
    ///
    /// Undoing restores the tree before `log[k − 1]`, which is the same
    /// under the old and the new bits, since no bit below it changed. Redo
    /// then runs `do_op` on each move that is not undone, recomputing its
    /// record from the tree at that point (Fig. 4 line 39: a skipped move
    /// may now apply and vice versa), and marks an undone move `Filtered`.
    ///
    /// With at most `N` placed nodes and depth `d`, the placement work is
    /// O(k · (d + 1) · log(N + 2)) plus one name clone per applied move
    /// and per restored entry. With controls, each redo also looks up its
    /// event. Tracking changes adds one ordered-map lookup per write and
    /// at most one old name clone per distinct child in the batch.
    /// An error names the move that could not be redone.
    fn replay_prefix(
        &mut self,
        k: usize,
        mut before: Option<&mut Before>,
    ) -> Result<(), LogCorrupt> {
        self.replayed.0 = self
            .replayed
            .0
            .saturating_add(u64::try_from(k).unwrap_or(u64::MAX));
        for entry in self.log.range(..k) {
            undo_op(&mut self.tree, entry, before.as_deref_mut());
        }
        // A tree without control ops, the common case, needs no lookup.
        let undone = |o| !self.controls.is_empty() && self.events[&o].undone_by > 0;
        for i in (0..k).rev() {
            let entry = &mut self.log[i];
            if undone(entry.ts.1) {
                entry.undo = Undo::Filtered;
            } else {
                // `do_op` takes the move by value, so move the name out of
                // the stale record rather than cloning it; the record is
                // overwritten right after.
                let name = std::mem::take(&mut entry.name);
                let (ts, child, new_parent) = (entry.ts, entry.child, entry.new_parent);
                *entry = do_op(
                    &mut self.tree,
                    ts,
                    child,
                    new_parent,
                    name,
                    before.as_deref_mut(),
                )
                .map_err(|reason| LogCorrupt {
                    event: ts.1,
                    reason,
                })?;
            }
        }
        Ok(())
    }

    /// `reach(c)` of every control op (U9): the moves an `Undo` covers, and
    /// for a `Revert` the union over its targets, ascending.
    fn reaches(&self) -> BTreeMap<OpId, BTreeSet<OpId>> {
        let mut order: Vec<Timestamp> = self.controls.keys().map(|&c| self.ts(c)).collect();
        // Targets have smaller timestamps, so they are computed first.
        order.sort_unstable();
        let mut reach: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
        // A read does not count.
        let mut metrics = ReplayMetrics::default();
        for (_, c) in order {
            let set = match &self.controls[&c].op {
                ControlOp::Undo { cover } => {
                    self.covered(c, cover, &mut metrics).into_iter().collect()
                }
                ControlOp::Revert { targets } => targets
                    .iter()
                    .flat_map(|t| reach[t].iter().copied())
                    .collect(),
            };
            reach.insert(c, set);
        }
        reach
    }
}

/// Builds a [`MoveTree`] from the admitted log of a tree, or of a
/// parent-closed part of it, and places each move once.
///
/// [`MoveTree::apply_admitted`] undoes and redoes every move newer than the
/// one it applies, and every move since the earliest one an `Undo` or a
/// `Revert` touches, and it counts every `Undo` for each move it covers. No
/// event asks what the tree looks like, though, nor which moves are undone:
/// the checks read the applied events alone. So a load records the events in
/// the order they come and collects the moves, and [`TreeLoad::finish`]
/// counts once and places each move with its final bit. The invariants of
/// [`MoveTree`] define the whole state by the set of events, so the result
/// is the replica that `apply` would have built.
///
/// The type exists so that nobody can read a tree that is not placed yet.
#[derive(Default)]
pub struct TreeLoad {
    /// Invariant 1 holds, and `listed_by` is complete, in arrival order.
    /// Nothing else is worked out: `tree` is empty, `log` has one `Filtered`
    /// entry per move, in arrival order.
    loading: MoveTree,
}

impl TreeLoad {
    /// Records an admitted event, with the preconditions, the answers and
    /// the questions to `past` of [`MoveTree::apply_admitted`]. Discard the
    /// load on error.
    pub fn apply_admitted(
        &mut self,
        event: &TreeEvent,
        past: &mut impl ReplayPast,
    ) -> Result<(), LogCorrupt> {
        let pending = self
            .loading
            .counting(|tree, metrics| {
                tree.record(event, Entry::Admitted(past), Listing::Last, metrics)
            })
            .map_err(|error| error.corrupt(event.id))?;
        match pending {
            Pending::Move(entry) => self.loading.log.push_back(entry),
            // `finish` counts them all.
            Pending::Undo(_) | Pending::Revert(_) => {}
        }
        Ok(())
    }

    /// Orders the listers and counts the undos once, sorts the moves and
    /// places each of them once.
    ///
    /// With `n` moves, `N` placed nodes and depth `d`: O(n log n) to sort in
    /// place and O(n · (d + 1) · log N) to place. An error names the move
    /// that could not be placed, or the `Undo` whose cover does not hold; no
    /// log gives one, because `do_op` keeps the tree acyclic and `past` was
    /// exact.
    pub fn finish(mut self) -> Result<MoveTree, LogCorrupt> {
        self.settle_and_place()?;
        Ok(self.loading)
    }

    /// [`TreeLoad::finish`], with the counters of the whole load whether it
    /// succeeds or not.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn finish_counted(
        mut self,
    ) -> (Result<MoveTree, LogCorrupt>, crate::testkit::ReplayCounters) {
        let placed = self.settle_and_place();
        let counters = self.replay_counters();
        (placed.map(|()| self.loading), counters)
    }

    fn settle_and_place(&mut self) -> Result<(), LogCorrupt> {
        let tree = &mut self.loading;
        tree.counting(|tree, metrics| tree.settle(metrics))?;
        // Invariant 4: strictly descending, since op IDs are unique.
        tree.log
            .make_contiguous()
            .sort_unstable_by_key(|entry| Reverse(entry.ts));
        // The empty tree and a log of `Filtered` entries are one sorted
        // replay, with every move undone: what `replay_prefix` starts from.
        tree.replay_prefix(tree.log.len(), None)
    }

    /// Diagnostics, as [`MoveTree::replay_counters`].
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn replay_counters(&self) -> crate::testkit::ReplayCounters {
        self.loading.replay_counters()
    }
}

impl TreeReplica for MoveTree {
    /// Applies one event.
    ///
    /// Pre: the state invariants of `MoveTree` hold.
    /// Post on `Ok`: they hold for the applied set plus `event`.
    /// Post on `Err`: the state is unchanged (all checks run before any
    /// mutation, and every later step is infallible).
    ///
    /// Cost, with `n` applied events, `k` logged moves with a timestamp
    /// above the replay start (the new move's, or the smallest changed
    /// one), `N` placed nodes and depth `d`:
    ///
    /// - parent checks: O(|parents| · log n);
    /// - V4 and V1: one walk over the part of the event's past above the
    ///   relevant Lamport level, O((P + E) log n) with `P` the starting
    ///   parent set and `E` the parent edges of the ops expanded (see
    ///   [`MoveTree::in_past`]), plus the `c` candidates of an `Undo`'s
    ///   intent, or the `t` targets of a `Revert` (each checked for order
    ///   and looked up before the past is walked): O((P + E + c + t) log n). `E` is at most the number of edges of the DAG, which is
    ///   quadratic in the number of events when layers of concurrent ops
    ///   each name the whole layer below as parents (two antichain
    ///   frontiers, so both are valid); there is no per-path expansion;
    /// - a move: O((k + 1) · (d + 1) · log N), and O(1) amortized for the
    ///   log insert at `k = 0`, the in-order case;
    /// - a control op: effectiveness propagation over the control ops it
    ///   reaches through `Revert` chains, then the bits of the moves of the
    ///   changed `Undo`s, then a replay as for a move, or none. Each changed
    ///   `Undo` with a long cover that is no longer complete takes one walk
    ///   of its past, O((P + E + b + log n) log n) with `b` the moves of its
    ///   intent up to the newest covered one ([`MoveTree::covered`]).
    ///
    /// Worst cases the bounds above do not make small (derived from the
    /// loops, not measured):
    ///
    /// - `k` moves of one intent, each covered by one of `k` concurrent
    ///   `Undo`s, and a batch `Revert` of all of them: the bit update visits
    ///   `k²` (undo, move) pairs;
    /// - `k` such batch `Revert`s: one [`TreeReplica::control`] call
    ///   rebuilds every `reach` set and reads at least `k³` source
    ///   elements, though its output has only `O(k²)` IDs;
    /// - a creation chain of depth `k` whose earliest creation is undone:
    ///   the replay redoes every later move, and each cycle check walks the
    ///   chain, `O(k²)` parent links in all.
    fn apply(&mut self, event: &TreeEvent) -> Result<(), ReplayError> {
        self.run(event, Entry::Walking, None)
            .map_err(ApplyError::admission)
    }

    fn nodes(&self) -> BTreeMap<NodeId, TreeEntry> {
        self.tree.clone()
    }

    fn undone(&self) -> Vec<UndoneOp> {
        let mut undone: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
        // A read does not count.
        let mut metrics = ReplayMetrics::default();
        for (&id, control) in &self.controls {
            if let ControlOp::Undo { cover } = &control.op
                && control.effective
            {
                for o in self.covered(id, cover, &mut metrics) {
                    undone.entry(o).or_default().push(id);
                }
            }
        }
        undone
            .into_iter()
            .map(|(op, covered_by)| UndoneOp { op, covered_by })
            .collect()
    }

    fn control(&self) -> Vec<ControlState> {
        let reach = self.reaches();
        self.controls
            .iter()
            .map(|(&id, c)| ControlState {
                id,
                author: c.author,
                effective_on: if c.effective {
                    reach[&id].iter().copied().collect()
                } else {
                    Vec::new()
                },
            })
            .collect()
    }
}

/// Counts one `Undo` in or out for the moves it covers. `before` keeps the
/// undone bit that each of them had before the first change.
fn turn(
    events: &mut BTreeMap<OpId, Applied>,
    covered: impl IntoIterator<Item = OpId>,
    effective: bool,
    before: &mut BTreeMap<OpId, bool>,
) -> Step<()> {
    for o in covered {
        let applied = events.get_mut(&o).ok_or("tree undo: move missing")?;
        let count = &mut applied.undone_by;
        before.entry(o).or_insert(*count > 0);
        if effective {
            cover::add(count, 1)?;
        } else {
            *count = count.checked_sub(1).ok_or("tree undo: count underflow")?;
        }
    }
    Ok(())
}

/// The node a move acts on: the named node, or, for a creating move, the
/// move's own `OpId` (same 32 bytes).
fn child_of(id: OpId, m: &TreeMove) -> NodeId {
    match m.child {
        NodeRef::Existing(node) => node,
        NodeRef::New(_) => NodeId(id.0),
    }
}

/// Fig. 4 lines 26–30: performs one move against `tree` and returns its log
/// record.
///
/// Pre: `tree` is acyclic and `child` is not reserved.
/// Post: if `child == new_parent` or `child` is an ancestor of
/// `new_parent`, the tree is unchanged and the record's `undo` is
/// `Skipped`; otherwise `child`'s entry becomes `(new_parent, name)` and
/// `undo` is `child`'s entry before the call (`Unplaced` or `Was`). Either
/// way the tree stays acyclic: the new edge
/// `new_parent → child` closes a cycle only if `new_parent` is `child` or a
/// descendant of `child`, which is exactly the skipped case.
fn do_op(
    tree: &mut BTreeMap<NodeId, TreeEntry>,
    ts: Timestamp,
    child: NodeId,
    new_parent: NodeId,
    name: String,
    before: Option<&mut Before>,
) -> Step<LogMove> {
    let undo = if child == new_parent || is_ancestor(tree, child, new_parent)? {
        Undo::Skipped
    } else {
        // `insert` hands back the displaced entry by value, so the old
        // entry moves into the log without a clone. The tree and the log
        // each own a copy of the name; the log's copy is what redo reuses.
        let new = TreeEntry {
            parent: new_parent,
            name: name.clone(),
        };
        let displaced = tree.insert(child, new);
        if let Some(before) = before {
            // The log needs the displaced entry too. Only its first
            // occurrence in this batch needs a copy.
            before.entry(child).or_insert_with(|| displaced.clone());
        }
        match displaced {
            None => Undo::Unplaced,
            Some(old) => Undo::Was(old),
        }
    };
    Ok(LogMove {
        ts,
        undo,
        new_parent,
        name,
        child,
    })
}

/// Fig. 4 lines 32–35: reverts one logged move.
///
/// Pre: `tree` is the tree just after `entry` was done (or redone, or
/// filtered).
/// Post: `Skipped` and `Filtered` leave the tree as is; `Unplaced` removes
/// `entry.child`'s entry; `Was(e)` resets it to `e`. Every other entry is
/// untouched.
///
/// `entry` is borrowed, so `Was(e)` is cloned into the tree. The redo that
/// always follows overwrites the record anyway, but keeping the log intact
/// between the two steps keeps invariant 5 easy to state.
fn undo_op(tree: &mut BTreeMap<NodeId, TreeEntry>, entry: &LogMove, before: Option<&mut Before>) {
    let displaced = match &entry.undo {
        Undo::Skipped | Undo::Filtered => return,
        Undo::Unplaced => tree.remove(&entry.child),
        Undo::Was(old) => tree.insert(entry.child, old.clone()),
    };
    if let Some(before) = before {
        before.entry(entry.child).or_insert(displaced);
    }
}

/// Fig. 4 lines 22–24: whether `anc` is a proper ancestor of `node`, that
/// is, whether walking parent links up from `node` reaches `anc` in one or
/// more steps.
///
/// Pre: `tree` is acyclic, so the walk ends at a node with no entry
/// (`ROOT`, `TRASH` or an unplaced created node) within `tree.len()`
/// steps. The loop is bounded by that so that a broken invariant panics
/// instead of hanging.
fn is_ancestor(tree: &BTreeMap<NodeId, TreeEntry>, anc: NodeId, node: NodeId) -> Step<bool> {
    let mut cur = node;
    for _ in 0..=tree.len() {
        match tree.get(&cur) {
            None => return Ok(false),
            Some(entry) if entry.parent == anc => return Ok(true),
            Some(entry) => cur = entry.parent,
        }
    }
    Err("tree ancestor: cycle in placed nodes")
}
