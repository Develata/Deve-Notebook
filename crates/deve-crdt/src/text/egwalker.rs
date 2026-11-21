//! Eg-walker replay with FugueMax ordering (work item W2, `docs/work/1a.md`).
//!
//! Follows [E] Gentle and Kleppmann, "Collaborative Text Editing with
//! Eg-walker", arXiv 2409.14252, §3.2–3.6, with the FugueMax ordering of
//! [F] Weidner and Kleppmann, "The Art of the Fugue", arXiv 2305.00583,
//! Algorithm 1 with the §5.3 changes. The output equals the definitional
//! semantics of `docs/work/1a-semantics.md` §2.
//!
//! # State
//!
//! - the **event graph**: every applied event, in application order (a
//!   topological order, since delivery is causal); events are named by
//!   their index in that order;
//! - the **document**: the visible characters of the whole applied version,
//!   updated by transformed operations;
//! - the **critical prefixes**: the prefixes of the application order that
//!   are critical versions ([E] §3.5) of the applied graph, each with its
//!   frontier and document length;
//! - optionally, the **internal state** ([`walker::Walker`]): the record
//!   sequence of a replay that started at one critical prefix.
//!
//! A critical version `V` of a graph `G` (every event is in `V` or after
//! all of `V`) is a prefix of every topological order of `G`: an event
//! outside `V` follows all of `V`. So critical versions are prefixes of the
//! application order, and a prefix `k` stays critical after adding `e` iff
//! the frontier of `k` is in `Events(e.parents)`. That condition is
//! monotone in `k`, so the critical prefixes form a stack: adding `e` pops
//! the ones it is not after, and pushes the whole graph.
//!
//! # Applying an event
//!
//! Let `k*` be the largest critical prefix of `G ∪ {e}` other than the whole
//! graph ([E] §3.6, "the latest critical version that happened before both
//! `e_new` and `V_curr`").
//!
//! - **Fast path** ([E] §3.5, second optimization): if `k* = |G|`, the
//!   parent version of `e` is the whole current version, so `e` applies to
//!   the document unchanged; no internal state is needed.
//! - **Otherwise** the internal state must be rooted at a critical prefix
//!   `≤ k*`. A kept state rooted at `b ≤ k*` is reused; else the state is
//!   rebuilt from a single base run for the document at `k*`, replaying the
//!   events after `k*` without output ([E] §3.6). The prepare version then
//!   retreats and advances to `e.parents`, and `e` is applied, updating the
//!   document by the transformed operation.
//! - **Clearing** ([E] §3.5, first optimization): after an event that leaves
//!   a single-event frontier, the internal state is discarded. Any version
//!   is critical in the graph that exists when it is reached; a single head
//!   is the natural point to drop the state, because concurrent branches are
//!   no longer open. Whether a later event needs a rebuild is decided by
//!   `k*` above, so the policy only affects speed, never results. Clearing
//!   is safe because a replay from a critical version gives the same visible
//!   characters as a replay from the empty version (proof sketch in
//!   [`walker`]'s module docs).
//!
//! [`EgWalkerText::without_optimizations`] disables all three (fast path,
//! clearing, rebuilds): it keeps one internal state from the empty version
//! forever, which is the simplified algorithm of [E] §3.2 and App. B. Tests
//! compare the two.
//!
//! # Complexity
//!
//! Notation: `N` is the document length and `|G|` the number of applied
//! events. For the internal state, `D` is the number of events after its
//! base and `P` the parent edges among them. `R` is the number of records
//! (runs). `F` is the number of stored delete-target fragments over all
//! deletes, `f_d` the number for delete `d`. `K` is the number of records
//! strictly between an insert's origins (the concurrent inserts at that
//! place). Records are not bounded by events: a delete adds one fragment,
//! and up to two splits, for every run its range crosses.
//!
//! - **Fast path:** `O(N + T)` for an insert of `T` characters (a vector
//!   splice), `O(N)` for a delete.
//! - **Moving the prepare version:** `O((D + P) log D)` for the closure.
//!   Then each retreat or advance searches `runs` from the start for every
//!   piece it touches:
//!   - an insert whose characters lie in `s` runs costs `O(s · R)`;
//!   - a delete costs `O(D)` to find its targets plus `O(f_d · R)`, more if
//!     its fragments have since split. A delete over `m` single-character
//!     runs is therefore `Θ(m²)`, not `O(R)`.
//! - **Applying:** `O(R)` to locate the position and to test for a right
//!   child, `O(K²)` to place a concurrent insert, `O(R)` to coalesce runs,
//!   and `O(N)` to update the document.
//! - **Staging:** a reused state is cloned before it is moved, in
//!   `O(R + D + F)`. All target fragments are copied, so `k` concurrent
//!   deletes over `m` fragments each cost `Θ(k · m)` per apply.
//! - **Rebuild:** `D` replayed events at the costs above.
//! - **Critical prefixes:** amortized `O(1)` stack operations per event.
//!   Each check is a graph search of `O(|G|)` events and their parent edges
//!   in the worst case.
//! - **`check_invariants`:** walks per character, not per run, and is meant
//!   for tests only.
//!
//! Phase 1a keeps flat vectors; the B-trees of [E] §3.4 that make the
//! per-event costs logarithmic are a Phase 1b question (measured, not gated).

