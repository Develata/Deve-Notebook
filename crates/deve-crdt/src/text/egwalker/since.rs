//! The difference between an older version and the applied one (D93,
//! `docs/research/2026-12-22-stale-base/README.md`).
//!
//! A command written against an older version `B` names positions in `B`.
//! S1 §8 defines `B`'s view as a replica fed the ops of `B`. The applied
//! replica, whose version `C` contains `B`, already holds every op of `B`
//! and every character ever inserted, so [`EgWalkerText::diff_since`]
//! derives from it what a command reads of `B`: the merged order of the
//! characters visible in `B`, in `C`, or in both, as runs ([`DiffRun`]).
//! The replica does not change, and the result is owned, so the temporary
//! state is gone when the call returns.
//!
//! # The algorithm
//!
//! Notation as in the `egwalker` module docs: the applied events are
//! numbered `0..v` in application order, `prefix(k)` is the first `k`, and
//! a prefix is critical if every later event has all of it in its past.
//! `B` is `Events(heads)`, `C` is everything applied.
//!
//! 1. **Base.** Take the largest critical prefix inside `B`
//!    (`latest_critical`, with the test of the `egwalker` module docs,
//!    "Testing a critical prefix without a graph search"), and lower it
//!    until it passes (B2) of the base check (`admissible`); (B1) holds by
//!    the choice. [`EgWalkerText::diff_since_named`] also lowers it until
//!    `k ≤ low(d)` for every delete `d` of `C \ B`, where `low(d)` bounds
//!    from below the insert index of each of `d`'s targets (store module
//!    docs, "Undo records").
//! 2. **State.** Rebuild an internal state from `prefix(k)` (`rebuild`).
//!    It replays every applied event after `k`, so its effect version is
//!    `C`. Move its prepare version to `heads` (`Walker::move_to`).
//! 3. **Walk.** One pass over its records (`Walker::since_runs`): a
//!    character visible in the prepare version is visible in `B`, one
//!    visible in the effect version is visible in `C`. Characters visible
//!    in neither are skipped.
//!
//! The empty prefix passes every bound, so there is always an answer and
//! no other path.
//!
//! # Why it is right
//!
//! Both `B` and `C` contain `prefix(k)`: `B` by step 1, and `C ⊇ B`. The
//! state reaches `B` as its prepare version and `C` as its effect version,
//! and its base passes the base check, so points 4 and 5 of the `egwalker`
//! module docs, "Base check", hold for both.
//!
//! - **Order.** The record sequence is the FugueMax list order at `C` of
//!   every character the state holds, with the base characters standing in
//!   for the visible characters of `prefix(k)` in their order (invariant
//!   (I1) and "Base characters" in the `walker` module docs). A character
//!   keeps its place among the others when later ones are inserted, so the
//!   same order restricted to the characters visible in `B` is `B`'s.
//! - **What is absent is not needed.** The state holds no character
//!   inserted before `k` and hidden at `prefix(k)`. By point 4 such a
//!   character is hidden in every version that contains `prefix(k)`, so in
//!   `B` and in `C`, and it belongs in no run.
//! - **Visibility is exact.** For an inserted character, the prepare and
//!   effect states are exact at `P = B` and `E = C` (invariants (I2) and
//!   (I3)). A base character is visible in a version `V ⊇ prefix(k)` iff no
//!   delete of `V \ prefix(k)` targets it (point 5), and its prepare count
//!   and effect bit say exactly that ("Base characters", point 4). So the
//!   kinds, lengths and order of the runs are right, whichever admissible
//!   `k` was taken; only which `Lost` runs are named depends on it.
//! - **No base character is `New`.** A delete of `B \ prefix(k)` is also in
//!   `C \ prefix(k)`, so a base character visible in `C` is visible in `B`.
//! - **Names.** A base character visible in `B` and hidden in `C` is
//!   targeted by a delete `d` of `C \ B`. Its insert is below `k`, so
//!   `low(d) < k`. The named form's bound excludes that, so there every
//!   `Lost` character is an inserted character of an event at or after `k`,
//!   and its record names it.
//!
//! The walk still checks the last two: a base character that is visible in
//! `C` alone, or that is lost in the named form, answers [`LogCorrupt`]
//! instead of a list.
//!
//! # Errors
//!
//! On a sound replica the call succeeds for every set of applied heads.
//! A head the replica does not hold is `LogCorrupt` naming that head. Any
//! other failure, of the rebuild, the move or the walk, means the replica
//! is broken; it names the smallest of `heads`. If `heads` is empty, it
//! names the smallest head of the applied version, and on an empty replica
//! the zero `OpId`.
//!
//! # Cost
//!
//! Let `w = v − k`. Time: the rebuild applies `w` events in memory, with
//! the moves between concurrent branches that the kernel makes for them
//! (`egwalker` module docs, "Complexity", rebuild), then one move to `heads`
//! and one pass over the records. The named form also walks the events of
//! `C \ B` (`walker::diff`). Memory: one internal state over those `w`
//! events, at most one more replica's worth when `k` is 0, and the list.
//!
//! The two forms differ only in the bound from deletes, and that bound is
//! what makes them differ in cost: deleting one old character makes the
//! named form start from that character's insert, while the unnamed form
//! starts from the latest critical prefix that passes (B2). Hence two
//! forms: only a refusal's detail and a whole text need the names.

