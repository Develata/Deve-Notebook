//! Undo state at the level of ops (`docs/work/1b-undo.md` §2, rules v1):
//! which control ops are effective and which primary ops are undone, in one
//! version, kept as counts and updated by propagation.
//!
//! # Counts
//!
//! For a version `V` (closed under parents) and an event `i ∈ V`:
//!
//! - a control op `c` has `count(c) = #{r ∈ V : r is an effective Revert
//!   listing c}`, and `c` is **effective** iff `count(c) = 0`;
//! - a primary op `o` has `count(o) = #{u ∈ V : u is an effective Undo
//!   covering o}`, and `o` is **undone** iff `count(o) > 0`.
//!
//! With an empty horizon (D31) this is exactly §2: "effective iff no
//! effective `Revert` lists it", "undone iff some effective `Undo` covers
//! it". Every event a control op lists is in its own past, so the
//! dependency graph is acyclic and the counts have one solution, the one
//! reverse topological evaluation gives (§2; `check_invariants` recomputes
//! it that way).
//!
//!
//! # Propagation
//!
//! [`propagate`] turns one control op `c` on or off in a version whose
//! counts are consistent, and leaves them consistent:
//!
//! - **adding `c`** to `V` (it is maximal in `V ∪ {c}`, so nothing in the
//!   version lists it and `count(c) = 0`: it is effective) turns it on;
//! - **removing a maximal `c`** (a retreat in reverse topological order:
//!   every op listing it was retreated first, so it is effective) turns it
//!   off;
//! - turning an `Undo` on or off adds or subtracts one from the count of
//!   every op it covers; turning a `Revert` on or off does the same for
//!   every op it lists.
//!
//! A listed control op `t` whose count changed may have changed its
//! effectiveness, and then its own contribution must follow. The cascade
//! visits such ops **in descending event index**, each at most once:
//!
//! - every op listing `t` has a larger index than `t` (it is in `t`'s
//!   future), so when `t` is visited, every count change the cascade makes
//!   to `t` has already happened, and `count(t)` is final;
//! - visiting `t` compares its effectiveness before the cascade (recorded
//!   when its count first changed) with now, and turns its contribution on
//!   or off only if they differ. That only changes ops with smaller
//!   indices, which are visited later.
//!
//! By induction in descending index order, every count ends equal to the
//! number of effective ops listing it in the new version, which by
//! uniqueness are the counts of the new version. The order targets are
//! listed in never matters (E18 checks this with every ID order). This is
//! the spec's "recompute each target from all of its remaining effective
//! incoming `Revert`s, propagating only where a pair changed" (§3.3): the
//! count stands for all of the remaining effective incoming `Revert`s, so a
//! retreated `Revert` lowers it by one and re-enables its target only if no
//! other effective `Revert` still lists it (E15).
//!
//! (Visiting in any other order is not safe: a last-in-first-out stack can
//! turn off an op whose contribution was never on, when its count goes 1 →
//! 0 → 1 inside one cascade.)
//!
//! A primary op's undone bit can flip and flip back inside one cascade (a
//! batch `Revert` that turns an `Undo` off through one target and its
//! canceller off through another, E18). [`propagate`] returns only the
//! **net** flips, comparing each touched op's state before the cascade with
//! after.
//!
//! The heap, B-tree map and sort cost `O(m log(1 + m))` for `m` entries
//! visited, counting `c`'s own list and every contribution that changes,
//! with each cover counted at its full length. Add [`Store::covered`]'s
//! pass for **each** incomplete long cover read. The caller supplies
//! `c`'s list and pays for that read if `c` itself is a stored `Undo`.
//! A chain of `L` Reverts of a single-op Undo can cascade through all
//! links in `O(L log(1 + L))`. A single `Revert` can have
//! `m = 66` and still visit quadratically many parent links when it
//! reconstructs the 65-op cover (`a_pass_costs_links`).

use super::store::{Kind, Store};
use crate::replay::Step;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BinaryHeap};

/// Counts of one version, by event index (module docs).
pub(super) trait Counts {
    /// The count of event `i`.
    fn get(&self, i: u32) -> Step<u32>;
    /// Sets the count of event `i`.
    fn set(&mut self, i: u32, value: u32) -> Step<()>;
}

