//! Eg-walker replay with FugueMax ordering (work item W2, `docs/work/1a.md`;
//! structures reworked in Phase 1b, B2, `docs/work/1b.md`; undo and redo in
//! B3, `docs/work/1b-b3.md` U2).
//!
//! Follows [E] Gentle and Kleppmann, "Collaborative Text Editing with
//! Eg-walker", arXiv 2409.14252, §3.2–3.6, with the FugueMax ordering of
//! [F] Weidner and Kleppmann, "The Art of the Fugue", arXiv 2305.00583,
//! Algorithm 1 with the §5.3 changes. The output equals the definitional
//! semantics of `docs/work/1a-semantics.md` §2 and, for `Undo` and
//! `Revert`, of `docs/work/1b-undo.md` §2–3 under rules v1 (empty horizon,
//! D31).
//!
//! # State
//!
//! - the **event graph** ([`store::Store`]): every applied event, in
//!   application order (a topological order, since delivery is causal);
//!   events are named by their index in that order, and inserted
//!   characters by a running number (store module docs, "Numbering"). It
//!   also holds what undo needs: intent chains, the cover of each `Undo`
//!   (a long one by its two ends, [`cover`] module docs),
//!   the targets of each `Revert`, and the bound `low` (store module docs,
//!   "Undo records");
//! - the **document** ([`doc::Doc`]): the visible characters of the whole
//!   applied version as runs of character numbers, updated by transformed
//!   operations;
//! - the **effect counts** (`e_count`): the undo counts of the whole
//!   applied version, one per event (`control` module docs): a control op
//!   is effective iff its count is 0, a primary op is undone iff its count
//!   is positive;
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
//! - **Fast path** ([E] §3.5, second optimization): if `e` is an insert or
//!   a delete and `k* = |G|`, the parent version of `e` is the whole
//!   current version, so `e` applies to the document unchanged; no internal
//!   state is needed. Nothing covers a new op yet, so it is not undone.
//! - **Otherwise** the internal state must be rooted at a critical prefix
//!   `≤ k*` that passes the base check ("Undo" below). A kept state rooted
//!   at such a `b` is reused; else the state is rebuilt from a single base
//!   run for the document at the largest such prefix, replaying the later
//!   events without output ([E] §3.6). The prepare version then retreats
//!   and advances to `e.parents`, and `e` is applied, updating the document
//!   by the transformed operation.
//! - **Validation before effect.** Positions can only be checked once the
//!   prepare version is at `e.parents`. A kept state is moved there in
//!   place; if the event is out of range, the state is moved back to its
//!   previous prepare frontier, which restores the same logical state: the
//!   same records in the same order with the same states, and the same
//!   counts (walker module docs, "Structures"). Nothing else has changed
//!   yet. The B-tree's node layout is not restored: a leaf split during the
//!   move stays split after the records merge back (U2 review, finding 6),
//!   and no output, counter or later result depends on the layout. A
//!   rebuilt state is built aside and dropped on error. 1a cloned the kept
//!   state for every apply instead. Control ops have no positions: they
//!   are validated completely before anything moves.
//! - **Clearing** ([E] §3.5, first optimization): after an event that leaves
//!   a single-event frontier, the internal state is discarded. Any version
//!   is critical in the graph that exists when it is reached; a single head
//!   is the natural point to drop the state, because concurrent branches are
//!   no longer open. Whether a later event needs a rebuild, and from where,
//!   is decided by `k*` and the base check, so the policy only affects
//!   speed, never results. Clearing is safe because a replay from a
//!   critical version that passes the base check gives the same visible
//!   characters as a replay from the empty version (proof in [`walker`]'s
//!   module docs, "Base characters"), and everything the replica outputs
//!   lives outside the state: the document and the effect counts.
//!
//!   One exception (U2 review, finding 4): a state that a control op used
//!   is *retained* when that op leaves a single head, instead of dropped.
//!   If the next event is a control op that passes the base check against
//!   it (`base ≤ k*` and `base ≤ low`), it continues on that state instead
//!   of rebuilding; any other event that commits drops it. Undo and redo
//!   come in runs on one head (`x`, undo, redo, undo the redo, ...), and
//!   every rebuild for such a run replays the run so far. The retained
//!   state holds every applied event, and invariant K holds for it, so the
//!   reuse is the same decision as for a kept state. A rejected event
//!   leaves it in place.
//!
//! [`EgWalkerText::without_optimizations`] disables all three (fast path,
//! clearing, rebuilds): it keeps one internal state from the empty version
//! forever, which is the simplified algorithm of [E] §3.2 and App. B. Tests
//! compare the two. Both modes share every data structure, so the
//! structures have their own tests against simple models.
//!
//! # Undo (Phase 1b, B3)
//!
//! **Validation** (spec V1, from the replay past only). An `Undo` covers the
//! inserts and deletes of its target intent key in `Events(parents)`: the
//! intent chain lists the candidates, and membership is "below `k*`" or one
//! graph search above it ([`Past`]). The entries that are given the past
//! take over the cover of the intent's newest `Undo` if that is in it
//! ([`Store::cover`]). No cover is `EmptyUndo`. A `Revert`'s
//! targets must be non-empty, strictly ascending by ID, stored, control
//! ops, and in `Events(parents)`; otherwise `InvalidRevert`. Every target
//! reaches a non-empty set, so under rules v1 a valid `Revert` acts on all
//! of its reach.
//!
//! **Effect.** A control op is always applied through the internal state:
//! showing a character again needs its place among the hidden ones, which
//! only the record sequence knows. The prepare version moves to
//! `e.parents`; the replica turns `e` on in the effect counts
//! ([`control::propagate`]), which gives the net flips of undone bits;
//! the state turns `e` on in its prepare counts, and applies the effect
//! flips to the characters and the document, net per character
//! ([`walker::Walker::apply_control`]). So `apply(e)` moves `P` to
//! `parents(e)`, then `P` becomes `parents(e) ∪ {e}` and `E` becomes `E ∪
//! {e}`, and output comes only from `E` (spec §3.3). The prepare and the
//! effect version keep separate counts and per-character state (walker
//! module docs), since "deleted in `P` implies deleted in `E`" no longer
//! holds.
//!
//! **Base check.** A critical prefix `k` (event indices `0..k`) may be the
//! base of the internal state that applies `e` iff
//!
//! - **(B1)** `prefix(k) ⊆ Events(e.parents)`, that is `k ≤ k*`; and
//! - **(B2)** `low(c) ≥ k` for every control op `c ≥ k` already applied,
//!   and for `e` itself if it is a control op,
//!
//! where `low(c)` (store module docs) bounds from below the insert index of
//! every character whose visibility `c` can change: those of the inserts
//! in its reach and the targets of the deletes in its reach. So (B2) says:
//! nothing a control op in the replayed suffix (or `e`) can show or hide
//! was inserted before the base. The empty prefix always passes. The check
//! includes the event about to be committed (r4 review), and a kept state
//! keeps passing it: (B2) holds for every control op it replayed or
//! applied (**invariant K**, checked by `check_invariants`), so for a new
//! event only `b ≤ k*` and, for a control op, `low(e) ≥ b` are tested.
//!
//! What (B2) buys, for every version `V ⊇ prefix(k)` the state reaches
//! (its prepare and effect versions):
//!
//! 1. every op a control op `c ≥ k` lists or covers is `≥ k`: an insert `o`
//!    in its reach has `o ≥ low(c) ≥ k`; a delete `d` follows the inserts
//!    of its targets, so `d > low(d) ≥ low(c) ≥ k`; a listed control op
//!    follows its own reach. So the state's counts need only events `≥ k`
//!    (walker module docs, (W5));
//! 2. a primary op `o < k` has the same undone bit in `V` as in
//!    `prefix(k)`: the `Undo`s that cover it are in its future, the ones
//!    `≥ k` do not reach it (1), and those `< k` are cancelled in `V` only
//!    by `Revert`s `< k` (those `≥ k` list only ops `≥ k`);
//! 3. a delete `d ≥ k` that targets a character inserted before `k` has
//!    `low(d) < k`, so no control op `≥ k` reaches it (its `low` would be
//!    `≤ low(d)`), and no control op `< k` does (it would be in `d`'s past):
//!    `d` is not undone in any version;
//! 4. so a character `x` inserted before `k` and invisible at `prefix(k)` is
//!    invisible in every such `V`: its insert's undone bit is fixed (2), and
//!    a delete hiding it is `< k` with a fixed bit (2) or `≥ k` and never
//!    undone (3);
//! 5. and a character `x` visible at `prefix(k)` is visible in `V` iff no
//!    delete in `V \ prefix(k)` targets it: its insert is not undone (2),
//!    the deletes `< k` that target it stay undone (2), and those `≥ k` are
//!    never undone (3).
//!
//! (5) is a statement per version, not a monotonicity: the prepare version
//! can retreat past such a delete, and then `x` is visible there again (U2
//! review, finding 5: base `{I}` where `I` inserts `x`, then three events
//! with the single parent `I`, delivered in order: insert `a`, delete `x`,
//! insert at position 1; the last one's prepare version retreats the
//! delete, shows `x` again, and needs it for position 1). Only along a
//! chain of growing versions, such as the effect version, does a hidden
//! `x` stay hidden.
//! (4) and (5) are what the base run of the walker needs (walker module
//! docs, "Base characters"). E7's fixed base `{12}` fails (B2): the undo of
//! `dw` reaches `w`, inserted at index 2; the rebuild runs from prefix 2.
//!
//! **Rebuilds with control ops.** A rebuild replays the suffix without
//! output, so its effect state is not built step by step: each replayed
//! insert's characters start with the replica's final undone bit, and a
//! replayed delete marks its targets deleted in the effect state only if
//! it is not undone now. At the end of the replay the effect state is the
//! final one, and the event being applied changes it from there. The
//! prepare counts are built by replay, so the prepare version is exact at
//! every step.
//!
//! **Delete targets.** A delete's targets are fixed at its parent version
//! (spec §3.1). The state records them as exact key ranges (`targets`,
//! `pool`), splitting records along them, on every path through the state.
//! A delete on the fast path, or one whose targets are base characters,
//! is replayed by every later rebuild that (B2) puts below its targets'
//! inserts, so its exact ranges are recomputed there by stable identity.
//! What survives clearing is `low`: exact on the fast path (the smallest
//! character number the document removes) and for targets known by number
//! or still visible; 0 if a target is a base character already hidden in
//! the effect version, which only lowers the base.
//!
//! # Reporting changes (Phase 1b, B6.7, D41)
//!
//! [`EgWalkerText::apply_reporting`] is `apply` with the document's edit
//! log on (`doc` module docs, "Edit log"). Every change to the visible
//! document of an apply is a call of `Doc::insert`, `Doc::reinsert` or
//! `Doc::delete` on `self.doc`, whichever path it takes: the fast path
//! (`Doc::insert`, `Doc::delete`), a walked insert or delete on a kept or a
//! rebuilt state (`Walker::apply` with the document), or a control op
//! (`Walker::apply_control` with an `Effect`, whose `change_eff` hides and
//! shows runs with `Doc::delete` and `Doc::reinsert`). The document is the
//! visible text, so the log, replayed in order, takes `visible()` from
//! before the call to after it. After the apply commits, each logged edit
//! is converted to a [`VisibleChange`]: an insert's character numbers to
//! `VisibleChar`s as [`TextReplica::visible`] does it (a new insert's
//! characters are in the store only after the commit). Each logged insert
//! names the insert event its characters belong to (the walker knows it
//! from the record it shows, `Rec::op`), so the conversion needs no
//! character-number lookup. Adjacent edits are coalesced by the rules in
//! `apply_reporting`'s docs; a control op's changes are not minimal.
//!
//! **No effect before validation.** No path changes `self.doc` before every
//! check of the event has passed, so a rejected event logs nothing: the
//! fast path checks the range and capacity before its edit; a kept state
//! moves (`Walker::move_to`, which never sees the document) and moves back
//! on error before any edit; a rebuild replays without the document
//! (`rebuild` passes `None`) and is dropped on error; a control op is
//! validated by `prepare_event` and the capacity check before
//! `apply_control` runs, and nothing fails after that. `apply_reporting`
//! asserts the empty log on `Err` in debug builds.
//!
//! **How many edits.** An insert reports exactly one. A delete reports one
//! per maximal run of its targets that is contiguous in the visible
//! document, possibly none (targets already hidden by a concurrent delete
//! or an undo): on a walked delete, a concurrent insert that the prepare
//! version does not have can sit between its targets. A control op can
//! report many.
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
//!   amortized `O(1)` to store the event and one hash-map update for its
//!   intent.
//! - **`k*`:** `O(|F_k|)` per critical prefix tested (above). Every prefix
//!   tested and rejected is popped, so this is amortized `O(1)` stack work
//!   per event plus the frontier sizes.
//! - **Walked event:** moving the prepare version visits the events that
//!   differ between the two versions ([`walker::diff`]) and costs one keymap
//!   lookup and `O(B log R)` tree work per record each of them touches;
//!   integration and deletion are `O(B log R)` plus the region scan; the
//!   document update is `O(B log S)`.
//! - **Rebuild:** `D` replayed events at the costs above, from one base run.
//!   With control ops, the base check scans the critical prefixes from
//!   `k*` down and the control ops after them: `O(prefixes + controls)`,
//!   both bounded by `D`.
//! - **Control op:** finding a new `Undo`'s cover costs the intent and
//!   membership lookups and chain walk in [`Store::cover`]. Propagation
//!   costs are in the `control` module docs, including one pass per read
//!   of an incomplete long cover ([`Store::covered`]). The effect change is
//!   `O(F log F + P log U + P' log P' + U)` (`Walker::apply_eff_flips`).
//!   Active delete ranges meeting the redone ones are merged before
//!   intersection, so no pair of ranges produces its own piece. Add
//!   record updates per changed run.
//!   The rebuild it needs replays from below everything its reach can show
//!   or hide: an undo of recent typing replays only that typing, but an
//!   undo of a delete of old text replays from that text's insert, which
//!   can be most of the history (the "fetch by stable ID" base of spec
//!   §3.3 would avoid it; not implemented).
//! - **`apply_reporting`:** the apply, plus `O(1)` per logged edit and
//!   `O(1)` amortized per reported character; no lookup and no full copy.
//! - **`visible()`:** `O(N + S log |G| + E_s)`: one binary search per span
//!   for its first event, then sequential over the events whose character
//!   numbers the span covers, including delete and control events in
//!   between (`E_s`; a long run of them between two visible characters is
//!   scanned). On 32-bit targets the output vector limits a document to
//!   `isize::MAX / size_of::<VisibleChar>()` visible characters.
//! - **`undone()`, `control()`:** scanning the controls, reading the covers
//!   and reaches (including the passes above), map and set operations and
//!   sorting. Meant for audits and tests. `control()` walks each
//!   effective op's reach separately, so a `Revert` chain of length `L`
//!   costs `Ω(L²)` there.
//! - **`Revert` chains** (U2 review, finding 4; measured by
//!   `revert_chain_cost` in `tests/text_egwalker.rs` with
//!   [`EgWalkerStats::control_edges`]). On one character `x`, let `c₁ =
//!   Undo(x)` and `cⱼ = Revert(cⱼ₋₁)` with parent `cⱼ₋₁`. Each link toggles
//!   every earlier link in the effect counts and again in the prepare
//!   counts, `Θ(j)` edges, so `Θ(L²)` for consecutive links: the retained
//!   state (above, "Clearing") makes `c₁`'s rebuild the only one (`L =
//!   256`: 65,792 edges, 1 replayed event). With a fast-path primary op
//!   between links, the retained state is dropped and every link rebuilds
//!   from below `x` (its `low` is 0), replaying the chain so far with its
//!   cascades: `Θ(L²)` replayed events and `Θ(L³)` edges (`L = 256`:
//!   65,536 replayed events, 2.86 million edges). Not fixed: avoiding it
//!   needs the stable-ID base of spec §3.3, or keeping the state across
//!   primary ops.
//! - **Repeated rebuilds.** A history that alternates a new root with a
//!   merge of it into a long chain replays the chain each round
//!   (`Θ(r·n + r²)` replayed events over `r` rounds). The measured traces do
//!   not hit it; B6's load generator should include it.
//! - **`check_invariants`:** includes per-character checks and passes over
//!   incomplete long covers. Diagnostic reads do not count as replay.
//!
//! # Memory
//!
//! [`EgWalkerText::heap_bytes`] gives the bytes a replica holds now; what
//! follows is where they go. About 78 bytes per event plus 4 per inserted character in the store
//! (store module docs), one intent-map entry per distinct intent key, 4
//! bytes per event of effect counts, 12 bytes per critical prefix plus 4
//! per frontier element, and 8 bytes per document span. A control op adds
//! 12 bytes plus 4 per entry of its cover or target list; a cover of more
//! than 64 ops takes 8 in all (store module docs, "Memory"). The list
//! offsets are `u64`, so the lists' total length is no capacity bound. The internal state holds
//! a 56-byte record per run of characters with equal states, a keymap
//! entry per record, and 4 bytes of prepare counts per event after its
//! base; it is dropped whenever the frontier is a single event, except
//! that a state a control op used is retained at that single head until
//! the next event commits ("Clearing"). That raises the peak: if the next
//! event is a primary op that needs a rebuild (for example a new root), the
//! retained state and the rebuilt one are alive together until the commit
//! drops the retained one (B3 delta review), so the peak can be two
//! internal states. A replica idle after an undo also keeps the retained
//! state until its next event. B6 measures both. 1a held 72
//! bytes per visible character (`VisibleChar`), about 136 bytes per event
//! plus a heap `Vec` and `String` each, a `BTreeMap` entry per event, and a
//! `Vec` per critical prefix.
mod control;
mod cover;
mod doc;
mod heap;
mod reporting;
mod seq;
mod since;
mod store;
mod walker;