use super::EgWalkerText;
use super::store::Kind;
use super::walker;
use crate::LogCorrupt;
use crate::replay::ReplayMetrics;
use deve_model::{CharId, Frontier, OpId};

/// One run of the merged order of the characters visible in the older
/// version, in the current one, or in both ([`EgWalkerText::diff_since`]).
/// Lengths count Unicode scalars and are never 0.
///
/// Two neighbouring `Same` runs, or two neighbouring `New` runs, are always
/// joined. Two `Lost` runs can follow each other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiffRun {
    /// Visible in both. Their identities are their positions in the
    /// current version.
    Same {
        /// Number of characters.
        len: u32,
    },
    /// Visible only in the older version.
    Lost {
        /// With `Some`, the run is consecutive offsets of one insert,
        /// starting at this character. `None`: the identities were not
        /// looked up, and the run can span several inserts.
        first: Option<CharId>,
        /// Number of characters.
        len: u32,
    },
    /// Visible only in the current version. Their identities are their
    /// positions in the current version.
    New {
        /// Number of characters.
        len: u32,
    },
}

/// The base chosen by step 1: the head indices, ascending and without
/// repeats, and the position of the base in the critical-prefix stack.
pub(in crate::text) struct SinceBase {
    pub(in crate::text) heads: Vec<u32>,
    /// The chosen base.
    pub(in crate::text) pos: usize,
}