mod walker;

use super::{TextReplica, VisibleChar};
use crate::ReplayError;
use deve_model::{ActorId, CharId, OpId, TextEvent, TextOp};
use std::collections::BTreeMap;
use walker::Walker;

/// The optimized text replica: Eg-walker replay with FugueMax ordering.
///
/// [`Default`] (and [`EgWalkerText::new`]) enables every optimization;
/// [`EgWalkerText::without_optimizations`] gives the unoptimized replay
/// used as a differential baseline in tests.
#[derive(Clone, Debug)]
pub struct EgWalkerText {
    optimized: bool,
    /// Applied events in application order.
    events: Vec<StoredEvent>,
    /// Event index by ID.
    index: BTreeMap<OpId, usize>,
    /// Frontier of all applied events (ascending indices).
    frontier: Vec<usize>,
    /// Visible text of the whole applied version.
    doc: Vec<VisibleChar>,
    /// Critical prefixes, ascending; the first is always the empty prefix
    /// and the last is always the whole graph.
    critical: Vec<CriticalPrefix>,
    /// Internal state, if kept. In unoptimized mode always present, with
    /// base 0.
    walker: Option<Walker>,
    stats: EgWalkerStats,
}

/// Counters of what [`EgWalkerText`] did: a diagnostic interface for tests
/// and measurements, not part of the replica's semantics. Only successful
/// applies count. Every counter saturates at `u64::MAX` instead of
/// overflowing, so a saturated value means "at least this many".
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct EgWalkerStats {
    /// Events applied by the fast path, without internal state.
    pub fast_path: u64,
    /// Events applied through the internal state.
    pub walked: u64,
    /// Times the internal state was rebuilt from a critical prefix.
    pub rebuilds: u64,
    /// Events replayed (without output) during rebuilds.
    pub replayed: u64,
    /// Times the internal state was discarded at a critical version.
    pub clears: u64,
    /// Retreat calls (Gentle and Kleppmann, §3.2).
    pub retreats: u64,
    /// Advance calls (Gentle and Kleppmann, §3.2).
    pub advances: u64,
}

/// One critical prefix of the application order.
#[derive(Clone, Debug)]
struct CriticalPrefix {
    /// The prefix length: events `0..len`.
    len: usize,
    /// The prefix's frontier.
    frontier: Vec<usize>,
    /// Visible characters of the prefix's version.
    doc_len: usize,
}

/// An applied event as the replica keeps it.
#[derive(Clone, Debug)]
struct StoredEvent {
    id: OpId,
    author: ActorId,
    /// Parent indices, ascending, deduplicated.
    parents: Vec<usize>,
    kind: EventKind,
    /// The inserted text (empty for deletes).
    text: String,
}

