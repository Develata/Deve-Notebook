//! The move operation (work item W3, `docs/work/1a.md`).
//!
//! A direct transcription of Kleppmann, Mulligan, Gomes and Beresford, "A
//! highly-available move operation for replicated trees" (IEEE TPDS 2021),
//! Fig. 4, with the timestamps of `docs/work/1a-semantics.md` §3.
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
//! | `do_op`, `undo_op`, `redo_op`, `apply_op` | `do_op`, `undo_op`, the redo loop in `MoveTree::apply`, `MoveTree::apply` |
//!
//! A map keyed by child makes `unique_parent` (Fig. 4 lines 54–56) hold by
//! construction: every child has at most one entry.

use super::{TreeEntry, TreeReplica};
use crate::ReplayError;
use deve_model::{NodeId, NodeRef, OpId, TreeEvent, TreeMove, TreeOp};
use std::collections::{BTreeMap, VecDeque};

/// A move timestamp `(lamport, op id)`, ordered lexicographically
/// (`docs/work/1a-semantics.md` §3). Total, because op IDs are unique, and
/// consistent with causality, because a parent has a smaller `lamport`.
type Timestamp = (u64, OpId);

/// How to revert one logged move: a refinement of Fig. 4's `oldp`.
///
/// The paper records `oldp = get_parent tree c` for every move, skipped or
/// not, and undo restores it. For a skipped move that restore is a no-op
/// (the tree was not changed), so `Skipped` records nothing instead of a
/// copy of the current entry and its name. For an applied move, `Unplaced`
/// is the paper's `None` and `Was(e)` its `Some e`.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Undo {
    /// The move was skipped (a self-move or a cycle); the tree is unchanged.
    Skipped,
    /// The move was applied and the child was not placed before it.
    Unplaced,
    /// The move was applied and the child's entry before it was this.
    Was(TreeEntry),
}

/// One entry of the move log: Fig. 4's `LogMove t oldp p m c`.
///
/// The requested move (`new_parent`, `name`) is kept even when it was
/// skipped, because redo reruns `do_op` on it and it may apply then.
#[derive(Clone, PartialEq, Eq, Debug)]
struct LogMove {
    /// `t`: the move's timestamp.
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

/// The move-op tree replica.
///
/// # State invariants
///
/// Between calls to [`TreeReplica::apply`] (they may be broken only inside
/// it, where no step can fail):
///
/// 1. **Log order.** `log` is strictly descending in `ts`: for `i < j`,
///    `log[i].ts > log[j].ts`. So `log` read front to back is the paper's
///    `log_op list` with the greatest timestamp at its head.
/// 2. **Log content.** `log` holds exactly one entry per applied event,
///    skipped moves included (Kleppmann et al. §3.5: a later
///    lower-timestamp move can make a skipped move valid), and `lamport`
///    has exactly the applied IDs.
/// 3. **Sorted replay.** `tree` equals the result of starting from the
///    empty tree and running `do_op` over the applied events in increasing
///    `ts`; and each `log[i].undo` describes that replay at `log[i]`:
///    `Skipped` iff the move was skipped there, otherwise `Unplaced` or
///    `Was(e)` for the child's entry (none, or `e`) just before it.
/// 4. **Tree shape.** No reserved node is a key of `tree`; there is no
///    cycle (walking parent links from any node reaches a node with no
///    entry: `ROOT`, `TRASH` or a never-placed ID). One parent per node holds
///    by construction (see the module docs).
///
/// Invariant 3 is the definitional semantics of `docs/work/1a-semantics.md`
/// §3. Invariant 4 follows from 3, because `do_op` never creates a cycle
/// (Kleppmann et al. §4, theorem `apply_ops_acyclic`).
///
/// `Clone` and `PartialEq` compare the whole state (tree, log and lamport
/// map), so tests can check that a failed `apply` changed nothing.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct MoveTree {
    /// `child ↦ (parent, name)` for every currently placed node.
    tree: BTreeMap<NodeId, TreeEntry>,
    /// The move log, strictly descending in `ts` (invariant 1). A deque,
    /// so that the common case, an event newer than every logged one,
    /// is an O(1) `push_front` rather than an O(n) shift of a `Vec`.
    log: VecDeque<LogMove>,
    /// The lamport number of every applied event. Doubles as the set of
    /// applied IDs for the duplicate and missing-parent checks.
    lamport: BTreeMap<OpId, u64>,
}