/// A primary op whose undone bit changed, and its new value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Flip {
    /// The insert or delete.
    pub(super) op: u32,
    /// Whether it is undone now.
    pub(super) undone: bool,
}

#[cfg(test)]
thread_local! {
    /// How many control ops the cascades queued.
    static QUEUED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The cascade's bookkeeping.
#[derive(Default)]
struct Cascade {
    /// Control ops whose count changed, still to visit, by index, each once.
    heap: BinaryHeap<u32>,
    /// Every control op whose count changed: effective before the cascade.
    before: BTreeMap<u32, bool>,
    /// Every count transition of a primary op: (op, undone before it).
    touched: Vec<(u32, bool)>,
    /// List entries visited: `c`'s own and those of every op whose
    /// contribution was turned on or off. `u64` and saturating, so a
    /// diagnostic count can never overflow on a 32-bit target (B3 delta
    /// review).
    edges: u64,
}

impl Cascade {
    fn was_effective(&self, op: u32) -> Step<bool> {
        self.before
            .get(&op)
            .copied()
            .ok_or("control cascade: missing prior state")
    }
}

/// Turns control op `c` (of `kind`, listing `list`) on or off (module
/// docs, "Propagation") and returns the net flips of primary ops,
/// ascending by op, with the number of list entries visited (a cost
/// measure, `EgWalkerStats::control_edges`).
///
/// Preconditions: `counts` is consistent for a version `V`; for `on`, `c`
/// is not in `V`, every op of `list` is, and the result is for `V ∪ {c}`;
/// for `!on`, `c` is maximal and effective in `V`, and the result is for
/// `V \ {c}`. `c` itself need not be in `store` (its list is given), but
/// every other control op the cascade reaches is.
pub(super) fn propagate(
    store: &Store,
    kind: Kind,
    list: &[u32],
    on: bool,
    counts: &mut impl Counts,
) -> Step<(Vec<Flip>, u64)> {
    let mut cascade = Cascade::default();
    contribute(kind, list.iter().copied(), on, counts, &mut cascade)?;
    while let Some(t) = cascade.heap.pop() {
        let was = cascade.was_effective(t)?;
        let now = counts.get(t)? == 0;
        if was != now {
            let kind = store.try_rec(t)?.kind;
            contribute(kind, store.try_ctl(t)?, now, counts, &mut cascade)?;
        }
    }
    // The first transition of an op starts from its state before the
    // cascade; a stable sort keeps it first.
    let mut touched = cascade.touched;
    touched.sort_by_key(|&(o, _)| o);
    touched.dedup_by_key(|&mut (o, _)| o);
    let mut flips = Vec::new();
    for (op, before) in touched {
        let undone = counts.get(op)? > 0;
        if undone != before {
            flips.push(Flip { op, undone });
        }
    }
    Ok((flips, cascade.edges))
}

/// Adds (`on`) or removes one control op's contribution to the counts of
/// the ops it lists, recording what changed.
fn contribute(
    kind: Kind,
    list: impl Iterator<Item = u32>,
    on: bool,
    counts: &mut impl Counts,
    cascade: &mut Cascade,
) -> Step<()> {
    for t in list {
        cascade.edges = cascade.edges.saturating_add(1);
        let old = counts.get(t)?;
        // No underflow: an op's contribution is removed only while it is
        // on (module docs). No overflow: a count is at most the number of
        // stored events.
        let new = if on {
            old.checked_add(1)
                .ok_or("control contribute: count overflow")?
        } else {
            old.checked_sub(1)
                .ok_or("control contribute: count underflow")?
        };
        counts.set(t, new)?;
        match kind {
            Kind::Undo => {
                if (old == 0) != (new == 0) {
                    cascade.touched.push((t, old > 0));
                }
            }
            Kind::Revert => {
                // Queued once, however many of its listers change: they are
                // all handled before `t` is (module docs).
                if let Entry::Vacant(first) = cascade.before.entry(t) {
                    first.insert(old == 0);
                    cascade.heap.push(t);
                    #[cfg(test)]
                    QUEUED.set(QUEUED.get() + 1);
                }
            }
            Kind::Insert | Kind::Delete => return Err("control contribute: primary source"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{EgWalkerText, TextReplica};
    use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};

    struct Flat(Vec<u32>);

    impl Counts for Flat {
        fn get(&self, i: u32) -> Step<u32> {
            Ok(self.0[i as usize])
        }
        fn set(&mut self, i: u32, value: u32) -> Step<()> {
            self.0[i as usize] = value;
            Ok(())
        }
    }

    /// `k` undos of one insert, `k` reverts that each list all of them, and
    /// one revert of all the reverts. Its two cascades take the `k` lists off
    /// the undos, and its retreat puts them on again. Each cascade reads every
    /// undo in `k` lists and queues it once: `2k` pushes, not `k² + k`. Every
    /// list entry is still counted.
    #[test]
    fn each_target_is_queued_once() {
        for k in [4, 8, 16, 32] {
            // This mode keeps its walker, so a move is the only extra work.
            let mut text = EgWalkerText::without_optimizations();
            let mut id = 0;
            let mut apply = |parents: &[OpId], op: TextOp| {
                id += 1;
                let event = TextEvent {
                    id: OpId::from_u64(id),
                    author: ActorId::from_u64(1),
                    intent: IntentId::from_u64(id),
                    text_parents: parents.iter().copied().collect::<Frontier>(),
                    auth_deps: Frontier::root(),
                    op,
                };
                let before = (QUEUED.get(), text.stats().control_edges);
                text.apply(&event).unwrap();
                let queued = QUEUED.get() - before.0;
                (event.id, queued, text.stats().control_edges - before.1)
            };
            let insert = |pos| TextOp::Insert {
                pos,
                text: "x".to_owned(),
            };
            let (first, ..) = apply(&[], insert(0));
            let target = IntentKey {
                author: ActorId::from_u64(1),
                intent: IntentId::from_u64(1),
            };
            let undos: Vec<OpId> = (0..k)
                .map(|_| apply(&[first], TextOp::Undo { target }).0)
                .collect();
            let revert = |targets: &[OpId]| TextOp::Revert {
                targets: targets.to_vec(),
            };
            let reverts: Vec<OpId> = (0..k).map(|_| apply(&undos, revert(&undos)).0).collect();
            let (_, queued, entries) = apply(&reverts, revert(&reverts));
            // The move to the parents advances `k - 1` reverts, one cascade
            // of `k` undos each. In the two cascades of the event itself all
            // undos turn on and read their one insert.
            let advanced = k * (k - 1);
            assert_eq!(queued, advanced + 2 * 2 * k, "{k}");
            assert_eq!(entries, advanced + 2 * (k * k + k) + 2 * k, "{k}");
            // An insert beside the last revert only retreats that one.
            let (_, queued, entries) = apply(&reverts, insert(1));
            assert_eq!(queued, 2 * k, "retreat, {k}");
            assert_eq!(entries, k * k + 2 * k, "retreat, {k}");
            text.check_invariants().unwrap();
        }
    }

    /// The edge count is `u64` and saturates in the innermost accumulator,
    /// so a long Revert chain cannot overflow it on a 32-bit target before
    /// it reaches the saturating statistics (B3 delta review).
    #[test]
    fn edge_count_saturates_in_the_cascade() {
        let mut counts = Flat(vec![0; 4]);
        let mut cascade = Cascade {
            edges: u64::MAX - 1,
            ..Cascade::default()
        };
        contribute(
            Kind::Undo,
            [0, 1, 2].into_iter(),
            true,
            &mut counts,
            &mut cascade,
        )
        .unwrap();
        assert_eq!(cascade.edges, u64::MAX);
        assert_eq!(counts.0, vec![1, 1, 1, 0]);
    }

    /// Defensive points of the trusted replay entry (`docs/work/2-p2c.md`):
    /// `cascade.before`, the count bound, and a primary op as a source.
    #[test]
    fn trusted_defensive_cascade_and_counts() {
        crate::within(20, || {
            assert_eq!(
                Cascade::default().was_effective(3),
                Err("control cascade: missing prior state")
            );
            let mut counts = Flat(vec![u32::MAX]);
            let mut cascade = Cascade::default();
            assert_eq!(
                contribute(Kind::Undo, [0].into_iter(), true, &mut counts, &mut cascade),
                Err("control contribute: count overflow")
            );
            let mut counts = Flat(vec![1]);
            assert_eq!(
                contribute(
                    Kind::Insert,
                    [0].into_iter(),
                    true,
                    &mut counts,
                    &mut cascade
                ),
                Err("control contribute: primary source")
            );
        });
    }
}