#[derive(Clone, Copy, Debug)]
enum EventKind {
    /// Insert `len` characters at prepare-visible position `pos`.
    Insert { pos: usize, len: usize },
    /// Delete `len` characters from prepare-visible position `pos`.
    Delete { pos: usize, len: usize },
}

impl StoredEvent {
    /// The characters an insert adds, with their identities.
    fn visible_chars(&self) -> impl Iterator<Item = VisibleChar> + '_ {
        self.text.chars().enumerate().map(|(i, value)| VisibleChar {
            id: CharId {
                op: self.id,
                offset: u32::try_from(i).expect("validated to fit in u32"),
            },
            value,
            author: self.author,
        })
    }
}

impl Default for EgWalkerText {
    fn default() -> Self {
        Self::new()
    }
}

impl EgWalkerText {
    /// An empty document with every optimization enabled.
    pub fn new() -> Self {
        Self::with_mode(true)
    }

    /// An empty document replayed without the fast path, clearing or
    /// rebuilds: one internal state from the empty version is kept forever
    /// (Gentle and Kleppmann, §3.2). Same output as [`EgWalkerText::new`];
    /// for differential tests.
    pub fn without_optimizations() -> Self {
        Self::with_mode(false)
    }

    fn with_mode(optimized: bool) -> Self {
        Self {
            optimized,
            events: Vec::new(),
            index: BTreeMap::new(),
            frontier: Vec::new(),
            doc: Vec::new(),
            critical: vec![CriticalPrefix {
                len: 0,
                frontier: Vec::new(),
                doc_len: 0,
            }],
            walker: (!optimized).then(|| Walker::new(0, 0)),
            stats: EgWalkerStats::default(),
        }
    }

    /// What the replica has done so far.
    pub fn stats(&self) -> EgWalkerStats {
        self.stats
    }

