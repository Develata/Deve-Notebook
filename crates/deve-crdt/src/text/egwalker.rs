//! Eg-walker replay with FugueMax ordering (work item W2, `docs/work/1a.md`;
//! structures reworked in Phase 1b, B2, `docs/work/1b.md`).
//!
//! Follows [E] Gentle and Kleppmann, "Collaborative Text Editing with
//! Eg-walker", arXiv 2409.14252, §3.2–3.6, with the FugueMax ordering of
//! [F] Weidner and Kleppmann, "The Art of the Fugue", arXiv 2305.00583,
//! Algorithm 1 with the §5.3 changes. The output equals the definitional
//! semantics of `docs/work/1a-semantics.md` §2.
//!
//! # State
//!
//! - the **event graph** ([`store::Store`]): every applied event, in
//!   application order (a topological order, since delivery is causal);
//!   events are named by their index in that order, and inserted
//!   characters by a running number (store module docs, "Numbering");
//! - the **document** ([`doc::Doc`]): the visible characters of the whole
//!   applied version as runs of character numbers, updated by transformed
//!   operations;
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
//! **Testing a critical prefix without a graph search.** Let `k` be a
//! critical prefix of `G` with frontier `F_k`, and let every parent of `e`
//! be in `G`. Then `F_k ⊆ Events(e.parents)` iff some parent has index
//! `≥ k`, or `F_k ⊆ e.parents` as sets:
//!
//! - a parent `p ≥ k` is outside prefix `k`, so by criticality it follows
//!   all of prefix `k`, and `Events(p) ⊇ prefix(k) ⊇ F_k`;
//! - if every parent is `< k`, then `Events(e.parents) ⊆ prefix(k)`. An
//!   element `f` of `F_k` is maximal in prefix `k`, so no other event of
//!   prefix `k` has it in its past, and `f ∈ Events(e.parents)` iff `f` is
//!   itself a parent.
//!
//! So each test costs `O(|F_k| log |parents|)`, where 1a searched the graph
//! (`O(|G|)` per test). 1a's search is kept as a debug assertion.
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
//! - **Validation before effect.** Positions can only be checked once the
//!   prepare version is at `e.parents`. A kept state is moved there in
//!   place; if the event is out of range, the state is moved back to its
//!   previous prepare frontier, which restores exactly the same records
//!   (walker module docs, "Structures"), and nothing else has changed yet.
//!   A rebuilt state is built aside and dropped on error. 1a cloned the
//!   kept state for every apply instead.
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
//! compare the two. Both modes share every data structure, so the
//! structures have their own tests against simple models.
//!
//! # Complexity
//!
//! Notation: `N` is the document length, `S` its number of spans (runs of
//! consecutive character numbers), `|G|` the number of applied events. For
//! the internal state, `R` is the number of records and `D` the number of
//! events after its base; the rest as in the walker module docs. `B` is a
//! B-tree node capacity.
//!
//! - **Fast path:** `O(B log S)` to insert or delete in the document, plus
//!   amortized `O(1)` to store the event.
//! - **`k*`:** `O(|F_k|)` per critical prefix tested (above). Every prefix
//!   tested and rejected is popped, so this is amortized `O(1)` stack work
//!   per event plus the frontier sizes.
//! - **Walked event:** moving the prepare version visits the events that
//!   differ between the two versions ([`walker::diff`]) and costs one keymap
//!   lookup and `O(B log R)` tree work per record each of them touches;
//!   integration and deletion are `O(B log R)` plus the region scan; the
//!   document update is `O(B log S)`.
//! - **Rebuild:** `D` replayed events at the costs above, from one base run.
//! - **`visible()`:** `O(N + S log |G| + E_s)`: one binary search per span
//!   for its first event, then sequential over the events whose character
//!   numbers the span covers, including delete events in between (`E_s`;
//!   a long run of deletes between two visible characters is scanned). On
//!   32-bit targets the output vector limits a document to
//!   `isize::MAX / size_of::<VisibleChar>()` visible characters.
//! - **Repeated rebuilds.** A history that alternates a new root with a
//!   merge of it into a long chain replays the chain each round
//!   (`Θ(r·n + r²)` replayed events over `r` rounds). The measured traces do
//!   not hit it; B6's load generator should include it.
//! - **`check_invariants`:** per character; meant for tests only.
//!
//! # Memory
//!
//! About 70 bytes per event plus 4 per inserted character in the store
//! (store module docs), 12 bytes per critical prefix plus 4 per frontier
//! element, and 8 bytes per document span. The internal state holds a
//! 56-byte record per run of characters with equal states and a keymap
//! entry per record; it is dropped whenever the frontier is a single event.
//! 1a held 72 bytes per visible character (`VisibleChar`), about 136 bytes
//! per event plus a heap `Vec` and `String` each, a `BTreeMap` entry per
//! event, and a `Vec` per critical prefix.