impl MoveTree {
    /// Checks `event` against the current state without changing it, and
    /// returns its lamport number.
    ///
    /// Precedence, as the W3 brief fixes it: duplicate, then missing
    /// parent (the smallest, since `Frontier::iter` is ascending), then a
    /// reserved child.
    fn validate(&self, event: &TreeEvent) -> Result<u64, ReplayError> {
        if self.lamport.contains_key(&event.id) {
            return Err(ReplayError::DuplicateEvent(event.id));
        }
        // lamport(e) = 1 + max{lamport(p) : p ∈ parents}, max ∅ = 0.
        let mut max = 0;
        for parent in event.parents.iter() {
            match self.lamport.get(parent) {
                Some(&l) => max = max.max(l),
                None => {
                    return Err(ReplayError::MissingParent {
                        event: event.id,
                        parent: *parent,
                    });
                }
            }
        }
        let child = child_of(event);
        if child.is_reserved() {
            return Err(ReplayError::ReservedNode {
                event: event.id,
                node: child,
            });
        }
        // A lamport number grows by one per causal step, so it is bounded
        // by the number of applied events; it cannot overflow a u64.
        Ok(max + 1)
    }
}

impl TreeReplica for MoveTree {
    /// Applies one event by undo–do–redo (Kleppmann et al. Fig. 4 lines
    /// 42–49, §3.4).
    ///
    /// Pre: the state invariants of `MoveTree` hold.
    /// Post on `Ok`: they hold for the applied set plus `event`.
    /// Post on `Err`: the state is unchanged (all checks run before any
    /// mutation, and every later step is infallible).
    ///
    /// With `t = ts(event)`, `k` = the number of logged moves with a greater
    /// timestamp, `n` = the log length and `d` = the tree depth:
    ///
    /// 1. undo `log[0..k]`, greatest first. Afterwards the tree is the
    ///    sorted-replay tree of the events with `ts < t` (invariant 3: each
    ///    undo restores the entry the child had before that move);
    /// 2. `do_op` the new event against that tree;
    /// 3. redo `log[k-1]`, …, `log[0]`, smallest first, recomputing each
    ///    `undo` from the tree at that point (Fig. 4 line 39 calls `do_op`
    ///    again, so a skipped move may now apply and vice versa);
    /// 4. insert the new record at index `k`, which keeps invariant 1.
    ///
    /// Cost, with `N` placed nodes and each `do_op` walking at most `d`
    /// ancestors at one map lookup each:
    ///
    /// - validate: O(|parents| · log n);
    /// - find `k`: O(log n) (`partition_point` on the sorted log);
    /// - undo: O(k · log N), plus a name clone per restored entry;
    /// - do and redo: O((k + 1) · d · log N), plus a name clone per applied
    ///   move; the new event's own `do_op` costs O(d · log N) even at
    ///   `k = 0`;
    /// - insert into the log: O(min(k, n − k)), so O(1) amortized at
    ///   `k = 0`, the in-order case.
    fn apply(&mut self, event: &TreeEvent) -> Result<(), ReplayError> {
        if !matches!(event.op, TreeOp::Move(_)) {
            todo!("B3: tree undo and revert are implemented by the B3 work items");
        }
        let lamport = self.validate(event)?;
        let ts = (lamport, event.id);

        // Invariant 1 makes `ts > t` a prefix of the log. `ts` itself is
        // not logged (the duplicate check), so no entry equals it.
        let k = self.log.partition_point(|entry| entry.ts > ts);

        for entry in self.log.range(..k) {
            undo_op(&mut self.tree, entry);
        }
        let record = do_op(
            &mut self.tree,
            ts,
            child_of(event),
            move_of(event).new_parent,
            // The log owns its copy of the name: the event is only
            // borrowed, and the log outlives it.
            move_of(event).name.clone(),
        );
        for i in (0..k).rev() {
            // `do_op` takes the move by value, so move the name out of the
            // stale record rather than cloning it; the stale record is
            // overwritten two lines below.
            let stale = &mut self.log[i];
            let name = std::mem::take(&mut stale.name);
            let (ts, child, new_parent) = (stale.ts, stale.child, stale.new_parent);
            self.log[i] = do_op(&mut self.tree, ts, child, new_parent, name);
        }
        self.log.insert(k, record);
        self.lamport.insert(event.id, lamport);
        Ok(())
    }