    /// Number of records in the internal state, or `None` if it is
    /// currently discarded.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn internal_records(&self) -> Option<usize> {
        self.walker.as_ref().map(Walker::record_count)
    }

    /// Number of applied events below the critical version the internal
    /// state was started from, or `None` if it is currently discarded.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn internal_base(&self) -> Option<usize> {
        self.walker.as_ref().map(Walker::base)
    }

    /// Checks the internal state against a direct recomputation of every
    /// record's prepare and effect state, and against the document. Slow,
    /// and `Err` means a bug.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn check_invariants(&self) -> Result<(), String> {
        let mut doc_ids: Vec<CharId> = self.doc.iter().map(|c| c.id).collect();
        doc_ids.sort();
        if doc_ids.windows(2).any(|w| w[0] == w[1]) {
            return Err("duplicate character in the document".into());
        }
        let critical_ok = self.critical.first().is_some_and(|c| c.len == 0)
            && self
                .critical
                .last()
                .is_some_and(|c| c.len == self.events.len())
            && self.critical.windows(2).all(|w| w[0].len < w[1].len);
        if !critical_ok {
            return Err("malformed critical prefix stack".into());
        }
        match &self.walker {
            None => Ok(()),
            Some(w) => {
                // The check compares against the effect version, which is
                // the whole graph after every completed apply; the prepare
                // version may be anywhere.
                w.check(&self.events, &self.doc)
            }
        }
    }

    /// The position in `self.critical` of `k*`: the largest critical prefix
    /// whose frontier lies in `Events(parents)`. The empty prefix always
    /// qualifies.
    fn latest_critical(&self, parents: &[usize]) -> usize {
        (0..self.critical.len())
            .rev()
            .find(|&i| self.reaches_all(parents, &self.critical[i].frontier))
            .expect("the empty prefix is always critical")
    }

    /// Whether every event of `targets` is in `Events(from)`.
    fn reaches_all(&self, from: &[usize], targets: &[usize]) -> bool {
        if targets.iter().all(|t| from.binary_search(t).is_ok()) {
            return true;
        }
        let floor = targets.iter().copied().min().unwrap_or(0);
        let seen = walker::closure_above(&self.events, from, floor);
        targets.iter().all(|t| seen.contains(t))
    }

    /// Validates `event` and converts it, without changing anything.
    fn prepare_event(&self, event: &TextEvent) -> Result<StoredEvent, ReplayError> {
        if self.index.contains_key(&event.id) {
            return Err(ReplayError::DuplicateEvent(event.id));
        }
        let mut parents = Vec::with_capacity(event.text_parents.len());
        // Frontier iteration is ascending, so the first miss is the
        // smallest missing parent.
        for p in event.text_parents.iter() {
            match self.index.get(p) {
                Some(&i) => parents.push(i),
                None => {
                    return Err(ReplayError::MissingParent {
                        event: event.id,
                        parent: *p,
                    });
                }
            }
        }
        parents.sort_unstable();
        parents.dedup();
        let (kind, text) = match &event.op {
            TextOp::Insert { pos, text } => {
                let len = text.chars().count();
                if len == 0 {
                    return Err(ReplayError::EmptyOperation(event.id));
                }
                if u32::try_from(len).is_err() {
                    // Character offsets are u32 (`CharId`).
                    return Err(ReplayError::InsertTooLong(event.id));
                }
                let kind = EventKind::Insert {
                    pos: *pos as usize,
                    len,
                };
                (kind, text.clone())
            }
            TextOp::Delete { pos, len } => {
                if *len == 0 {
                    return Err(ReplayError::EmptyOperation(event.id));
                }
                let kind = EventKind::Delete {
                    pos: *pos as usize,
                    len: *len as usize,
                };
                (kind, String::new())
            }
        };
        Ok(StoredEvent {
            id: event.id,
            author: event.author,
            parents,
            kind,
            text,
        })
    }

    /// Builds the internal state for the critical prefix at position `at`
    /// of `self.critical`, replaying the later events without output.
    /// Returns it with the counters it used, without installing either, so
    /// that a later validation failure can drop both.
    fn rebuild(&self, at: usize) -> (Walker, EgWalkerStats) {
        let base = &self.critical[at];
        let mut w = Walker::new(base.len, base.doc_len);
        let mut stats = EgWalkerStats::default();
        for i in base.len..self.events.len() {
            let (r, a) = w.move_to(&self.events, &self.events[i].parents);
            bump(&mut stats.retreats, r);
            bump(&mut stats.advances, a);
            w.apply(i, &self.events[i], None);
        }
        stats.rebuilds = 1;
        bump(&mut stats.replayed, self.events.len() - base.len);
        (w, stats)
    }
}

impl EgWalkerStats {
    /// Adds `other` field by field, saturating.
    fn add(&mut self, other: &Self) {
        let pairs = [
            (&mut self.fast_path, other.fast_path),
            (&mut self.walked, other.walked),
            (&mut self.rebuilds, other.rebuilds),
            (&mut self.replayed, other.replayed),
            (&mut self.clears, other.clears),
            (&mut self.retreats, other.retreats),
            (&mut self.advances, other.advances),
        ];
        for (field, n) in pairs {
            *field = field.saturating_add(n);
        }
    }
}

/// Adds `n` to a diagnostic counter, saturating at `u64::MAX`. Counters
/// are updated during the commit of an `apply`, after the document and the
/// internal state are installed, so they must never panic there.
fn bump(counter: &mut u64, n: usize) {
    *counter = counter.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
}

/// `OutOfRange` unless the event's positions fit `visible` characters
/// (semantics doc §2, "Validation").
fn check_range(event: &StoredEvent, visible: usize) -> Result<(), ReplayError> {
    let (pos, len, end) = match event.kind {
        EventKind::Insert { pos, .. } => (pos, 0, pos),
        EventKind::Delete { pos, len } => (pos, len, pos.saturating_add(len)),
    };
    if end <= visible {
        Ok(())
    } else {
        let to_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Err(ReplayError::OutOfRange {
            event: event.id,
            pos: to_u32(pos),
            len: to_u32(len),
            visible: to_u32(visible),
        })
    }
}