mod doc;
mod seq;
mod store;
mod walker;

use super::{TextReplica, VisibleChar};
use crate::ReplayError;
use deve_model::{CharId, TextEvent, TextOp};
use doc::Doc;
use store::{Critical, Kind, Pending, Store};
use walker::{Op, Walker};

/// Node capacity of the internal state's B-tree.
const WALKER_CAP: usize = 32;

/// The optimized text replica: Eg-walker replay with FugueMax ordering.
///
/// [`Default`] (and [`EgWalkerText::new`]) enables every optimization;
/// [`EgWalkerText::without_optimizations`] gives the unoptimized replay
/// used as a differential baseline in tests.
#[derive(Clone, Debug)]
pub struct EgWalkerText {
    optimized: bool,
    /// Node capacity for the internal state's tree.
    walker_cap: usize,
    /// Applied events in application order.
    store: Store,
    /// Frontier of all applied events (ascending indices).
    frontier: Vec<u32>,
    /// Visible text of the whole applied version.
    doc: Doc,
    /// Critical prefixes, ascending; the first is always the empty prefix
    /// and the last is always the whole graph.
    critical: Critical,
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

impl Default for EgWalkerText {
    fn default() -> Self {
        Self::new()
    }
}

impl EgWalkerText {
    /// An empty document with every optimization enabled.
    pub fn new() -> Self {
        Self::with_mode(true, WALKER_CAP, doc::CAP)
    }

    /// An empty document replayed without the fast path, clearing or
    /// rebuilds: one internal state from the empty version is kept forever
    /// (Gentle and Kleppmann, §3.2). Same output as [`EgWalkerText::new`];
    /// for differential tests.
    pub fn without_optimizations() -> Self {
        Self::with_mode(false, WALKER_CAP, doc::CAP)
    }

    /// Like [`EgWalkerText::new`] (`optimized`) or
    /// [`EgWalkerText::without_optimizations`], with every B-tree node
    /// holding at most `cap ≥ 3` entries, so that small tests reach node
    /// splits, cascading splits and root collapse.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn with_node_capacity(optimized: bool, cap: usize) -> Self {
        Self::with_mode(optimized, cap, cap)
    }

    fn with_mode(optimized: bool, walker_cap: usize, doc_cap: usize) -> Self {
        Self {
            optimized,
            walker_cap,
            store: Store::default(),
            frontier: Vec::new(),
            doc: Doc::with_capacity(doc_cap),
            critical: Critical::new(),
            walker: (!optimized).then(|| Walker::new(0, 0, walker_cap)),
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
        self.walker.as_ref().map(|w| w.base() as usize)
    }

    /// Number of runs of consecutive character numbers in the document.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn document_spans(&self) -> usize {
        self.doc.span_count()
    }