#[cfg(feature = "testkit")]
thread_local! {
    /// Calls of the unnamed and the named form on this thread.
    static SINCE_CALLS: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

impl EgWalkerText {
    /// Cumulative calls of [`Self::diff_since`] and
    /// [`Self::diff_since_named`] on the current thread, across all
    /// replicas. Compare around a command to observe its calls.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn diff_since_calls() -> (u64, u64) {
        SINCE_CALLS.with(std::cell::Cell::get)
    }

    /// The runs, in document order, between the version whose text heads
    /// are `heads` and the applied one (module docs). A `Lost` run is named
    /// when its characters were inserted at or after the base the kernel
    /// chose, and otherwise has `first: None`. The replica does not change.
    ///
    /// `heads` are the text's own heads of the older version: every member
    /// must be an applied event of this replica. They need not be an
    /// antichain.
    ///
    /// # Errors
    ///
    /// [`LogCorrupt`] for a head the replica does not hold (naming it), or
    /// a replica that breaks an invariant (module docs, "Errors"). Never
    /// panics.
    pub fn diff_since(&self, heads: &Frontier) -> Result<Vec<DiffRun>, LogCorrupt> {
        self.since(heads, false)
    }

    /// The same characters in the same order as [`Self::diff_since`], with
    /// every `Lost` run named. It can cost up to a replay of the whole
    /// history in memory (module docs, "Cost").
    ///
    /// # Errors
    ///
    /// As [`Self::diff_since`].
    pub fn diff_since_named(&self, heads: &Frontier) -> Result<Vec<DiffRun>, LogCorrupt> {
        self.since(heads, true)
    }

    fn since(&self, heads: &Frontier, named: bool) -> Result<Vec<DiffRun>, LogCorrupt> {
        #[cfg(feature = "testkit")]
        SINCE_CALLS.with(|c| {
            let (n, m) = c.get();
            c.set(if named { (n, m + 1) } else { (n + 1, m) })
        });
        let base = self.since_base(heads, named)?;
        self.since_walk(heads, &base.heads, base.pos, named)
    }

    /// Step 1 (module docs).
    pub(in crate::text) fn since_base(
        &self,
        heads: &Frontier,
        named: bool,
    ) -> Result<SinceBase, LogCorrupt> {
        let mut h = Vec::with_capacity(heads.len());
        for id in heads.iter() {
            let i = self.store.find(id).ok_or(LogCorrupt {
                event: *id,
                reason: "text since: head not applied",
            })?;
            h.push(i);
        }
        h.sort_unstable();
        h.dedup();
        let corrupt = |reason| self.since_corrupt(heads, reason);
        let at = self
            .latest_critical(&h, false, &mut ReplayMetrics::default())
            .map_err(corrupt)?;
        let low = if named {
            let floor = self.critical.prefix_len(at);
            let frontier = &self.frontier;
            let (only_b, only_c) = walker::diff(&self.store, &h, frontier, floor);
            if !only_b.is_empty() {
                return Err(corrupt(
                    "text since: an op of the older version not applied",
                ));
            }
            let mut low = u32::MAX;
            for i in only_c {
                if self.store.try_rec(i).map_err(corrupt)?.kind == Kind::Delete {
                    low = low.min(self.store.low(i));
                }
            }
            low
        } else {
            u32::MAX
        };
        let (pos, _) = self.admissible(at, low).map_err(corrupt)?;
        Ok(SinceBase { heads: h, pos })
    }

    /// Steps 2 and 3 (module docs) from the critical prefix at `pos`,
    /// which must pass the bounds of step 1.
    pub(in crate::text) fn since_walk(
        &self,
        heads: &Frontier,
        h: &[u32],
        pos: usize,
        named: bool,
    ) -> Result<Vec<DiffRun>, LogCorrupt> {
        let corrupt = |reason| self.since_corrupt(heads, reason);
        let (mut state, _) = self.rebuild(pos).map_err(corrupt)?;
        state.move_to(&self.store, h).map_err(corrupt)?;
        state.since_runs(&self.store, named).map_err(corrupt)
    }

    /// The error of a broken replica (module docs, "Errors").
    fn since_corrupt(&self, heads: &Frontier, reason: &'static str) -> LogCorrupt {
        let smallest = heads.iter().next().copied().or_else(|| {
            self.frontier
                .iter()
                .filter_map(|&i| self.store.try_id(i).ok())
                .min()
        });
        LogCorrupt {
            event: smallest.unwrap_or(OpId([0; 32])),
            reason,
        }
    }
}

/// Test support: what the tests need of step 1's choice.
#[cfg(all(test, feature = "testkit"))]
impl EgWalkerText {
    /// The position of the largest critical prefix inside `Events(h)`,
    /// before any lowering; `h` ascending.
    pub(in crate::text) fn since_latest(&self, h: &[u32]) -> usize {
        self.latest_critical(h, false, &mut ReplayMetrics::default())
            .expect("the empty prefix is critical")
    }

    /// The length of the critical prefix at `pos`.
    pub(in crate::text) fn since_prefix_len(&self, pos: usize) -> u32 {
        self.critical.prefix_len(pos)
    }

    /// Whether the critical prefix at `pos` passes (B2).
    pub(in crate::text) fn since_passes(&self, pos: usize) -> bool {
        self.admissible(pos, u32::MAX).is_ok_and(|(p, _)| p == pos)
    }

    /// The index of an applied event, or `None`.
    pub(in crate::text) fn since_index(&self, id: &OpId) -> Option<u32> {
        self.store.find(id)
    }

    /// The number of applied events.
    pub(in crate::text) fn since_applied(&self) -> u32 {
        self.store.len() as u32
    }
}