impl TextReplica for EgWalkerText {
    /// Validates before mutating. Errors are checked in the order
    /// `DuplicateEvent`, `MissingParent`, `EmptyOperation`, `InsertTooLong`,
    /// `OutOfRange` (semantics doc §2). On error the replica is unchanged, including its
    /// internal state and [`EgWalkerText::stats`].
    fn apply(&mut self, event: &TextEvent) -> Result<(), ReplayError> {
        let stored = self.prepare_event(event)?;
        let idx = self.events.len();
        let at = self.latest_critical(&stored.parents);

        if self.optimized && self.critical[at].len == idx {
            // Fast path: the parent version is the whole current version,
            // so the event is its own transformation.
            check_range(&stored, self.doc.len())?;
            match stored.kind {
                EventKind::Insert { pos, .. } => {
                    self.doc.splice(pos..pos, stored.visible_chars());
                }
                EventKind::Delete { pos, len } => {
                    self.doc.drain(pos..pos + len);
                }
            }
            bump(&mut self.stats.fast_path, 1);
        } else {
            // Stage: the work happens on a local state with local counters,
            // installed only after validation succeeds. A kept state is
            // cloned (O(R + D + F) including every stored target fragment;
            // module docs, "Complexity"), since moving its prepare version
            // is already a mutation.
            let usable = self
                .walker
                .as_ref()
                .filter(|w| w.base() <= self.critical[at].len);
            let (mut w, mut staged) = match usable {
                Some(w) => (w.clone(), EgWalkerStats::default()),
                None => {
                    debug_assert!(self.optimized, "the unoptimized state is rooted at 0");
                    self.rebuild(at)
                }
            };
            let (r, a) = w.move_to(&self.events, &stored.parents);
            bump(&mut staged.retreats, r);
            bump(&mut staged.advances, a);
            check_range(&stored, w.prepare_len())?;
            // Validated: nothing below fails.
            w.apply(idx, &stored, Some(&mut self.doc));
            bump(&mut staged.walked, 1);
            self.walker = Some(w);
            self.stats.add(&staged);
        }

        // Commit. The new frontier: parents leave it (a frontier element is
        // maximal, so it is in Events(parents) only if it is a parent).
        self.frontier
            .retain(|f| stored.parents.binary_search(f).is_err());
        self.frontier.push(idx);
        self.index.insert(stored.id, idx);
        self.events.push(stored);
        self.critical.truncate(at + 1);
        self.critical.push(CriticalPrefix {
            len: idx + 1,
            frontier: self.frontier.clone(),
            doc_len: self.doc.len(),
        });
        if self.optimized && self.frontier.len() == 1 && self.walker.take().is_some() {
            bump(&mut self.stats.clears, 1);
        }
        Ok(())
    }

    fn visible(&self) -> Vec<VisibleChar> {
        self.doc.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Diagnostic counters saturate instead of overflowing, so the commit
    /// of an `apply` that bumps them cannot panic.
    #[test]
    fn counters_saturate() {
        let mut c = u64::MAX - 1;
        bump(&mut c, 5);
        assert_eq!(c, u64::MAX);
        bump(&mut c, usize::MAX);
        assert_eq!(c, u64::MAX);

        let full = EgWalkerStats {
            fast_path: u64::MAX,
            walked: u64::MAX - 1,
            rebuilds: u64::MAX,
            replayed: u64::MAX,
            clears: u64::MAX,
            retreats: u64::MAX,
            advances: 1,
        };
        let mut s = full;
        s.add(&EgWalkerStats {
            fast_path: 1,
            walked: 3,
            rebuilds: 1,
            replayed: u64::MAX,
            clears: 1,
            retreats: 1,
            advances: 2,
        });
        assert_eq!(
            s,
            EgWalkerStats {
                walked: u64::MAX,
                advances: 3,
                ..full
            }
        );
    }
}