    /// Checks the internal state against a direct recomputation of every
    /// record's prepare and effect state, and against the document, plus
    /// the invariants of every structure. Slow, and `Err` means a bug.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn check_invariants(&self) -> Result<(), String> {
        self.store.check()?;
        self.doc.check()?;
        let n = self.store.len();
        let last = self.critical.len() - 1;
        let critical_ok = self.critical.prefix_len(0) == 0
            && self.critical.prefix_len(last) as usize == n
            && (1..=last).all(|k| self.critical.prefix_len(k - 1) < self.critical.prefix_len(k));
        if !critical_ok {
            return Err("malformed critical prefix stack".into());
        }
        let top: Vec<u32> = self.critical.frontier(last).collect();
        if top != self.frontier || self.critical.doc_len(last) as usize != self.doc.len() {
            return Err("the top critical prefix is not the whole graph".into());
        }
        match &self.walker {
            None => Ok(()),
            Some(w) => {
                // The check compares against the effect version, which is
                // the whole graph after every completed apply; the prepare
                // version may be anywhere.
                w.check(&self.store, &self.doc)
            }
        }
    }

    /// The position in `self.critical` of `k*`: the largest critical prefix
    /// whose frontier lies in `Events(parents)`. The empty prefix always
    /// qualifies. `parents` is ascending.
    fn latest_critical(&self, parents: &[u32]) -> usize {
        let highest = parents.last().copied();
        (0..self.critical.len())
            .rev()
            .find(|&k| {
                // Module docs, "Testing a critical prefix without a graph
                // search".
                let ok = highest.is_some_and(|p| p >= self.critical.prefix_len(k))
                    || self
                        .critical
                        .frontier(k)
                        .all(|f| parents.binary_search(&f).is_ok());
                debug_assert_eq!(ok, self.reaches_all(parents, k), "critical prefix test");
                ok
            })
            .expect("the empty prefix is always critical")
    }

    /// 1a's test: whether the frontier of critical prefix `k` is in
    /// `Events(from)`, by graph search. Debug oracle only.
    fn reaches_all(&self, from: &[u32], k: usize) -> bool {
        let targets: Vec<u32> = self.critical.frontier(k).collect();
        let floor = targets.iter().copied().min().unwrap_or(0);
        let seen = walker::closure_above(&self.store, from, floor);
        targets.iter().all(|t| seen.contains(t))
    }

    /// Validates `event` and converts it, without changing anything.
    fn prepare_event(&self, event: &TextEvent) -> Result<Pending, ReplayError> {
        if self.store.find(&event.id).is_some() {
            return Err(ReplayError::DuplicateEvent(event.id));
        }
        let mut parents = Vec::with_capacity(event.text_parents.len());
        // Frontier iteration is ascending, so the first miss is the
        // smallest missing parent.
        for p in event.text_parents.iter() {
            match self.store.find(p) {
                Some(i) => parents.push(i),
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
        let (kind, pos, len, text) = match &event.op {
            TextOp::Insert { pos, text } => {
                let len = text.chars().count();
                if len == 0 {
                    return Err(ReplayError::EmptyOperation(event.id));
                }
                let Ok(len) = u32::try_from(len) else {
                    // Character offsets are u32 (`CharId`).
                    return Err(ReplayError::InsertTooLong(event.id));
                };
                (Kind::Insert, *pos, len, text.clone())
            }
            TextOp::Delete { pos, len } => {
                if *len == 0 {
                    return Err(ReplayError::EmptyOperation(event.id));
                }
                (Kind::Delete, *pos, *len, String::new())
            }
            TextOp::Undo { .. } | TextOp::Revert { .. } => unreachable!("rejected in `apply`"),
        };
        Ok(Pending {
            id: event.id,
            author: event.author,
            parents,
            kind,
            pos,
            len,
            text,
        })
    }

    /// Builds the internal state for the critical prefix at position `at`
    /// of `self.critical`, replaying the later events without output.
    /// Returns it with the counters it used, without installing either, so
    /// that a later validation failure can drop both.
    fn rebuild(&self, at: usize) -> (Walker, EgWalkerStats) {
        let base = self.critical.prefix_len(at);
        let mut w = Walker::new(base, self.critical.doc_len(at), self.walker_cap);
        let mut stats = EgWalkerStats::default();
        let n = u32::try_from(self.store.len()).expect("event indices fit in u32");
        let mut parents = Vec::new();
        for i in base..n {
            parents.clear();
            parents.extend(self.store.parents(i));
            let (r, a) = w.move_to(&self.store, &parents);
            bump(&mut stats.retreats, r);
            bump(&mut stats.advances, a);
            w.apply(&self.store, i, &Op::stored(&self.store, i), None);
        }
        stats.rebuilds = 1;
        bump(&mut stats.replayed, (n - base) as usize);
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
fn check_range(event: &Pending, visible: usize) -> Result<(), ReplayError> {
    let (pos, len) = match event.kind {
        Kind::Insert => (event.pos, 0),
        Kind::Delete => (event.pos, event.len),
    };
    if (pos as usize).saturating_add(len as usize) <= visible {
        Ok(())
    } else {
        Err(ReplayError::OutOfRange {
            event: event.id,
            pos,
            len,
            visible: u32::try_from(visible).unwrap_or(u32::MAX),
        })
    }
}

impl TextReplica for EgWalkerText {
    /// Validates before mutating. Errors are checked in the order
    /// `DuplicateEvent`, `MissingParent`, `EmptyOperation`, `InsertTooLong`,
    /// `OutOfRange` (semantics doc §2). On error the replica is unchanged,
    /// including its internal state and [`EgWalkerText::stats`].
    ///
    /// After every validity check, returns `CapacityExceeded` if the replica
    /// already holds `u32::MAX - 1` events, or the event would take the
    /// inserted characters or parent links to `u32::MAX` (store module docs,
    /// "Numbering"). That is a replica limit, not a validity rule.
    fn apply(&mut self, event: &TextEvent) -> Result<(), ReplayError> {
        if !matches!(event.op, TextOp::Insert { .. } | TextOp::Delete { .. }) {
            todo!("B3: undo and revert are implemented by the B3 work items");
        }
        let stored = self.prepare_event(event)?;
        let inserted = match stored.kind {
            Kind::Insert => stored.len as usize,
            Kind::Delete => 0,
        };
        // Capacity is a replica limit, reported only after every validity
        // check (including the range check on each path below).
        let room = self.store.has_room(inserted, stored.parents.len());
        let full = ReplayError::CapacityExceeded(event.id);
        // The store keeps fewer than `u32::MAX` events and characters
        // (every earlier push passed `has_room`), so both fit even when
        // `room` is false.
        let idx = u32::try_from(self.store.len()).expect("store invariant: below u32::MAX");
        let at = self.latest_critical(&stored.parents);
        let op = Op {
            id: stored.id,
            kind: stored.kind,
            pos: stored.pos,
            len: stored.len,
            chars_start: u32::try_from(self.store.chars())
                .expect("store invariant: below u32::MAX"),
        };

        if self.optimized && self.critical.prefix_len(at) == idx {
            // Fast path: the parent version is the whole current version,
            // so the event is its own transformation.
            check_range(&stored, self.doc.len())?;
            if !room {
                return Err(full);
            }
            match stored.kind {
                Kind::Insert => self.doc.insert(op.pos as usize, op.chars_start, op.len),
                Kind::Delete => self.doc.delete(op.pos as usize, op.len as usize),
            }
            bump(&mut self.stats.fast_path, 1);
        } else {
            let k = self.critical.prefix_len(at);
            match self.walker.as_mut().filter(|w| w.base() <= k) {
                Some(w) => {
                    // Move the kept state in place; on error move it back
                    // (module docs, "Validation before effect"). `w`
                    // borrows `self.walker` mutably while `self.store` and
                    // `self.doc` are borrowed separately: disjoint fields.
                    let old = w.prepare().to_vec();
                    let (r, a) = w.move_to(&self.store, &stored.parents);
                    let checked = check_range(&stored, w.prepare_len()).and(if room {
                        Ok(())
                    } else {
                        Err(full)
                    });
                    if let Err(e) = checked {
                        w.move_to(&self.store, &old);
                        return Err(e);
                    }
                    // Validated: nothing below fails.
                    w.apply(&self.store, idx, &op, Some(&mut self.doc));
                    bump(&mut self.stats.retreats, r);
                    bump(&mut self.stats.advances, a);
                    bump(&mut self.stats.walked, 1);
                }
                None => {
                    debug_assert!(self.optimized, "the unoptimized state is rooted at 0");
                    let (mut w, mut staged) = self.rebuild(at);
                    let (r, a) = w.move_to(&self.store, &stored.parents);
                    bump(&mut staged.retreats, r);
                    bump(&mut staged.advances, a);
                    check_range(&stored, w.prepare_len())?;
                    if !room {
                        return Err(full);
                    }
                    // Validated: nothing below fails.
                    w.apply(&self.store, idx, &op, Some(&mut self.doc));
                    bump(&mut staged.walked, 1);
                    self.walker = Some(w);
                    self.stats.add(&staged);
                }
            }
        }

        // Commit. The new frontier: parents leave it (a frontier element is
        // maximal, so it is in Events(parents) only if it is a parent).
        self.frontier
            .retain(|f| stored.parents.binary_search(f).is_err());
        self.frontier.push(idx);
        self.store.push(&stored);
        self.critical.truncate_after(at);
        let doc_len = u32::try_from(self.doc.len()).expect("visible ≤ inserted characters");
        self.critical.push(idx + 1, &self.frontier, doc_len);
        if self.optimized && self.frontier.len() == 1 && self.walker.take().is_some() {
            bump(&mut self.stats.clears, 1);
        }
        Ok(())
    }

    fn visible(&self) -> Vec<VisibleChar> {
        let mut out = Vec::with_capacity(self.doc.len());
        for span in self.doc.spans() {
            let end = span.start + span.len;
            let mut n = span.start;
            let mut e = self.store.event_of_char(n);
            loop {
                let r = self.store.rec(e);
                let (op, author) = (self.store.id(e), self.store.author(e));
                let stop = end.min(r.chars_start + r.len);
                let mut offset = n - r.chars_start;
                for piece in self.store.char_slices(n, stop) {
                    // A slice iterator is exact-size, so `extend` writes
                    // without a capacity check per character.
                    out.extend(piece.iter().enumerate().map(|(k, &value)| VisibleChar {
                        id: CharId {
                            op,
                            offset: offset + k as u32,
                        },
                        value,
                        author,
                    }));
                    offset += piece.len() as u32;
                }
                n = stop;
                if n == end {
                    break;
                }
                // The span continues with the next insert's characters,
                // which are numbered right after this one's.
                e += 1;
                while self.store.inserted(e) == 0 {
                    e += 1;
                }
            }
        }
        out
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

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{ActorId, Frontier, IntentId, OpId};

    fn ins(id: u64, parents: &[u64], pos: u32, text: &str) -> TextEvent {
        TextEvent {
            id: OpId::from_u64(id),
            author: ActorId::from_u64(1),
            intent: IntentId::from_u64(id),
            text_parents: parents
                .iter()
                .map(|&p| OpId::from_u64(p))
                .collect::<Frontier>(),
            auth_deps: Frontier::root(),
            op: TextOp::Insert {
                pos,
                text: text.to_owned(),
            },
        }
    }

    /// `CapacityExceeded` comes after every validity error, on the fast
    /// path, the kept-state path and the rebuild path, and leaves the
    /// replica unchanged (B2 review, finding 1). A test-only limit of 5
    /// inserted characters stands in for `u32::MAX`.
    #[test]
    fn capacity_is_reported_after_validity() {
        for optimized in [true, false] {
            let mut r = if optimized {
                EgWalkerText::new()
            } else {
                EgWalkerText::without_optimizations()
            };
            r.store.set_limit(5);
            r.apply(&ins(1, &[], 0, "ab")).unwrap();
            // Fast path (optimized) or kept state (unoptimized).
            let before = format!("{r:?}");
            assert!(matches!(
                r.apply(&ins(2, &[1], 9, "ccc")).unwrap_err(),
                ReplayError::OutOfRange { .. }
            ));
            assert_eq!(
                r.apply(&ins(2, &[1], 0, "ccc")).unwrap_err(),
                ReplayError::CapacityExceeded(OpId::from_u64(2))
            );
            assert_eq!(format!("{r:?}"), before);

            // A concurrent root: rebuild (optimized) or kept state.
            r.apply(&ins(3, &[], 0, "x")).unwrap();
            // Parents {1}: kept-state path after the rebuild.
            let before = format!("{r:?}");
            assert!(matches!(
                r.apply(&ins(4, &[1], 9, "yy")).unwrap_err(),
                ReplayError::OutOfRange { .. }
            ));
            assert_eq!(
                r.apply(&ins(4, &[1], 0, "yy")).unwrap_err(),
                ReplayError::CapacityExceeded(OpId::from_u64(4))
            );
            assert_eq!(format!("{r:?}"), before);
        }

        // Rebuild path: a single-head replica keeps no walker, so a new
        // root takes the rebuild branch (B2 delta review).
        let mut r = EgWalkerText::new();
        r.store.set_limit(5);
        r.apply(&ins(1, &[], 0, "ab")).unwrap();
        let before = (format!("{r:?}"), r.stats());
        assert!(matches!(
            r.apply(&ins(2, &[], 1, "ccc")).unwrap_err(),
            ReplayError::OutOfRange {
                pos: 1,
                len: 0,
                visible: 0,
                ..
            }
        ));
        assert_eq!((format!("{r:?}"), r.stats()), before);
        assert_eq!(
            r.apply(&ins(2, &[], 0, "ccc")).unwrap_err(),
            ReplayError::CapacityExceeded(OpId::from_u64(2))
        );
        assert_eq!((format!("{r:?}"), r.stats()), before);
    }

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
