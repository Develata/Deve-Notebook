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
//! | `LogMove t oldp p m c` | `LogMove` |
//! | `get_parent tree c` | `self.tree.get(&c).cloned()` |
//! | `ancestor tree a c` | `is_ancestor` |
//! | `do_op`, `undo_op`, `redo_op`, `apply_op` | `do_op`, `undo_op`, the redo loop in `MoveTree::apply`, `MoveTree::apply` |
//!
//! A map keyed by child makes `unique_parent` (Fig. 4 lines 54–56) hold by
//! construction: every child has at most one entry.

use super::{TreeEntry, TreeReplica};
use crate::ReplayError;
use deve_model::{NodeId, OpId, TreeEvent};
use std::collections::BTreeMap;

/// A move timestamp `(lamport, op id)`, ordered lexicographically
/// (`docs/work/1a-semantics.md` §3). Total, because op IDs are unique, and
/// consistent with causality, because a parent has a smaller `lamport`.
type Timestamp = (u64, OpId);

/// One entry of the move log: Fig. 4's `LogMove t oldp p m c`.
///
/// `old` is the child's position in the tree *just before* this move was
/// done (`None` if the child was not placed). It is recorded even when the
/// move was skipped, so that undo is uniform.
#[derive(Clone, PartialEq, Eq, Debug)]
struct LogMove {
    /// `t`: the move's timestamp.
    ts: Timestamp,
    /// `oldp`: the child's entry before the move, or `None`.
    old: Option<TreeEntry>,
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
///    `ts`; and each `log[i].old` is the child's entry in the tree as it was
///    just before `log[i]` in that replay.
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
    /// The move log, strictly descending in `ts` (invariant 1).
    log: Vec<LogMove>,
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
        if event.op.child.is_reserved() {
            return Err(ReplayError::ReservedNode {
                event: event.id,
                node: event.op.child,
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
    ///    `old` from the tree at that point (Fig. 4 line 39 calls `do_op`
    ///    again, so a skipped move may now apply and vice versa);
    /// 4. insert the new record at index `k`, which keeps invariant 1.
    ///
    /// Cost: O(|parents| log n) to validate, O(k · d · log N) for undo, do
    /// and redo (N placed nodes; each `do_op` walks at most `d` ancestors
    /// with one map lookup each), plus O(|name|) per name clone, and O(n)
    /// to insert into the log. In-order delivery has `k = 0`.
    fn apply(&mut self, event: &TreeEvent) -> Result<(), ReplayError> {
        let lamport = self.validate(event)?;
        let ts = (lamport, event.id);

        // Invariant 1 makes `ts > t` a prefix of the log. `ts` itself is
        // not logged (the duplicate check), so no entry equals it.
        let k = self.log.partition_point(|entry| entry.ts > ts);

        for entry in &self.log[..k] {
            undo_op(&mut self.tree, entry);
        }
        let record = do_op(
            &mut self.tree,
            ts,
            event.op.child,
            event.op.new_parent,
            // The log owns its copy of the name: the event is only
            // borrowed, and the log outlives it.
            event.op.name.clone(),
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
}

/// Fig. 4 lines 26–30: performs one move against `tree` and returns its log
/// record.
///
/// Pre: `tree` is acyclic and `child` is not reserved.
/// Post: the record's `old` is `child`'s entry before the call. If
/// `child == new_parent` or `child` is an ancestor of `new_parent`, the tree
/// is unchanged (the move is skipped); otherwise `child`'s entry becomes
/// `(new_parent, name)`. Either way the tree stays acyclic: the new edge
/// `new_parent → child` closes a cycle only if `new_parent` is `child` or a
/// descendant of `child`, which is exactly the skipped case.
fn do_op(
    tree: &mut BTreeMap<NodeId, TreeEntry>,
    ts: Timestamp,
    child: NodeId,
    new_parent: NodeId,
    name: String,
) -> LogMove {
    let old = tree.get(&child).cloned();
    if child != new_parent && !is_ancestor(tree, child, new_parent) {
        tree.insert(
            child,
            TreeEntry {
                parent: new_parent,
                name: name.clone(),
            },
        );
    }
    LogMove {
        ts,
        old,
        new_parent,
        name,
        child,
    }
}

/// Fig. 4 lines 32–35: reverts one logged move.
///
/// Pre: `tree` is the tree just after `entry` was done (or redone).
/// Post: `entry.child`'s entry is restored to `entry.old`: removed if it was
/// `None`, reset otherwise. Every other entry is untouched. For a skipped
/// move this is a no-op, since `old` is then the current entry.
fn undo_op(tree: &mut BTreeMap<NodeId, TreeEntry>, entry: &LogMove) {
    match &entry.old {
        None => {
            tree.remove(&entry.child);
        }
        Some(old) => {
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