use super::{TextReplica, VisibleChange, VisibleChar};
use crate::replay::{ApplyError, Entry, ReplayMetrics, Step, WalkSource, checked_result};
use crate::{ControlState, LogCorrupt, ReplayError, ReplayPast, UndoneOp};
use control::Counts;
use deve_model::{CharId, Frontier, OpId, TextEvent, TextOp};
use doc::{Doc, Edit};
pub use since::DiffRun;
use std::collections::{BTreeMap, BTreeSet};
use store::{Chunked, Critical, Kind, Pending, Store};
use walker::{Effect, Op, Path, Walker};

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
    /// Undo counts of the whole applied version, the effect version of
    /// every apply (`control` module docs), by event index.
    e_count: Chunked<u32>,
    /// Critical prefixes, ascending; the first is always the empty prefix
    /// and the last is always the whole graph.
    critical: Critical,
    /// Internal state, if kept. In unoptimized mode always present, with
    /// base 0.
    walker: Option<Walker>,
    /// The internal state a control op used, set aside when that op left a
    /// single head (module docs, "Clearing"). Only the next event may use
    /// it, and only if it is a control op whose base check it passes; any
    /// committed primary op drops it. Optimized mode only.
    retained: Option<Walker>,
    stats: EgWalkerStats,
    #[cfg(feature = "testkit")]
    replay_metrics: ReplayMetrics,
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
    /// Times the internal state was discarded at a critical version, or set
    /// aside after a control op (module docs, "Clearing").
    pub clears: u64,
    /// Retreat calls (Gentle and Kleppmann, §3.2).
    pub retreats: u64,
    /// Advance calls (Gentle and Kleppmann, §3.2).
    pub advances: u64,
    /// Bases the undo base check rejected (module docs, "Undo"): critical
    /// prefixes passed over before a rebuild, and kept internal states
    /// discarded because their base was too late for a control op. A
    /// retained state (module docs, "Clearing") that fails the check is
    /// dropped without being counted.
    pub bases_rejected: u64,
    /// Characters a control op made visible again (net over the event).
    pub chars_shown: u64,
    /// Characters a control op hid (net over the event).
    pub chars_hidden: u64,
    /// Control-list entries visited by undo propagation (`control` module
    /// docs), in the replica's effect counts and in the internal state's
    /// prepare counts, replays included: the work behind control ops that
    /// `replayed` does not count (U2 review, finding 4).
    pub control_edges: u64,
}