    fn nodes(&self) -> BTreeMap<NodeId, TreeEntry> {
        self.tree.clone()
    }

    fn undone(&self) -> Vec<crate::UndoneOp> {
        // B3 fills this in.
        Vec::new()
    }

    fn control(&self) -> Vec<crate::ControlState> {
        // B3 fills this in.
        Vec::new()
    }
}

/// The move of an event that `apply` has already screened: control ops
/// stop at the top of `apply`, so only moves reach the callers.
fn move_of(event: &TreeEvent) -> &TreeMove {
    match &event.op {
        TreeOp::Move(m) => m,
        TreeOp::Undo { .. } | TreeOp::Revert { .. } => {
            unreachable!("control ops are rejected at the top of apply")
        }
    }
}

/// The node a move acts on: the named node, or, for a creating move, the
/// move's own `OpId` (same 32 bytes).
fn child_of(event: &TreeEvent) -> NodeId {
    match move_of(event).child {
        NodeRef::Existing(id) => id,
        NodeRef::New => NodeId(event.id.0),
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
) -> LogMove {
    let undo = if child == new_parent || is_ancestor(tree, child, new_parent) {
        Undo::Skipped
    } else {
        // `insert` hands back the displaced entry by value, so the old
        // entry moves into the log without a clone. The tree and the log
        // each own a copy of the name; the log's copy is what redo reuses.
        let new = TreeEntry {
            parent: new_parent,
            name: name.clone(),
        };
        match tree.insert(child, new) {
            None => Undo::Unplaced,
            Some(old) => Undo::Was(old),
        }
    };
    LogMove {
        ts,
        undo,
        new_parent,
        name,
        child,
    }
}

/// Fig. 4 lines 32–35: reverts one logged move.
///
/// Pre: `tree` is the tree just after `entry` was done (or redone).
/// Post: `Skipped` leaves the tree as is; `Unplaced` removes
/// `entry.child`'s entry; `Was(e)` resets it to `e`. Every other entry is
/// untouched.
///
/// `entry` is borrowed, so `Was(e)` is cloned into the tree. The redo that
/// always follows overwrites the record anyway, but keeping the log intact
/// between the two steps keeps invariant 3 easy to state.
fn undo_op(tree: &mut BTreeMap<NodeId, TreeEntry>, entry: &LogMove) {
    match &entry.undo {
        Undo::Skipped => {}
        Undo::Unplaced => {
            tree.remove(&entry.child);
        }
        Undo::Was(old) => {
            tree.insert(entry.child, old.clone());
        }
    }
}

/// Fig. 4 lines 22–24: whether `anc` is a proper ancestor of `node`, that
/// is, whether walking parent links up from `node` reaches `anc` in one or
/// more steps.
///
/// Pre: `tree` is acyclic, so the walk ends at a node with no entry
/// (`ROOT`, `TRASH` or a never-placed ID) within `tree.len()` steps. The
/// loop is bounded by that so that a broken invariant panics instead of
/// hanging.
fn is_ancestor(tree: &BTreeMap<NodeId, TreeEntry>, anc: NodeId, node: NodeId) -> bool {
    let mut cur = node;
    for _ in 0..=tree.len() {
        match tree.get(&cur) {
            None => return false,
            Some(entry) if entry.parent == anc => return true,
            Some(entry) => cur = entry.parent,
        }
    }
    unreachable!("move-op invariant broken: the tree has a cycle")
}