impl Default for EgWalkerText {
    fn default() -> Self {
        Self::new()
    }
}

/// The replica's effect counts as [`control::Counts`].
struct EffectCounts<'a>(&'a mut Chunked<u32>);

impl Counts for EffectCounts<'_> {
    fn get(&self, i: u32) -> Step<u32> {
        effect_count(self.0, i)
    }
    fn set(&mut self, i: u32, value: u32) -> Step<()> {
        *self
            .0
            .try_get_mut(i as usize)
            .ok_or("effect count: event index")? = value;
        Ok(())
    }
}

fn effect_count(counts: &Chunked<u32>, i: u32) -> Step<u32> {
    counts
        .try_get(i as usize)
        .copied()
        .ok_or("effect count: event index")
}

impl EgWalkerText {
    /// An empty document with every optimization enabled.
    pub fn new() -> Self {
        Self::with_mode(true, WALKER_CAP, doc::CAP)
    }

    /// **Test support (`testkit`).** Lowers the replica limit of
    /// [`ReplayError::CapacityExceeded`](crate::ReplayError::CapacityExceeded)
    /// from `u32::MAX` to `first_illegal`: after an event, the totals of
    /// events, inserted characters and parent links must each stay strictly
    /// below it. The ledger's hold tests use this seam instead of
    /// re-implementing the limit (`docs/work/1b-b5-impl.md`, L1). Not in the
    /// default build.
    #[cfg(feature = "testkit")]
    pub fn set_capacity_limit(&mut self, first_illegal: usize) {
        self.store.set_limit(first_illegal);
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
            e_count: Chunked::default(),
            critical: Critical::new(),
            walker: (!optimized).then(|| Walker::new(0, 0, walker_cap)),
            retained: None,
            stats: EgWalkerStats::default(),
            #[cfg(feature = "testkit")]
            replay_metrics: ReplayMetrics::default(),
        }
    }

    /// The heap this replica holds, in bytes: the capacities of its own
    /// containers, spare room and a kept internal state included.
    ///
    /// It is never below what dropping the replica frees, in the bytes asked
    /// of the allocator, and above it only by what std does not tell about
    /// its maps: at most 23 bytes for the intents, and up to 1.4 times their
    /// own bytes and two nodes for each B-tree map, of the authors and of a
    /// kept internal state (`heap` module docs). Two replicas of one history
    /// can differ: a clone's `Vec`s have no spare capacity, and a refused
    /// event can leave some behind. Not counted: the value itself (`size_of`), and what the
    /// allocator adds to each block.
    ///
    /// Constant time: no event, character, chunk or tree node is visited.
    pub fn heap_bytes(&self) -> u64 {
        let Self {
            optimized: _,
            walker_cap: _,
            store,
            frontier,
            doc,
            e_count,
            critical,
            walker,
            retained,
            stats: _,
            #[cfg(feature = "testkit")]
                replay_metrics: _,
        } = self;
        let kept = walker.iter().chain(retained).map(Walker::heap);
        let bytes = store.heap()
            + heap::vec(frontier)
            + doc.heap()
            + e_count.heap()
            + critical.heap()
            + kept.sum::<usize>();
        bytes as u64
    }

    /// What the replica has done so far.
    pub fn stats(&self) -> EgWalkerStats {
        self.stats
    }

    /// Judges `event` as [`TextReplica::apply`] does, with every past
    /// question (an `Undo`'s cover, a `Revert`'s targets, at or above the
    /// critical prefix `k*`) asked of `past` instead of a walk of the
    /// replica's own past. The debug oracle `reaches_all` does not run.
    ///
    /// On a sound replica, with `past` exact for `event`, the inner result
    /// is `apply`'s answer, with the same error, and the replica ends in
    /// `apply`'s state. `Ok(Err(e))` is a refusal and leaves the replica
    /// as `apply` leaves it. The outer `Err` means the replica broke an
    /// invariant or `past` answered something it cannot hold (or failed
    /// itself): the caller must discard the replica. This entry never
    /// panics.
    pub fn apply_checked(
        &mut self,
        event: &TextEvent,
        past: &mut impl ReplayPast,
    ) -> Result<Result<(), ReplayError>, LogCorrupt> {
        checked_result(self.run(event, Entry::Checked(past)), event.id)
    }

    /// Replays an admitted event using exact membership in its replay past.
    /// Parents must have been applied first. Discard the replica on error.
    pub fn apply_admitted(
        &mut self,
        event: &TextEvent,
        past: &mut impl ReplayPast,
    ) -> Result<(), LogCorrupt> {
        self.run(event, Entry::Admitted(past))
            .map_err(|error| error.corrupt(event.id))
    }

    /// Diagnostics for admission and trusted replay.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn replay_counters(&self) -> crate::testkit::ReplayCounters {
        let mut counters = self.replay_metrics.0;
        counters.stored_cover_steps = self.store.cover_steps();
        counters
    }

    /// The heads of the full applied replica.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn applied_frontier(&self) -> Frontier {
        self.frontier.iter().map(|&i| self.store.id(i)).collect()
    }

    /// The length of `k*`, the critical prefix an event with `parents`
    /// would be applied from, as the entries select it (without the debug
    /// oracle), or `None` if a parent is not applied. For tests that check
    /// the selection against a reference past, the cross-check the checked
    /// entries do not run (`docs/work/2-p2d.md`, "The kernels' debug
    /// walks").
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn critical_prefix_for(&self, parents: &Frontier) -> Option<u32> {
        let mut indices = parents
            .iter()
            .map(|parent| self.store.find(parent))
            .collect::<Option<Vec<_>>>()?;
        indices.sort_unstable();
        indices.dedup();
        let at = self
            .latest_critical(&indices, false, &mut ReplayMetrics::default())
            .ok()?;
        Some(self.critical.prefix_len(at))
    }

    fn run(&mut self, event: &TextEvent, entry: Entry<'_>) -> Result<(), ApplyError> {
        // A copy, written back on every answer: the counters are cumulative,
        // and a call that panics keeps the counts before it.
        #[cfg(feature = "testkit")]
        let mut metrics = self.replay_metrics.clone();
        #[cfg(not(feature = "testkit"))]
        let mut metrics = ReplayMetrics::default();
        let result = self.apply_event(event, entry, &mut metrics);
        #[cfg(feature = "testkit")]
        {
            self.replay_metrics = metrics;
        }
        result
    }

    /// Number of records in the internal state, or `None` if it is
    /// currently discarded. A state retained by a control op at a single
    /// head counts as present.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn internal_records(&self) -> Option<usize> {
        self.walker
            .as_ref()
            .or(self.retained.as_ref())
            .map(Walker::record_count)
    }

    /// Number of applied events below the critical version the internal
    /// state was started from, or `None` if it is currently discarded.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn internal_base(&self) -> Option<usize> {
        self.walker
            .as_ref()
            .or(self.retained.as_ref())
            .map(|w| w.base() as usize)
    }

    /// Number of runs of consecutive character numbers in the document.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn document_spans(&self) -> usize {
        self.doc.span_count()
    }

    /// Whether the undo base check (module docs, "Undo") accepts the
    /// version `base` as the base of a rebuild that applies `event` next.
    /// `None` if `event` fails the checks made before its positions (shape,
    /// parents, `EmptyUndo`, `InvalidRevert`), or `base` is not a critical
    /// version of the applied graph inside `event`'s parent version.
    ///
    /// It judges the base only. Positions are checked by `apply`, at the
    /// prepare version, so an out-of-range insert or delete can get
    /// `Some(true)` here and `OutOfRange` from `apply` (U2 review, finding
    /// 7); callers that need both must check the positions themselves.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn base_is_admissible(&self, base: &Frontier, event: &TextEvent) -> Option<bool> {
        let (pending, at) = self
            .prepare_event(event, Entry::Walking, &mut ReplayMetrics::default())
            .ok()?;
        let mut want: Vec<u32> = base
            .iter()
            .map(|id| self.store.find(id))
            .collect::<Option<_>>()?;
        want.sort_unstable();
        let p = (0..=at).find(|&p| self.critical.frontier(p).eq(want.iter().copied()))?;
        let k = self.critical.prefix_len(p);
        let low = self.control_low_from(k).min(event_low(&pending));
        Some(low >= k)
    }

    /// Checks the internal state against a direct recomputation of every
    /// record's prepare and effect state, and against the document, plus
    /// the invariants of every structure and the replica's undo counts.
    /// Slow, and `Err` means a bug.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice.
    #[doc(hidden)]
    pub fn check_invariants(&self) -> Result<(), String> {
        self.store.check()?;
        self.doc.check()?;
        self.critical.check()?;
        self.e_count.check()?;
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
        // The effect counts, by reverse topological evaluation over the
        // whole graph.
        let n32 = u32::try_from(n).expect("event indices fit in u32");
        if self.e_count.len() != n {
            return Err("effect counts do not cover the events".into());
        }
        let counts = walker::counts_from(&self.store, 0, n32, |_| true)?;
        if let Some(i) = (0..n).find(|&i| counts[i] != *self.e_count.get(i)) {
            return Err(format!(
                "event {i}: effect count {}, expected {}",
                self.e_count.get(i),
                counts[i]
            ));
        }
        // `low` (store module docs): the definition for control ops; for a
        // delete, only that it is a lower bound where the internal state
        // knows its targets (below).
        for k in 0..self.store.control_count() {
            let c = self.store.control_at(k);
            let want = self.store.ctl(c).map(|t| self.store.low(t)).min();
            if want != Some(self.store.low(c)) {
                return Err(format!(
                    "control op {c}: low is not the minimum of its list"
                ));
            }
        }
        if self.retained.is_some() && (self.walker.is_some() || self.frontier.len() != 1) {
            return Err("a retained state beside a kept one, or not at a single head".into());
        }
        for w in self.walker.iter().chain(&self.retained) {
            // The base check held for every control op the state replayed
            // or applied (module docs, "Undo").
            let k = w.base();
            if self.control_low_from(k) < k {
                return Err(format!("a control op after the base {k} reaches below it"));
            }
            // The check compares against the effect version, which is the
            // whole graph after every completed apply; the prepare version
            // may be anywhere.
            w.check(&self.store, &self.doc, |i| *self.e_count.get(i as usize))?;
            w.check_delete_lows(&self.store)?;
        }
        Ok(())
    }

    /// [`TextReplica::apply`], reporting the visible document's edits into
    /// `changes`, which is cleared first (module docs, "Reporting
    /// changes").
    ///
    /// Postcondition on `Ok`: applying `changes` in order (each at positions
    /// in the sequence as it stands then, see [`VisibleChange`]) to
    /// `visible()` as it was before the call gives `visible()` after it,
    /// character IDs and authors included. An insert reports exactly one
    /// edit; a delete one per maximal run of its targets that is contiguous
    /// in the visible document, possibly none; a control op any number.
    /// No change is empty. Two consecutive changes are never an insert that
    /// continues the insert before it to the right (its `pos` at that
    /// insert's end), nor two deletes at the same position or with the
    /// second ending where the first starts. Other changes that could be
    /// merged are left apart: a control op that shows `a` and then `b`,
    /// both at position 0, reports two inserts.
    ///
    /// On `Err`: `changes` is empty, and the replica is unchanged as for
    /// `apply`, with the same errors in the same order.
    ///
    /// Cost: that of `apply`, plus `O(1)` per edit the document made and
    /// `O(1)` amortized per reported character; no character-number lookup
    /// and no copy of the document. Plain `apply` does not log.
    pub fn apply_reporting(
        &mut self,
        event: &TextEvent,
        changes: &mut Vec<VisibleChange>,
    ) -> Result<(), ReplayError> {
        changes.clear();
        self.doc.start_log(Vec::new());
        let result = TextReplica::apply(self, event);
        let log = self.doc.take_log().expect("the log was started above");
        match result {
            Ok(()) => {
                // Committed: the event is the last one stored.
                let applied =
                    u32::try_from(self.store.len() - 1).expect("event indices fit in u32");
                for &edit in &log {
                    self.report(edit, applied, changes);
                }
            }
            // Module docs, "No effect before validation".
            Err(_) => debug_assert!(log.is_empty(), "a rejected event changed the document"),
        }
        result
    }

    /// [`Self::apply_checked`], reporting the visible document's edits into
    /// `changes` (cleared first) exactly as [`Self::apply_reporting`] does
    /// on `Ok`. On `Ok(Err(_))` and on the outer `Err`, `changes` is empty.
    ///
    /// Besides `apply_checked`'s failures, the outer `Err` answers a replica
    /// whose edit log is already on (left by a call that panicked), a
    /// refusal that edited the document, an edit the reporter cannot
    /// decode from the store, and a delete whose merge with the deletes
    /// before it leaves `u32` (`check_edits`, exact: a sound replica never
    /// meets it); each means the replica is broken. Edits are
    /// checked before any is reported. This entry never panics.
    pub fn apply_reporting_checked(
        &mut self,
        event: &TextEvent,
        past: &mut impl ReplayPast,
        changes: &mut Vec<VisibleChange>,
    ) -> Result<Result<(), ReplayError>, LogCorrupt> {
        changes.clear();
        let corrupt = |reason| LogCorrupt {
            event: event.id,
            reason,
        };
        if self.doc.logging() {
            return Err(corrupt("text reporting: edit log already on"));
        }
        // On `Ok`, the event is stored at this index (`apply_event` numbers
        // it by the same length).
        let applied = self.store.len();
        self.doc.start_log(Vec::new());
        let result = self.apply_checked(event, past);
        // Nothing in `apply_checked` turns the log off, so it is `Some`.
        let log = self.doc.take_log().unwrap_or_default();
        match result {
            Ok(Ok(())) => {
                let applied = self.check_edits(&log, applied).map_err(corrupt)?;
                for edit in log {
                    self.report(edit, applied, changes);
                }
            }
            // Module docs, "No effect before validation".
            Ok(Err(_)) if !log.is_empty() => {
                return Err(corrupt("text reporting: refused event edited document"));
            }
            Ok(Err(_)) | Err(_) => {}
        }
        result
    }

    /// Checks [`Self::report`]'s preconditions for every edit of `log`,
    /// before any is reported, and returns the applied event's index
    /// (`applied`, the store's length before the call, as a `u32`).
    ///
    /// - An insert must name characters its event inserted (`event: None`
    ///   names the applied event).
    /// - Every `u32` sum `report`'s delete merge forms must fit: it runs
    ///   `report`'s coalescing on the changes' shapes, in `u64`, and
    ///   checks exactly the sums `report` evaluates (`pos + len` of the
    ///   last delete when its position differs from the one before, and
    ///   the merged total `l + len`). Inserts take part, since they end a
    ///   run of deletes.
    ///
    /// A valid replica passes: a run of deletes that `report` merges is a
    /// range of the intermediate visible version where that run starts (not
    /// of the version before the event: an `Undo` can first restore `a`
    /// before `bc`, then delete `b` and `c`, merging to `Delete(1, 2)`
    /// whose end passes the old length 2). That version's length is at most
    /// the store's inserted characters, which `has_room` keeps below
    /// `u32::MAX`, so every sum fits. The check is exact, not a bound: a log
    /// passes if and only if `report` forms no sum above `u32::MAX`
    /// (`apply_checked_reporting_edit_checks` checks both directions).
    /// Cost: `O(log)` time, and one shape per change `report` would keep.
    fn check_edits(&self, log: &[Edit], applied: usize) -> Step<u32> {
        // The shape of one change `report` keeps: an insert's end
        // position, or a delete's position and length.
        enum Shape {
            Insert { end: u64 },
            Delete { pos: u64, len: u64 },
        }
        const MAX: u64 = u32::MAX as u64;
        let applied = u32::try_from(applied).map_err(|_| "text reporting: event index")?;
        let mut shapes: Vec<Shape> = Vec::new();
        for edit in log {
            match *edit {
                Edit::Insert {
                    pos,
                    event,
                    start,
                    len,
                } => {
                    let r = self.store.try_rec(event.unwrap_or(applied))?;
                    let fits = start.checked_add(len).is_some_and(|end| {
                        r.chars_start <= start
                            && u64::from(end) <= u64::from(r.chars_start) + u64::from(r.len)
                            && end as usize <= self.store.chars()
                    });
                    if r.kind != Kind::Insert || !fits {
                        return Err("text reporting: inserted characters");
                    }
                    let (pos, len) = (u64::from(pos), u64::from(len));
                    match shapes.last_mut() {
                        Some(Shape::Insert { end }) if *end == pos => *end += len,
                        _ => shapes.push(Shape::Insert { end: pos + len }),
                    }
                }
                Edit::Delete { pos, len } => {
                    shapes.push(Shape::Delete {
                        pos: u64::from(pos),
                        len: u64::from(len),
                    });
                    // `report`'s merge loop, step for step.
                    while let [
                        ..,
                        Shape::Delete { pos: p, len: l },
                        Shape::Delete { pos, len },
                    ] = shapes.as_mut_slice()
                    {
                        if *p != *pos {
                            let end = *pos + *len;
                            if end > MAX {
                                return Err("text reporting: deleted range");
                            }
                            if end != *p {
                                break;
                            }
                        }
                        if *l + *len > MAX {
                            return Err("text reporting: deleted range");
                        }
                        *p = (*p).min(*pos);
                        *l += *len;
                        shapes.pop();
                    }
                }
            }
        }
        Ok(applied)
    }

    /// Appends `edit` to `changes`, coalescing it with the last change
    /// (**invariant C**: the rules in [`EgWalkerText::apply_reporting`]).
    /// `applied` is the index of the event just applied, which an insert
    /// with `event: None` belongs to.
    ///
    /// An insert that continues the last insert extends its characters in
    /// place, so `k` single-character edits of one run cost `O(k)`
    /// amortized. A delete is merged with the last delete, and again while
    /// the new last pair merges: a control op hides characters in number
    /// order, not in document order, so a merge can make the delete before
    /// it adjacent (the log `Delete 0`, `Delete 1`, `Delete 0` on three
    /// characters is one delete). An insert needs no such cascade: a
    /// continued insert keeps its position, so the change before it is no
    /// more adjacent to it than before.
    fn report(&self, edit: Edit, applied: u32, changes: &mut Vec<VisibleChange>) {
        match edit {
            Edit::Insert {
                pos,
                event,
                start,
                len,
            } => {
                let continues = matches!(
                    changes.last(),
                    Some(VisibleChange::Insert { pos: p, chars })
                        if u64::from(*p) + chars.len() as u64 == u64::from(pos)
                );
                if !continues {
                    changes.push(VisibleChange::Insert {
                        pos,
                        chars: Vec::with_capacity(len as usize),
                    });
                }
                let Some(VisibleChange::Insert { chars, .. }) = changes.last_mut() else {
                    unreachable!("an insert was pushed or continued above");
                };
                self.push_event_chars(event.unwrap_or(applied), start, start + len, chars);
            }
            Edit::Delete { pos, len } => {
                changes.push(VisibleChange::Delete { pos, len });
                while let [
                    ..,
                    VisibleChange::Delete { pos: p, len: l },
                    VisibleChange::Delete { pos, len },
                ] = changes.as_mut_slice()
                {
                    // Deleting forward from the same position, or backward
                    // up to it: both are one delete. The total is at most
                    // the document length, so it fits.
                    if *p != *pos && *pos + *len != *p {
                        break;
                    }
                    *p = (*p).min(*pos);
                    *l += *len;
                    changes.pop();
                }
            }
        }
    }

    /// Appends the characters numbered `start .. end` to `out`, in number
    /// order. Precondition: `start < end` and every one of them is in the
    /// store. Cost: one lookup, then sequential over the events whose
    /// character numbers the range covers.
    fn push_chars(&self, start: u32, end: u32, out: &mut Vec<VisibleChar>) {
        debug_assert!(start < end);
        let mut n = start;
        let mut e = self
            .store
            .event_of_char(n)
            .expect("document holds inserted characters");
        loop {
            let stop = end.min(self.store.rec(e).chars_start + self.store.rec(e).len);
            self.push_event_chars(e, n, stop, out);
            n = stop;
            if n == end {
                break;
            }
            // The range continues with the next insert's characters, which
            // are numbered right after this one's.
            e += 1;
            while self.store.inserted(e) == 0 {
                e += 1;
            }
        }
    }

    /// Appends the characters numbered `start .. end` of insert event `e`
    /// to `out`. Precondition: `start ≤ end`, and they are characters of
    /// `e`. Cost: `O(end − start)` amortized, no lookup.
    fn push_event_chars(&self, e: u32, start: u32, end: u32, out: &mut Vec<VisibleChar>) {
        let r = self.store.rec(e);
        debug_assert!(
            r.kind == Kind::Insert && r.chars_start <= start && end <= r.chars_start + r.len,
            "characters {start}..{end} are not of event {e}"
        );
        let (op, author) = (self.store.id(e), self.store.author(e));
        let mut offset = start - r.chars_start;
        for piece in self.store.char_slices(start, end) {
            // A slice iterator is exact-size, so `extend` writes without a
            // capacity check per character.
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
    }

    /// How many character-number lookups (`Store::event_of_char`) this
    /// replica has made, those of `visible()` included.
    ///
    /// Test probe, not stable API: it exposes an implementation detail and
    /// may change or disappear without notice. Test builds only.
    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn char_lookups(&self) -> u64 {
        self.store.lookups()
    }
    /// The position in `self.critical` of `k*`: the largest critical prefix
    /// whose frontier lies in `Events(parents)`. The empty prefix always
    /// qualifies. `parents` is ascending.
    ///
    /// With `debug_walk` (`apply` only), debug builds cross-check each test
    /// with the graph search `reaches_all`, an exact past walk counted as
    /// `oracle`. The checked and trusted entries never run it.
    fn latest_critical(
        &self,
        parents: &[u32],
        debug_walk: bool,
        metrics: &mut ReplayMetrics,
    ) -> Step<usize> {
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
                if debug_walk {
                    debug_assert_eq!(
                        ok,
                        self.reaches_all(parents, k, metrics),
                        "critical prefix test"
                    );
                }
                ok
            })
            .ok_or("text critical: missing empty prefix")
    }

    /// 1a's test: whether the frontier of critical prefix `k` is in
    /// `Events(from)`, by graph search. Debug oracle only.
    fn reaches_all(&self, from: &[u32], k: usize, metrics: &mut ReplayMetrics) -> bool {
        let targets: Vec<u32> = self.critical.frontier(k).collect();
        let floor = targets.iter().copied().min().unwrap_or(0);
        let seen = walker::counted_closure(&self.store, from, floor, metrics, WalkSource::Oracle);
        targets.iter().all(|t| seen.contains(t))
    }

    /// The smallest [`Store::low`] over the control ops at or after event
    /// index `k`, or `u32::MAX` if there are none.
    fn control_low_from(&self, k: u32) -> u32 {
        let mut low = u32::MAX;
        for j in (0..self.store.control_count()).rev() {
            let c = self.store.control_at(j);
            if c < k {
                break;
            }
            low = low.min(self.store.low(c));
        }
        low
    }

    /// The largest position `p ≤ at` in `self.critical` whose prefix passes
    /// the undo base check for an event with `low` (module docs, "Undo"),
    /// and how many it passed over. Position 0, the empty prefix, always
    /// passes.
    fn admissible(&self, at: usize, low: u32) -> Step<(usize, usize)> {
        let mut low = low;
        let mut j = self.store.control_count();
        for p in (0..=at).rev() {
            let k = self.critical.prefix_len(p);
            while j > 0 && self.store.control_at(j - 1) >= k {
                low = low.min(self.store.low(self.store.control_at(j - 1)));
                j -= 1;
            }
            if low >= k {
                return Ok((p, at - p));
            }
        }
        Err("text admissible base: missing empty prefix")
    }

    /// Validates `event` and converts it, without changing anything.
    /// Returns it with the position of `k*` in `self.critical`.
    fn prepare_event(
        &self,
        event: &TextEvent,
        entry: Entry<'_>,
        metrics: &mut ReplayMetrics,
    ) -> Result<(Pending, usize), ApplyError> {
        let admission = entry.judges();
        let invalid = |error, reason| {
            if admission {
                ApplyError::Admission(error)
            } else {
                ApplyError::Materialize(reason)
            }
        };
        if admission {
            metrics.judgment();
            if self.store.find(&event.id).is_some() {
                return Err(ReplayError::DuplicateEvent(event.id).into());
            }
        }
        let mut parents = Vec::with_capacity(event.text_parents.len());
        // Frontier iteration is ascending, so the first miss is the
        // smallest missing parent.
        for p in event.text_parents.iter() {
            match self.store.find(p) {
                Some(i) => parents.push(i),
                None => {
                    return Err(invalid(
                        ReplayError::MissingParent {
                            event: event.id,
                            parent: *p,
                        },
                        "text parents: missing parent",
                    ));
                }
            }
        }
        parents.sort_unstable();
        parents.dedup();
        let at = self.latest_critical(&parents, matches!(entry, Entry::Walking), metrics)?;
        let supplied = match entry {
            Entry::Walking => None,
            Entry::Checked(past) | Entry::Admitted(past) => Some(past),
        };
        let mut pending = Pending {
            id: event.id,
            author: event.author,
            intent: event.intent,
            parents,
            kind: Kind::Insert,
            pos: 0,
            len: 0,
            text: String::new(),
            ctl: Vec::new(),
            target: None,
            low: 0,
        };
        match &event.op {
            TextOp::Insert { pos, text } => {
                let len = text.chars().count();
                if len == 0 {
                    return Err(invalid(
                        ReplayError::EmptyOperation(event.id),
                        "text insert: empty text",
                    ));
                }
                let Ok(len) = u32::try_from(len) else {
                    // Character offsets are u32 (`CharId`).
                    return Err(invalid(
                        ReplayError::InsertTooLong(event.id),
                        "text insert: character count",
                    ));
                };
                (pending.pos, pending.len, pending.text) = (*pos, len, text.clone());
            }
            TextOp::Delete { pos, len } => {
                if *len == 0 {
                    return Err(invalid(
                        ReplayError::EmptyOperation(event.id),
                        "text delete: empty length",
                    ));
                }
                (pending.kind, pending.pos, pending.len) = (Kind::Delete, *pos, *len);
            }
            TextOp::Undo { target } => {
                // The cover: the target intent's inserts and deletes in the
                // replay past (spec §1, "Covering"), ascending.
                let mut past = Past::new(
                    self,
                    &pending.parents,
                    at,
                    event.id,
                    supplied,
                    WalkSource::Cover,
                );
                let cover = self.store.cover(target, &mut past, metrics)?;
                if admission {
                    metrics.judgment();
                }
                pending.low = cover
                    .iter()
                    .map(|&o| self.store.low(o))
                    .min()
                    .ok_or_else(|| {
                        invalid(ReplayError::EmptyUndo(event.id), "text cover: empty cover")
                    })?;
                (pending.kind, pending.ctl) = (Kind::Undo, cover);
                pending.target = Some(*target);
            }
            TextOp::Revert { targets } => {
                // V1: one or more distinct control ops in the replay past,
                // listed in ascending ID order.
                let invalid = |reason| invalid(ReplayError::InvalidRevert(event.id), reason);
                if admission {
                    metrics.judgment();
                    if targets.is_empty() {
                        return Err(invalid("text revert: empty targets"));
                    }
                }
                if targets.windows(2).any(|w| w[0] >= w[1]) {
                    return Err(invalid("text revert: target order"));
                }
                let mut past = Past::new(
                    self,
                    &pending.parents,
                    at,
                    event.id,
                    supplied,
                    WalkSource::Revert,
                );
                let mut list = Vec::with_capacity(targets.len());
                for t in targets {
                    let i = self
                        .store
                        .find(t)
                        .ok_or_else(|| invalid("text revert: target control lookup"))?;
                    if !self.store.try_rec(i)?.kind.is_control() {
                        return Err(invalid("text revert: target control lookup"));
                    }
                    if !past.contains(i, metrics)? {
                        return Err(invalid("text revert: target outside past"));
                    }
                    list.push(i);
                }
                // Every target's reach is non-empty (an `Undo` covers
                // something), so the `Revert`'s is too, and under rules v1
                // nothing in it is frozen (V1, "Reach of a Revert").
                pending.low = list
                    .iter()
                    .map(|&t| self.store.low(t))
                    .min()
                    .ok_or_else(|| invalid("text revert: empty targets"))?;
                (pending.kind, pending.ctl) = (Kind::Revert, list);
            }
        }
        Ok((pending, at))
    }

    /// Builds the internal state for the critical prefix at position `at`
    /// of `self.critical`, replaying the later events without output.
    /// Returns it with the counters it used, without installing either, so
    /// that a later validation failure can drop both.
    ///
    /// The effect state is set from the replica's final undo counts (module
    /// docs, "Undo"): an insert's characters start undone if it is undone
    /// now, and a delete counts on its targets' effect state only if it is
    /// active now. Precondition: the prefix passes the base check.
    fn rebuild(&self, at: usize) -> Step<(Walker, EgWalkerStats)> {
        let base = self.critical.prefix_len(at);
        let mut w = Walker::new(base, self.critical.doc_len(at), self.walker_cap);
        let mut stats = EgWalkerStats::default();
        let n = u32::try_from(self.store.len()).map_err(|_| "text rebuild: event index")?;
        let mut parents = Vec::new();
        for i in base..n {
            parents.clear();
            parents.extend(self.store.parents(i));
            stats.add_moves(w.move_to(&self.store, &parents)?);
            let kind = self.store.try_rec(i)?.kind;
            if kind.is_control() {
                let list: Vec<u32> = self.store.try_ctl(i)?.collect();
                let (_, _, edges) = w.apply_control(&self.store, i, kind, &list, None)?;
                bump_u64(&mut stats.control_edges, edges);
            } else {
                let undone = effect_count(&self.e_count, i)? > 0;
                w.apply(
                    &self.store,
                    i,
                    &Op::stored(&self.store, i)?,
                    undone,
                    None,
                    Path::Replaying,
                )?;
            }
        }
        stats.rebuilds = 1;
        bump(&mut stats.replayed, (n - base) as usize);
        Ok((w, stats))
    }

    /// Applies a validated control op through an internal state whose base
    /// passes the base check (module docs, "Undo"). After `apply`'s
    /// validation nothing fails here; in the trusted entry each step may
    /// answer `LogCorrupt`, and the caller discards the replica.
    fn apply_control(&mut self, stored: &Pending, at: usize, idx: u32) -> Step<()> {
        let mut staged = EgWalkerStats::default();
        let k = self.critical.prefix_len(at);
        let reusable = |w: &Walker| w.base() <= k && w.base() <= stored.low;
        if !self.walker.as_ref().is_some_and(reusable) {
            if !self.optimized {
                return Err("text control: missing unoptimized walker");
            }
            if self.walker.as_ref().is_some_and(|w| w.base() > stored.low) {
                bump(&mut staged.bases_rejected, 1);
            }
            // The state the previous control op left at a single head
            // (module docs, "Clearing"): it holds every event, and invariant
            // K holds for it, so the same base check decides.
            match self.retained.take().filter(|w| reusable(w)) {
                Some(w) => self.walker = Some(w),
                None => {
                    let (p, rejected) = self.admissible(at, stored.low)?;
                    bump(&mut staged.bases_rejected, rejected);
                    let (w, s) = self.rebuild(p)?;
                    staged.add(&s);
                    self.walker = Some(w);
                }
            }
        }
        // `w` borrows `self.walker` while `self.store`, `self.e_count` and
        // `self.doc` are borrowed separately: disjoint fields.
        let w = self.walker.as_mut().ok_or("text control: missing walker")?;
        staged.add_moves(w.move_to(&self.store, &stored.parents)?);
        // The effect version first, at the level of ops; then the state
        // applies the net flips to the characters and the document.
        let (flips, e_edges) = control::propagate(
            &self.store,
            stored.kind,
            &stored.ctl,
            true,
            &mut EffectCounts(&mut self.e_count),
        )?;
        let e_count = &self.e_count;
        let (shown, hidden, p_edges) = w.apply_control(
            &self.store,
            idx,
            stored.kind,
            &stored.ctl,
            Some(Effect {
                flips: &flips,
                undone: &|i| Ok(effect_count(e_count, i)? > 0),
                doc: &mut self.doc,
            }),
        )?;
        bump(&mut staged.walked, 1);
        bump(&mut staged.chars_shown, shown);
        bump(&mut staged.chars_hidden, hidden);
        bump_u64(&mut staged.control_edges, e_edges);
        bump_u64(&mut staged.control_edges, p_edges);
        self.stats.add(&staged);
        Ok(())
    }

    fn apply_event(
        &mut self,
        event: &TextEvent,
        entry: Entry<'_>,
        metrics: &mut ReplayMetrics,
    ) -> Result<(), ApplyError> {
        let admission = entry.judges();
        let (mut stored, at) = self.prepare_event(event, entry, metrics)?;
        let inserted = match stored.kind {
            Kind::Insert => stored.len as usize,
            _ => 0,
        };
        // Capacity is a replica limit, reported only after every validity
        // check (including the range check on each path below).
        let room = self.store.has_room(inserted, stored.parents.len());
        let full = ReplayError::CapacityExceeded(event.id);
        if !admission && !room {
            return Err("text numbering: store capacity".into());
        }
        // The store keeps fewer than `u32::MAX` events and characters
        // (every earlier push passed `has_room`), so both fit even when
        // `room` is false.
        let idx = u32::try_from(self.store.len()).map_err(|_| "text numbering: event index")?;
        let op = Op {
            id: stored.id,
            kind: stored.kind,
            pos: stored.pos,
            len: stored.len,
            chars_start: u32::try_from(self.store.chars())
                .map_err(|_| "text numbering: character index")?,
        };

        if stored.kind.is_control() {
            // Control ops always go through an internal state: re-showing
            // a character needs its place among the hidden ones (module
            // docs, "Undo").
            if !room {
                return Err(full.into());
            }
            self.apply_control(&stored, at, idx)?;
        } else if self.optimized && self.critical.prefix_len(at) == idx {
            // Fast path: the parent version is the whole current version,
            // so the event is its own transformation. Nothing covers the
            // new op yet, so it is not undone.
            if admission {
                metrics.judgment();
                check_range(&stored, self.doc.len())?;
            }
            if !room {
                return Err(full.into());
            }
            let position_error = |reason| match (stored.kind, reason) {
                (Kind::Insert, "sequence locate: out of range") => "fast insert: locate past end",
                (Kind::Delete, "sequence locate: out of range") => "fast delete: locate past end",
                (Kind::Delete, "document delete: end with characters left") => {
                    "fast delete: end with characters left"
                }
                _ => reason,
            };
            match stored.kind {
                Kind::Insert => self
                    .doc
                    .insert(op.pos as usize, op.chars_start, op.len)
                    .map_err(position_error)?,
                _ => {
                    // The targets are the document's characters there, so
                    // their smallest number gives the exact `low`.
                    let min = self
                        .doc
                        .delete(op.pos as usize, op.len as usize)
                        .map_err(position_error)?;
                    stored.low = self.store.event_of_char(min)?;
                }
            }
            bump(&mut self.stats.fast_path, 1);
        } else {
            let k = self.critical.prefix_len(at);
            // A kept state passed the base check for every control op it
            // holds, and a primary op adds none: only `base ≤ k` matters.
            match self.walker.as_mut().filter(|w| w.base() <= k) {
                Some(w) => {
                    // Move the kept state in place; on error move it back
                    // (module docs, "Validation before effect"). `w`
                    // borrows `self.walker` mutably while `self.store` and
                    // `self.doc` are borrowed separately: disjoint fields.
                    let old = admission.then(|| w.prepare().to_vec());
                    let moves = w.move_to(&self.store, &stored.parents)?;
                    if let Some(old) = old {
                        metrics.judgment();
                        let checked = check_range(&stored, w.prepare_len()).and(if room {
                            Ok(())
                        } else {
                            Err(full)
                        });
                        if let Err(e) = checked {
                            w.move_to(&self.store, &old)?;
                            return Err(e.into());
                        }
                    }
                    // After `apply`'s validation nothing below fails; in
                    // the trusted entry a step may answer `LogCorrupt`.
                    stored.low = w.apply(
                        &self.store,
                        idx,
                        &op,
                        false,
                        Some(&mut self.doc),
                        Path::Kept,
                    )?;
                    self.stats.add_moves(moves);
                    bump(&mut self.stats.walked, 1);
                }
                None => {
                    if !self.optimized {
                        return Err("text primary: missing unoptimized walker".into());
                    }
                    let (p, rejected) = self.admissible(at, u32::MAX)?;
                    let (mut w, mut staged) = self.rebuild(p)?;
                    bump(&mut staged.bases_rejected, rejected);
                    staged.add_moves(w.move_to(&self.store, &stored.parents)?);
                    if admission {
                        metrics.judgment();
                        check_range(&stored, w.prepare_len())?;
                    }
                    if !room {
                        return Err(full.into());
                    }
                    // After `apply`'s validation nothing below fails; in
                    // the trusted entry a step may answer `LogCorrupt`.
                    stored.low = w.apply(
                        &self.store,
                        idx,
                        &op,
                        false,
                        Some(&mut self.doc),
                        Path::Rebuilt,
                    )?;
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
        self.store.push(&stored)?;
        // Nothing lists the new op yet: count 0, so a new control op is
        // effective and a new primary op is not undone.
        self.e_count.push(0);
        self.critical.truncate_after(at);
        let doc_len = u32::try_from(self.doc.len()).map_err(|_| "text critical: visible length")?;
        self.critical.push(idx + 1, &self.frontier, doc_len);
        // Clearing (module docs): a control op's state is set aside for the
        // next event instead of dropped; every other commit drops it.
        self.retained = None;
        if self.optimized
            && self.frontier.len() == 1
            && let Some(w) = self.walker.take()
        {
            bump(&mut self.stats.clears, 1);
            if stored.kind.is_control() {
                self.retained = Some(w);
            }
        }
        Ok(())
    }

    /// The reach of control op `c` (spec U9): its cover for an `Undo`, the
    /// union of its targets' reaches for a `Revert`.
    fn reach(&self, c: u32) -> BTreeSet<u32> {
        let mut out = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut stack = vec![c];
        while let Some(t) = stack.pop() {
            if !seen.insert(t) {
                continue;
            }
            match self.store.rec(t).kind {
                Kind::Undo => out.extend(self.store.ctl(t)),
                Kind::Revert => stack.extend(self.store.ctl(t)),
                Kind::Insert | Kind::Delete => unreachable!("reach of a primary op"),
            }
        }
        out
    }
}

/// `low` of an event about to be applied: a control op's, or "no reach"
/// (`u32::MAX`) for a primary op, which the base check then ignores.
fn event_low(e: &Pending) -> u32 {
    if e.kind.is_control() { e.low } else { u32::MAX }
}

/// Membership in `Events(parents)`: everything below the critical prefix
/// `k*` is in it; the events after it are found by one graph search, made
/// on the first query that needs it.
struct Past<'a, 'p> {
    replica: &'a EgWalkerText,
    parents: &'a [u32],
    floor: u32,
    above: Option<BTreeSet<u32>>,
    event: OpId,
    supplied: Option<&'p mut dyn ReplayPast>,
    source: WalkSource,
}

impl<'a, 'p> Past<'a, 'p> {
    fn new(
        replica: &'a EgWalkerText,
        parents: &'a [u32],
        at: usize,
        event: OpId,
        supplied: Option<&'p mut dyn ReplayPast>,
        source: WalkSource,
    ) -> Self {
        Self {
            replica,
            parents,
            floor: replica.critical.prefix_len(at),
            above: None,
            event,
            supplied,
            source,
        }
    }

    fn contains(&mut self, i: u32, metrics: &mut ReplayMetrics) -> Result<bool, LogCorrupt> {
        if i < self.floor {
            // Prefix `k*` is closed under parents and its frontier is in
            // `Events(parents)`, so all of it is.
            return Ok(true);
        }
        if let Some(past) = self.supplied.as_deref_mut() {
            return metrics.question(past, self.event, self.replica.store.id(i));
        }
        let (store, parents, floor) = (&self.replica.store, self.parents, self.floor);
        Ok(self
            .above
            .get_or_insert_with(|| {
                walker::counted_closure(store, parents, floor, metrics, self.source)
            })
            .contains(&i))
    }
}

impl EgWalkerStats {
    /// Adds a move of the prepare version.
    fn add_moves(&mut self, m: walker::Moves) {
        bump(&mut self.retreats, m.retreats);
        bump(&mut self.advances, m.advances);
        bump_u64(&mut self.control_edges, m.edges);
    }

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
            (&mut self.bases_rejected, other.bases_rejected),
            (&mut self.chars_shown, other.chars_shown),
            (&mut self.chars_hidden, other.chars_hidden),
            (&mut self.control_edges, other.control_edges),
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

/// [`bump`] for counts that are already `u64` (control edges).
fn bump_u64(counter: &mut u64, n: u64) {
    *counter = counter.saturating_add(n);
}

/// `OutOfRange` unless the event's positions fit `visible` characters
/// (semantics doc §2, "Validation"). Control ops have no positions.
fn check_range(event: &Pending, visible: usize) -> Result<(), ReplayError> {
    let (pos, len) = match event.kind {
        Kind::Insert => (event.pos, 0),
        Kind::Delete => (event.pos, event.len),
        Kind::Undo | Kind::Revert => return Ok(()),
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
    /// `DuplicateEvent`, `MissingParent`, then `EmptyOperation`,
    /// `InsertTooLong`, `OutOfRange` for inserts and deletes, or
    /// `EmptyUndo`, `InvalidRevert` for control ops (semantics doc §2;
    /// `docs/work/1b-b3.md`, "Error precedence"). On error the replica's
    /// logical state is unchanged: its events, document, undo counts,
    /// critical prefixes, the records, states and counts of its internal
    /// state, and [`EgWalkerText::stats`], so every later result is the same
    /// as if the event had never been offered. The node layout of the
    /// internal state's B-tree may differ (module docs, "Validation before
    /// effect").
    ///
    /// After every validity check, returns `CapacityExceeded` if the replica
    /// already holds `u32::MAX - 1` events, or the event would take the
    /// inserted characters or parent links to `u32::MAX` (store module
    /// docs, "Numbering"). That is a replica limit, not a validity rule.
    /// The total length of the control lists is not bounded.
    fn apply(&mut self, event: &TextEvent) -> Result<(), ReplayError> {
        self.run(event, Entry::Walking)
            .map_err(ApplyError::admission)
    }
    fn visible(&self) -> Vec<VisibleChar> {
        let mut out = Vec::with_capacity(self.doc.len());
        for span in self.doc.spans() {
            self.push_chars(span.start, span.start + span.len, &mut out);
        }
        out
    }

    /// Every op undone in the whole version (count > 0), with the effective
    /// `Undo`s covering it: every `Undo` with count 0 contributes to the ops
    /// it covers. With `C` controls and `M` effective cover entries,
    /// `O(C + M log(1 + M))` plus the passes for incomplete long covers
    /// ([`Store::covered`]).
    fn undone(&self) -> Vec<UndoneOp> {
        let mut by_op: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for k in 0..self.store.control_count() {
            let u = self.store.control_at(k);
            if self.store.rec(u).kind != Kind::Undo || *self.e_count.get(u as usize) != 0 {
                continue;
            }
            for o in self.store.ctl(u) {
                by_op
                    .entry(self.store.id(o))
                    .or_default()
                    .push(self.store.id(u));
            }
        }
        by_op
            .into_iter()
            .map(|(op, mut covered_by)| {
                covered_by.sort_unstable();
                UndoneOp { op, covered_by }
            })
            .collect()
    }

    /// Every control op with its reach if it is effective (count 0), else
    /// empty (U9 under rules v1).
    fn control(&self) -> Vec<ControlState> {
        let mut out: Vec<ControlState> = (0..self.store.control_count())
            .map(|k| {
                let c = self.store.control_at(k);
                let mut effective_on: Vec<_> = if *self.e_count.get(c as usize) == 0 {
                    self.reach(c)
                        .into_iter()
                        .map(|o| self.store.id(o))
                        .collect()
                } else {
                    Vec::new()
                };
                effective_on.sort_unstable();
                ControlState {
                    id: self.store.id(c),
                    author: self.store.author(c),
                    effective_on,
                }
            })
            .collect();
        out.sort_unstable_by_key(|c| c.id);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId};

    fn control(id: u64, parents: &[u64], op: TextOp) -> TextEvent {
        TextEvent {
            id: OpId::from_u64(id),
            author: ActorId::from_u64(1),
            intent: IntentId::from_u64(90),
            text_parents: parents.iter().map(|&p| OpId::from_u64(p)).collect(),
            auth_deps: Frontier::root(),
            op,
        }
    }

    /// `CapacityExceeded` for a control op comes after `EmptyUndo` and
    /// `InvalidRevert`, and leaves the replica unchanged. A test-only limit
    /// of 3 stands in for `u32::MAX`: two events fill it.
    #[test]
    fn control_capacity_is_reported_after_validity() {
        let undo_of = |intent: u64| TextOp::Undo {
            target: IntentKey {
                author: ActorId::from_u64(1),
                intent: IntentId::from_u64(intent),
            },
        };
        for optimized in [true, false] {
            let mut r = if optimized {
                EgWalkerText::new()
            } else {
                EgWalkerText::without_optimizations()
            };
            r.store.set_limit(3);
            r.apply(&ins(1, &[], 0, "a")).unwrap();
            r.apply(&control(2, &[1], undo_of(1))).unwrap();
            let before = (format!("{r:?}"), r.stats());
            for (probe, want) in [
                (
                    control(3, &[2], undo_of(7)),
                    ReplayError::EmptyUndo(OpId::from_u64(3)),
                ),
                (
                    control(
                        3,
                        &[2],
                        TextOp::Revert {
                            targets: vec![OpId::from_u64(1)],
                        },
                    ),
                    ReplayError::InvalidRevert(OpId::from_u64(3)),
                ),
                (
                    control(3, &[2], undo_of(1)),
                    ReplayError::CapacityExceeded(OpId::from_u64(3)),
                ),
                (
                    control(
                        3,
                        &[2],
                        TextOp::Revert {
                            targets: vec![OpId::from_u64(2)],
                        },
                    ),
                    ReplayError::CapacityExceeded(OpId::from_u64(3)),
                ),
            ] {
                assert_eq!(r.apply(&probe), Err(want));
                assert_eq!((format!("{r:?}"), r.stats()), before);
            }
            r.check_invariants().unwrap();
        }
    }

    /// The control lists are not a capacity bound (U2 review, finding 1):
    /// with a test-only limit of 7, three single-character inserts of one
    /// intent and three `Undo`s of it are six events, three characters and
    /// five parent links, all below the limit, while the covers total 9
    /// entries. The sixth event is accepted; a seventh event reaches the
    /// event bound.
    #[test]
    fn control_lists_are_not_a_capacity_bound() {
        let same_intent = |id: u64, parents: &[u64], pos: u32, text: &str| TextEvent {
            intent: IntentId::from_u64(5),
            ..ins(id, parents, pos, text)
        };
        let undo = || TextOp::Undo {
            target: IntentKey {
                author: ActorId::from_u64(1),
                intent: IntentId::from_u64(5),
            },
        };
        for optimized in [true, false] {
            let mut r = if optimized {
                EgWalkerText::new()
            } else {
                EgWalkerText::without_optimizations()
            };
            r.store.set_limit(7);
            r.apply(&same_intent(1, &[], 0, "a")).unwrap();
            r.apply(&same_intent(2, &[1], 1, "b")).unwrap();
            r.apply(&same_intent(3, &[2], 2, "c")).unwrap();
            for id in 4..=6 {
                r.apply(&control(id, &[id - 1], undo())).unwrap();
            }
            assert_eq!(r.store.ctl_pool_len(), 9);
            assert!(r.visible().is_empty());
            r.check_invariants().unwrap();
            let before = (format!("{r:?}"), r.stats());
            assert_eq!(
                r.apply(&control(7, &[6], undo())),
                Err(ReplayError::CapacityExceeded(OpId::from_u64(7)))
            );
            assert_eq!((format!("{r:?}"), r.stats()), before);
        }
    }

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
            bases_rejected: u64::MAX - 2,
            chars_shown: 0,
            chars_hidden: u64::MAX,
            control_edges: 7,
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
            bases_rejected: 1,
            chars_shown: 4,
            chars_hidden: 4,
            control_edges: u64::MAX,
        });
        assert_eq!(
            s,
            EgWalkerStats {
                walked: u64::MAX,
                advances: 3,
                bases_rejected: u64::MAX - 1,
                chars_shown: 4,
                control_edges: u64::MAX,
                ..full
            }
        );
    }

    /// A membership source for events that ask nothing: it records every
    /// question and answers no.
    #[derive(Default)]
    struct Recorded(Vec<(OpId, OpId)>);

    impl ReplayPast for Recorded {
        fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
            self.0.push((event, candidate));
            Ok(false)
        }
    }

    fn primary(id: u64, parents: &[u64], op: TextOp) -> TextEvent {
        TextEvent {
            op,
            ..ins(id, parents, 0, "")
        }
    }

    /// I2's point-of-use cases (`docs/work/2-p2d.md`, "The residuals"):
    /// `1 = Insert(0, first)`, then `2 = second` on the fast path with
    /// parents `{1}`; critical prefix 1's visible length is then shortened
    /// to `short`, a corrupt checkpoint. `3 = Insert(0, "z")` with parents
    /// `{1}` is concurrent with 2, so it rebuilds from prefix 1 and replays
    /// 2 on a prepare version of length `short`. Returns what
    /// `apply_checked` and `apply_admitted` answer for 3, which must agree.
    fn replaying_case(first: &str, second: TextOp, short: u32) -> LogCorrupt {
        let mut r = EgWalkerText::new();
        r.apply(&ins(1, &[], 0, first)).unwrap();
        r.apply(&primary(2, &[1], second)).unwrap();
        assert_eq!(r.stats().fast_path, 2);
        assert_eq!(r.critical.prefix_len(1), 1);
        r.critical.set_doc_len(1, short);
        let third = ins(3, &[1], 0, "z");
        let mut trusted = r.clone();
        let mut past = Recorded::default();
        let checked = r.apply_checked(&third, &mut past).unwrap_err();
        assert!(past.0.is_empty(), "a primary op asks nothing");
        assert_eq!(trusted.apply_admitted(&third, &mut past), Err(checked));
        assert_eq!(checked.event, OpId::from_u64(3));
        checked
    }

    #[test]
    fn apply_checked_replaying_insert_locate_past_end() {
        crate::within(20, || {
            let second = TextOp::Insert {
                pos: 2,
                text: "c".into(),
            };
            assert_eq!(
                replaying_case("ab", second, 1).reason,
                "replaying insert: locate past end"
            );
        });
    }

    #[test]
    fn apply_checked_replaying_delete_locate_past_end() {
        crate::within(20, || {
            let second = TextOp::Delete { pos: 2, len: 1 };
            assert_eq!(
                replaying_case("abc", second, 1).reason,
                "replaying delete: locate past end"
            );
        });
    }

    #[test]
    fn apply_checked_replaying_delete_end_with_characters_left() {
        crate::within(20, || {
            let second = TextOp::Delete { pos: 1, len: 2 };
            assert_eq!(
                replaying_case("abc", second, 2).reason,
                "replaying delete: end with characters left"
            );
        });
    }

    /// The reporter's preconditions (`check_edits`): characters outside
    /// their event and a non-insert event are refused; a delete log passes
    /// exactly when `report`'s merge forms no sum above `u32::MAX`. The
    /// legal log of the cross-model review (P2d-1, BLOCKER): with
    /// `N = 2³¹`, insert `x` at 0, then `N` characters at 0 of the same
    /// intent, then `Undo` it: the log `Delete(N, 1)`, `Delete(0, N)`
    /// merges to `Delete(0, N + 1)`, which fits, though `max(pos) + Σlen`
    /// is `2N + 1`. Synthetic logs: no large document is built.
    #[test]
    fn apply_checked_reporting_edit_checks() {
        crate::within(20, || {
            let mut r = EgWalkerText::new();
            r.apply(&ins(1, &[], 0, "ab")).unwrap();
            r.apply(&primary(2, &[1], TextOp::Delete { pos: 0, len: 1 }))
                .unwrap();
            let insert = |event, start, len| Edit::Insert {
                pos: 0,
                event,
                start,
                len,
            };
            // Event 2 is applied as index 2; index 0 inserted "ab".
            assert_eq!(r.check_edits(&[insert(Some(0), 0, 2)], 2), Ok(2));
            for bad in [
                insert(Some(0), 1, 2),
                insert(Some(0), u32::MAX, 2),
                insert(Some(1), 0, 1),
                insert(None, 0, 1),
            ] {
                assert_eq!(
                    r.check_edits(&[bad], 1),
                    Err("text reporting: inserted characters"),
                    "{bad:?}"
                );
            }
            assert_eq!(
                r.check_edits(&[insert(Some(5), 0, 1)], 2),
                Err("store record: event index")
            );
            let delete = |pos, len| Edit::Delete { pos, len };
            let n = 1u32 << 31;
            // Logs that pass, with what `report` makes of them.
            let reported = |log: &[Edit]| {
                let mut changes = Vec::new();
                for &edit in log {
                    r.report(edit, 2, &mut changes);
                }
                changes
            };
            let gone = |pos, len| VisibleChange::Delete { pos, len };
            for (log, expected) in [
                (vec![delete(n, 1), delete(0, n)], vec![gone(0, n + 1)]),
                (vec![delete(u32::MAX - 1, 1)], vec![gone(u32::MAX - 1, 1)]),
                (vec![delete(u32::MAX, 1)], vec![gone(u32::MAX, 1)]),
                (
                    vec![delete(0, u32::MAX - 1), delete(0, 1)],
                    vec![gone(0, u32::MAX)],
                ),
                (
                    vec![delete(u32::MAX - 1, 1), delete(0, 1)],
                    vec![gone(u32::MAX - 1, 1), gone(0, 1)],
                ),
                (
                    vec![delete(0, n), insert(Some(0), 0, 2), delete(0, n)],
                    reported(&[delete(0, n), insert(Some(0), 0, 2), delete(0, n)]),
                ),
            ] {
                assert_eq!(r.check_edits(&log, 2), Ok(2), "{log:?}");
                assert_eq!(reported(&log), expected, "{log:?}");
            }
            // Logs whose merge really leaves `u32`: a merged total, a
            // cascaded total, and the end of a backward delete.
            for bad in [
                vec![delete(0, n), delete(0, n)],
                vec![delete(1, u32::MAX), delete(1, 1)],
                vec![delete(0, n), delete(1, n), delete(0, 1)],
                vec![delete(0, 1), delete(u32::MAX, 1)],
            ] {
                assert_eq!(
                    r.check_edits(&bad, 2),
                    Err("text reporting: deleted range"),
                    "{bad:?}"
                );
            }
            // Both directions on many small logs near the boundary, against
            // a model of `report`'s merge written in checked `u32`
            // arithmetic (`None`: a sum leaves `u32`). It does not rely on
            // the profile's overflow checks, so it runs in every build: the
            // check must pass exactly the logs the model merges, and `report`
            // must then produce the model's deletes.
            let model = |log: &[(u32, u32)]| -> Option<Vec<VisibleChange>> {
                let mut out: Vec<(u32, u32)> = Vec::new();
                for &d in log {
                    out.push(d);
                    while let [.., (p, l), (q, m)] = out[..] {
                        // `report`'s test: the same position, or the new
                        // delete ending at the old one (only then summed).
                        if p != q && q.checked_add(m)? != p {
                            break;
                        }
                        out.pop();
                        *out.last_mut()? = (p.min(q), l.checked_add(m)?);
                    }
                }
                Some(out.into_iter().map(|(pos, len)| gone(pos, len)).collect())
            };
            let values = [0, 1, 2, n - 1, n, n + 1, u32::MAX - 1, u32::MAX];
            let mut seed = 0x2d1e_u64;
            let mut next = || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                values[(seed >> 33) as usize % values.len()]
            };
            let (mut passed, mut refused) = (0, 0);
            for _ in 0..4_000 {
                let len = 1 + (next() % 4) as usize;
                let pairs: Vec<(u32, u32)> = (0..len).map(|_| (next(), next())).collect();
                let log: Vec<Edit> = pairs.iter().map(|&(p, l)| delete(p, l)).collect();
                let expected = model(&pairs);
                assert_eq!(
                    r.check_edits(&log, 2).is_ok(),
                    expected.is_some(),
                    "{log:?}"
                );
                match expected {
                    // Safe in every profile: the check found no sum to
                    // overflow.
                    Some(changes) => {
                        assert_eq!(reported(&log), changes, "{log:?}");
                        passed += 1;
                    }
                    None => refused += 1,
                }
            }
            assert!(
                passed > 0 && refused > 0,
                "{passed} passed, {refused} refused"
            );
            #[cfg(target_pointer_width = "64")]
            assert_eq!(
                r.check_edits(&[], u32::MAX as usize + 1),
                Err("text reporting: event index")
            );
        });
    }
}
