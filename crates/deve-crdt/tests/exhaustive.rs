//! Bounded exhaustive checks (W4, `docs/work/1a.md`): every small history,
//! in every causal delivery order, instead of random samples.
//!
//! # Text
//!
//! **Bound.** Every history of at most [`TEXT_EVENTS`] = 4 events such
//! that:
//!
//! - each event's `text_parents` are the heads of any causally closed set
//!   of earlier events (an antichain; every version is reachable this
//!   way), so every DAG shape of up to 4 events occurs, three or four
//!   mutually concurrent roots included;
//! - an insert is `"a"` or `"ab"` at every valid position of its parent
//!   version, and a delete has length 1 or 2 at every valid position;
//! - op IDs take the values `1..=4`, in every assignment (so every relative
//!   op-ID order);
//! - the author is a function of the op ID, `ActorId::from_u64(1 + id % 2)`
//!   ([`text_author`]).
//!
//! Up to [`TEXT_VALUE_EVENTS`] = 3 events, the inserts are every text of
//! 1–2 characters over `{a, b}` (6 texts) instead.
//!
//! **Cuts against the `1a.md` proposal**, which asks for 4 events from 2
//! replicas with inserts of 1–2 characters from a 2-letter alphabet:
//!
//! - **Texts at 4 events.** One text per length. Character values never
//!   order characters or interpret positions, so this keeps every ordering
//!   and position case; it does not vary values at 4 events. Values are
//!   varied in the 3-event layer, so an implementation that rebuilds values
//!   from offsets, or mixes up values of equal-length inserts, fails there.
//! - **Authors.** Fixed per op ID instead of chosen. `text_parents` is the
//!   edit base and authors never order anything, so the shapes are not
//!   restricted to two causal chains (an earlier version of this test did
//!   restrict them, which excluded valid histories such as one author
//!   editing from an older version). With both author choices per event
//!   the 4-event level would be 16 times larger: 2,764,352 histories and
//!   6,989,184 delivery paths. The output check still compares authors.
//! - **Parents.** Non-antichain frontiers, which name the same versions as
//!   antichains, are not enumerated.
//!
//! **Enumeration.** A depth-first walk over delivery sequences: a node is a
//! sequence of applied events plus the three replicas after it, and a child
//! appends one new in-bound event whose parents are already applied. So
//! every pair (history, causal delivery order) is exactly one path. Every
//! prefix of a path is itself an in-bound history (the bound is closed
//! under taking down-sets), so comparing at every node is "after every
//! event in every order". "Comparing" is `visible()` against the reference,
//! plus `undone()` and `control()` empty on all three replicas (B3: the
//! other two U9 outputs of a history without control ops). A path counts as
//! a history when its sequence is
//! `causal_order` of its set (smallest ready ID first), so each event set
//! is counted once. Nothing else is deduplicated: histories that differ
//! only by renaming IDs are all checked.
//!
//! One test walks every history of up to 3 events by increasing event
//! count, so a failure there has the fewest events. The 4-event level is
//! split into [`TEXT_SHARDS`] tests by the index of the 2-event prefix.
//! Every layer and shard asserts its exact size.
//!
//! **Size** (2026-11-22): with every text, 24, 1,536 and 133,464 histories
//! of 1, 2 and 3 events (208,368 delivery paths at 3 events); with
//! `"a"`/`"ab"`, 172,772 histories of 4 events with 436,824 delivery
//! paths.
//!
//! Mutants, checked in a scratch copy on 2026-11-22: a plain-Fugue
//! reference (right siblings by `CharId` only) passes the 3-event layer and
//! fails both 4-event shards; an Eg-walker that rebuilds values from
//! offsets (`a` at offset 0, `b` after) passes the 4-event shards and
//! fails the every-text layer at 1 event.
//!
//! # Tree
//!
//! Owned by U3 (`docs/work/1b-b3.md`); the text half above is U4's.
//!
//! **Alphabet.** An event with parents `P` (an antichain of earlier
//! events; non-antichain frontiers name the same versions and are not
//! enumerated) and down-set `D` is one of:
//!
//! - a move `New` under `ROOT`, `TRASH` or a node created in `D` (V4,
//!   `docs/work/1b-undo.md` §5), while the history has fewer than 3 `New`
//!   moves;
//! - a move `Existing(n)` for a node `n` created in `D`, under `ROOT`,
//!   `TRASH` or a node created in `D` (`n` itself included: a self-move);
//! - an `Undo` of an intent key that some move in `D` has (so it is never
//!   `EmptyUndo`);
//! - a `Revert` of a non-empty sorted subset of the control ops in `D`.
//!
//! Op IDs take the values `1..=N` for an `N`-event bound, in every
//! assignment, and moves are named `m<id>`. Under [`UNDO_BOUND`] a move's
//! intent key ranges over `(A, 0)`, `(A, 1)`, `(B, 0)` (U11, the author is
//! part of the key), and a control op's own key is derived from its ID
//! (it matters only in that control ops are never covered). Under
//! [`MOVE_BOUND`] there is no control op, keys are never read, and each
//! move has author 1 and intent = op ID, as in 1a.
//!
//! **Bounds.**
//!
//! - [`MOVE_BOUND`]: up to 4 moves over 3 nodes. This is the 1a bound
//!   migrated to V4.
//! - [`UNDO_BOUND`]: up to 4 events, of which at most 3 moves and at most
//!   2 control ops, over 3 nodes. U11 asks for 3 moves plus 2 control ops
//!   (5 events); see "The U11 bound" below.
//!
//! **Checks.** For every history `S` one event below the bound: its
//! down-set lattice in every delivery order, comparing all three U9 outputs
//! of `MoveTree` (`nodes()`, `undone()`, `control()`) with
//! [`definitional`] after every event. Every smaller history is a
//! down-set of some `S`: it can always be extended inside the bound (by a
//! `New` move under `ROOT` while moves and nodes remain, else by an
//! `Existing` move or an `Undo` of a move in it). Then every history
//! `H = S + x` at the bound with `x` maximal in `H`: apply `x` to every
//! distinct final state of `S` and compare with `definitional(H)`. Every
//! delivery order of `H` ends with a maximal event `x` after an order of
//! `H − x`, so this covers every order of `H`.
//!
//! **Why merging states is sound.** In the lattice, states reached by
//! different orders of one down-set are merged when they are equal.
//! `MoveTree: PartialEq` compares the whole state (all ordered
//! collections), and `apply` is a deterministic function of that state and
//! the event, so equal states have equal futures. Unequal states are all
//! kept.
//!
//! **Migration from 1a** (2026-11-23). The 1a enumeration moved one of 3
//! node labels under `ROOT`, `TRASH` or a label (15 moves), so a label was
//! "created" by its first move and could be a parent before it was ever
//! placed. V4 rejects that, so the alphabet above replaces it: a label's
//! first move becomes its `New` creation, and later moves name
//! `Existing(creating op id)`. Every shape of the 1a bound that V4 still
//! admits is enumerated:
//!
//! - creation: a `New` move under `ROOT`, `TRASH` or an earlier node;
//! - re-parenting and renaming: `Existing` moves, sequential or concurrent;
//! - self-moves, and cycle attempts: two creations, then two concurrent
//!   moves of each node under the other (4 events);
//! - moves to `TRASH`, and moves under a trashed node;
//! - concurrent moves of one node: every antichain of parents.
//!
//! The 1a shapes it drops are exactly those V4 makes invalid or
//! unreachable, or that need more events than the bound: a move under a
//! never-created node, and two concurrent first moves of one label (two
//! creations of one node), are invalid. A node leaving `nodes()` when a
//! lower-timestamp move arrives late is unreachable **in a move-only
//! history**: no move with a lower timestamp than a node's creation can
//! name it, so [`MOVE_BOUND`] has no such history. With control ops a node
//! can leave `nodes()` through an undo ([`UNDO_BOUND`] covers that) and
//! also, with no undone bit changing, when a late ordinary move makes a
//! later-timestamped move skip as a cycle: two creations, one `Undo` of
//! the first, and two concurrent moves of each node under the other,
//! delivered `1, 2, 5, 4, 3` is 4 moves and 1 control op, outside both
//! [`UNDO_BOUND`] and [`U11_BOUND`] (3 moves); the named regression
//! `a_late_move_unplaces_a_node_with_no_bit_change` in
//! `tests/tree_moveop.rs` checks it against the oracle after every step.
//!
//! Cycle attempts of 3 nodes: a chain of three creations and a move of
//! its first node under its last is 4 sequential events and inside
//! [`MOVE_BOUND`]. What the bound lacks is the shape of three created nodes
//! and three mutually concurrent moves, each under the next (6 events);
//! `tests/tree_moveop.rs` checks that shape in every order. Its proptest
//! counts histories whose skipped cycle has 3 or more nodes on the
//! ancestor chain (`generator_covers_skips_undo_and_reordering`).
//!
//! Node IDs are now op IDs, which already range over every assignment, so
//! the 1a deduplication by node naming (and its argument that `MoveTree`
//! is oblivious to node IDs) is gone.
//!
//! **Size** (2026-11-23). [`MOVE_BOUND`]: 8, 168 and 4,640 histories of 1,
//! 2 and 3 moves (7,392 orders of the 3-move ones); 99,360 4-move
//! histories with 249,984 delivery orders. The 1a bound had 60, 4,050,
//! 256,500 (567,000 orders) and 1,856,682 name-canonical 4-move histories
//! (8,138,880 orders): V4 forces the first move to be `New` under `ROOT` or
//! `TRASH`, and every later move draws only from nodes created in its past.
//! [`UNDO_BOUND`]: 24, 1,584 and 136,728 histories of 1, 2 and 3 events
//! (216,144 orders of the 3-event ones); 1,162,104 4-event histories with
//! 2,870,784 delivery orders. Debug build, 2026-11-23: about 1 s per
//! [`MOVE_BOUND`] shard and 12–15 s per [`UNDO_BOUND`] shard, with
//! [`TREE_SHARDS`] shards per bound.
//!
//! **The U11 bound.** U11 asks for up to 3 moves plus 2 control
//! ops over 3 nodes ([`U11_BOUND`], 5 events). In a debug build it did not
//! finish: three shards had used more than 35 CPU-minutes when they were
//! stopped (2026-11-23). The gate therefore runs [`UNDO_BOUND`], U11's
//! bound cut to 4 events. What the cut misses is exactly the histories of
//! 3 moves and 2 control ops; they include the shape of U14's first
//! Lamport vector (`c → U(c) → R(U) → m`, `c → n`), which is a fixture
//! (`tests/common/tree_undo_fixtures.rs`), and `tests/tree_moveop.rs`
//! checks generated histories of up to 40 events with control ops. The
//! full bound is the ignored test
//! `tree_undo_every_history_of_u11_bound`, run on demand in a release
//! build; it passed on 2026-11-23 (see the test's doc comment for the run
//! at the reviewed head): 30, 2,640, 341,820 and 5,810,520 histories of 1
//! to 4 events (14,353,920 orders of the 4-event ones), and 61,027,680
//! 5-event histories with 267,336,000 delivery orders.
//!
//! **Mutants**, checked in a scratch copy of `src/tree/moveop.rs` on
//! 2026-11-23:
//!
//! - moves ordered by op ID alone, ignoring Lamport numbers, fails the
//!   [`MOVE_BOUND`] shards;
//! - move timestamps from heights on the DAG with control ops contracted
//!   (U14's Lamport row) fails the [`UNDO_BOUND`] shards, first at
//!   `c → U(c) → m` and `c → n`, where `m` must replay last.

mod common;

use common::replay_past::{Applied, RefPast, asked_since, text_questions, tree_questions};
use deve_crdt::causal_order;
use deve_crdt::testkit::tree_stats;
use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, VisibleChar, to_string};
use deve_crdt::tree::{MoveTree, TreeEntry, TreeLoad, TreeReplica};
use deve_model::{
    ActorId, CharId, Frontier, IntentId, NodeId, NodeRef, OpId, TextEvent, TextOp, TreeEvent,
    TreeMove, TreeOp,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::time::Instant;

// ===========================================================================
// Shared helpers
// ===========================================================================

/// Whether the positions in `mask` form an antichain: no chosen event is in
/// another chosen event's closure. `closure[i]` includes `i` itself.
fn is_antichain(closure: &[u8], mask: u8) -> bool {
    (0..closure.len()).all(|i| mask & (1 << i) == 0 || closure[i] & !(1 << i) & mask == 0)
}

/// The down-set named by the antichain `mask`.
fn down_set(closure: &[u8], mask: u8) -> u8 {
    (0..closure.len())
        .filter(|&i| mask & (1 << i) != 0)
        .fold(0, |d, i| d | closure[i])
}

/// Whether appending an event with parents `mask` and ID `id` to a sequence
/// that is `causal_order` of its set keeps it so. `causal_order` takes the
/// smallest ready ID first; the new event is ready right after its last
/// parent, so every event placed after that point must have a smaller ID.
/// A prefix of a `causal_order` sequence is `causal_order` of the prefix,
/// so checking one step at a time is enough.
fn stays_canonical(ids: &[u64], mask: u8, id: u64) -> bool {
    let start = (0..ids.len())
        .rev()
        .find(|&i| mask & (1 << i) != 0)
        .map_or(0, |p| p + 1);
    ids[start..].iter().all(|&j| j < id)
}

/// The `u64` that `from_u64` put into a test ID.
fn rank(bytes: &[u8; 32]) -> u64 {
    u64::from_be_bytes(bytes[24..].try_into().unwrap())
}

// ===========================================================================
// Text
// ===========================================================================

/// Most events in a text history.
const TEXT_EVENTS: usize = 4;
/// Insert texts of the full bound: one per length 1–2 (see the module
/// docs).
const TEXT_INSERTS: [&str; 2] = ["a", "ab"];
/// Insert texts of the value-variation layer: every text of 1–2 characters
/// over `{a, b}`.
const TEXT_ALL_INSERTS: [&str; 6] = ["a", "b", "aa", "ab", "ba", "bb"];
/// Most events of the value-variation layer.
const TEXT_VALUE_EVENTS: usize = 3;
/// Delete lengths.
const TEXT_DELETE_LENS: [u32; 2] = [1, 2];
/// Depth at which the 4-event level is split into shards.
const TEXT_SPLIT_DEPTH: usize = 2;
/// Number of 4-event shards.
const TEXT_SHARDS: usize = 2;

/// Coverage flags: kinds of case the enumeration must include.
const SAME_POS_LOWER_ID_SHORTER: usize = 0;
const SAME_POS_LOWER_ID_LONGER: usize = 1;
const SAME_POS_SAME_LENGTH: usize = 2;
const DELETE_OF_CONCURRENTLY_DELETED: usize = 3;
const DELETE_NEXT_TO_CONCURRENT_INSERT: usize = 4;
const MERGE: usize = 5;
const FLAG_NAMES: [&str; 6] = [
    "concurrent inserts at one position of one version, lower ID shorter",
    "concurrent inserts at one position of one version, lower ID longer",
    "concurrent inserts at one position of one version, same length",
    "concurrent deletes of a common character",
    "a delete of a neighbour of a concurrent insert",
    "a merge (an event with two parents)",
];

/// What the coverage flags need to know about one event.
#[derive(Clone)]
enum Kind {
    /// An insert at `pos` of `len` characters; `neighbours` are the visible
    /// characters at `pos − 1` and `pos` of its parent version.
    Insert {
        pos: u32,
        len: usize,
        neighbours: Vec<CharId>,
    },
    /// A delete of `targets` (visible characters of its parent version).
    Delete { targets: Vec<CharId> },
}

/// The current delivery sequence.
#[derive(Default)]
struct TextPath {
    events: Vec<TextEvent>,
    /// Closure of each event, itself included, as a mask over positions.
    closure: Vec<u8>,
    ids: Vec<u64>,
    kind: Vec<Kind>,
    /// Coverage flags of each prefix, as a bit set.
    flags: Vec<u8>,
}

/// The three replicas compared at every node, and the trusted entry's.
#[derive(Clone)]
struct TextReplicas {
    reference: ReferenceText,
    optimized: EgWalkerText,
    plain: EgWalkerText,
    trusted: Trusted,
}

impl TextReplicas {
    fn new() -> Self {
        Self {
            reference: ReferenceText::default(),
            optimized: EgWalkerText::new(),
            plain: EgWalkerText::without_optimizations(),
            trusted: Trusted::default(),
        }
    }
}

/// P2c-0 (`docs/work/2-p2c.md`, group A, "exhaustive"): a replica built
/// only by the trusted entry `apply_admitted` along the same delivery
/// path, with the reference replay past of the path's events.
#[derive(Clone, Default)]
pub(crate) struct Trusted {
    replica: EgWalkerText,
    past: RefPast,
    /// The events replayed, in order, for the expected questions.
    applied: Applied,
    kept: Vec<TextEvent>,
}

impl Trusted {
    /// Replays `event` through the entry and compares every observable
    /// with `want`, the `EgWalkerText::new()` replica after `apply`. The
    /// entry runs no judgment and walks no past.
    pub(crate) fn step(
        &mut self,
        event: &TextEvent,
        want: &EgWalkerText,
        trace: &dyn Fn() -> String,
    ) {
        self.past.add_text(event);
        let questions = text_questions(&self.applied, &self.kept, event);
        let from = self.past.asked.len();
        let before = self.replica.replay_counters();
        if let Err(err) = self.replica.apply_admitted(event, &mut self.past) {
            panic!(
                "the trusted entry refused an in-bound event: {err}
{}",
                trace()
            );
        }
        let after = self.replica.replay_counters();
        assert!(
            asked_since(&self.past, from) == questions
                && after.past_questions - before.past_questions == questions.len() as u64,
            "the trusted entry asked {:?} ({} counted), expected {questions:?}:
{}",
            asked_since(&self.past, from),
            after.past_questions - before.past_questions,
            trace()
        );
        let parents: Vec<OpId> = event.text_parents.iter().copied().collect();
        self.applied.push(event.id, &parents);
        self.kept.push(event.clone());
        let r = &self.replica;
        assert!(
            after.judgments == before.judgments
                && after.past_walk_steps.total() == before.past_walk_steps.total()
                && r.visible() == want.visible()
                && r.undone() == want.undone()
                && r.control() == want.control()
                && r.stats() == want.stats()
                && r.applied_frontier() == want.applied_frontier()
                && r.internal_records() == want.internal_records()
                && r.internal_base() == want.internal_base()
                && r.document_spans() == want.document_spans(),
            "the trusted entry disagrees with apply after this delivery sequence:
{}",
            trace()
        );
        r.check_invariants().unwrap_or_else(|e| {
            panic!(
                "trusted entry invariants: {e}
{}",
                trace()
            )
        });
    }
}

/// Counts of one enumeration pass.
#[derive(Default, Debug)]
struct TextCounts {
    /// Delivery paths (history, order) with exactly the target length.
    orders: u64,
    /// Histories (event sets) with exactly the target length.
    histories: u64,
    /// Histories with each coverage flag.
    flags: [u64; 6],
}

/// Which part of the enumeration one walk runs.
#[derive(Clone, Copy)]
struct Pass {
    /// Paths of exactly this many events are counted; the walk stops there.
    target: usize,
    /// `Some((shard, of))`: only below the 2-event prefixes whose index is
    /// `shard` modulo `of`.
    shard: Option<(usize, usize)>,
    /// The insert texts.
    texts: &'static [&'static str],
}

/// Visible characters at the version named by the down-set `down`.
fn text_visible_at(path: &TextPath, down: u8) -> Vec<VisibleChar> {
    let mut replica = ReferenceText::default();
    for (i, e) in path.events.iter().enumerate() {
        if down & (1 << i) != 0 {
            replica
                .apply(e)
                .expect("a down-set in path order is causal");
        }
    }
    replica.visible()
}

/// Every operation in the bound at a parent version of `len` characters.
fn text_ops(len: u32, texts: &[&str]) -> Vec<TextOp> {
    let mut ops = Vec::new();
    for pos in 0..=len {
        for text in texts {
            ops.push(TextOp::Insert {
                pos,
                text: (*text).to_owned(),
            });
        }
    }
    for l in TEXT_DELETE_LENS {
        for pos in 0..(len + 1).saturating_sub(l) {
            ops.push(TextOp::Delete { pos, len: l });
        }
    }
    ops
}

/// The coverage flags a new event adds against the events of `path`: its
/// kind, the down-set `down` of its parents, its ID and parent count.
fn text_new_flags(path: &TextPath, down: u8, id: u64, parents: u32, kind: &Kind) -> u8 {
    let intersects = |a: &[CharId], b: &[CharId]| a.iter().any(|c| b.contains(c));
    let mut flags = 0u8;
    if parents >= 2 {
        flags |= 1 << MERGE;
    }
    for j in 0..path.events.len() {
        if down & (1 << j) != 0 {
            continue; // in the new event's past, so not concurrent
        }
        match (kind, &path.kind[j]) {
            (
                Kind::Insert { pos, len, .. },
                Kind::Insert {
                    pos: other_pos,
                    len: other_len,
                    ..
                },
            ) if pos == other_pos && down == path.closure[j] & !(1 << j) => {
                let (lower, higher) = if id < path.ids[j] {
                    (*len, *other_len)
                } else {
                    (*other_len, *len)
                };
                flags |= 1
                    << match lower.cmp(&higher) {
                        std::cmp::Ordering::Less => SAME_POS_LOWER_ID_SHORTER,
                        std::cmp::Ordering::Greater => SAME_POS_LOWER_ID_LONGER,
                        std::cmp::Ordering::Equal => SAME_POS_SAME_LENGTH,
                    };
            }
            (Kind::Delete { targets: a }, Kind::Delete { targets: b }) if intersects(a, b) => {
                flags |= 1 << DELETE_OF_CONCURRENTLY_DELETED;
            }
            (Kind::Delete { targets }, Kind::Insert { neighbours, .. })
            | (Kind::Insert { neighbours, .. }, Kind::Delete { targets })
                if intersects(targets, neighbours) =>
            {
                flags |= 1 << DELETE_NEXT_TO_CONCURRENT_INSERT;
            }
            _ => {}
        }
    }
    flags
}

/// A readable trace of a delivery sequence, for failure messages.
fn text_trace(events: &[TextEvent]) -> String {
    let mut out = String::new();
    for (step, e) in events.iter().enumerate() {
        let parents: Vec<u64> = e.text_parents.iter().map(|p| rank(&p.0)).collect();
        let _ = writeln!(
            out,
            "  step {step}: id {} by actor {}, parents {parents:?}, {:?}",
            rank(&e.id.0),
            rank(&e.author.0),
            e.op
        );
    }
    out
}

/// Applies `event` to clones of `state` and compares the three replicas:
/// equal `visible()`, and empty `undone()` and `control()` on each.
/// Panics with a trace on any disagreement.
fn text_step(state: &TextReplicas, path: &TextPath, event: &TextEvent) -> TextReplicas {
    let trace = || {
        let mut sequence = path.events.clone();
        sequence.push(event.clone());
        text_trace(&sequence)
    };
    let mut next = state.clone();
    for (name, result) in [
        ("ReferenceText", next.reference.apply(event)),
        ("EgWalkerText::new()", next.optimized.apply(event)),
        (
            "EgWalkerText::without_optimizations()",
            next.plain.apply(event),
        ),
    ] {
        if let Err(err) = result {
            panic!("{name} rejected an in-bound event: {err}\n{}", trace());
        }
    }
    next.trusted.step(event, &next.optimized, &trace);
    let want = next.reference.visible();
    for (name, got) in [
        ("EgWalkerText::new()", next.optimized.visible()),
        (
            "EgWalkerText::without_optimizations()",
            next.plain.visible(),
        ),
    ] {
        if got != want {
            panic!(
                "text disagreement after the last event of this delivery sequence:\n{}\
                 ReferenceText {:?}: {want:?}\n{name} {:?}: {got:?}",
                trace(),
                to_string(&want),
                to_string(&got),
            );
        }
    }
    // The other two U9 outputs: without a control op both are empty. The
    // undo walk below does not count a history without a control op and
    // relies on this check for it (U11).
    for (name, undone, control) in [
        (
            "ReferenceText",
            next.reference.undone(),
            next.reference.control(),
        ),
        (
            "EgWalkerText::new()",
            next.optimized.undone(),
            next.optimized.control(),
        ),
        (
            "EgWalkerText::without_optimizations()",
            next.plain.undone(),
            next.plain.control(),
        ),
    ] {
        assert!(
            undone.is_empty() && control.is_empty(),
            "{name} reports undo state without a control op:\n{}undone {undone:?}\n\
             control {control:?}",
            trace()
        );
    }
    next
}

/// The text event kind, for the coverage flags.
fn text_kind(op: &TextOp, version: &[VisibleChar]) -> Kind {
    match op {
        TextOp::Insert { pos, text } => {
            let p = usize::try_from(*pos).unwrap();
            let neighbours = [p.checked_sub(1), Some(p)]
                .into_iter()
                .flatten()
                .filter_map(|i| version.get(i).map(|c| c.id))
                .collect();
            Kind::Insert {
                pos: *pos,
                len: text.chars().count(),
                neighbours,
            }
        }
        TextOp::Delete { pos, len } => {
            let p = usize::try_from(*pos).unwrap();
            let l = usize::try_from(*len).unwrap();
            Kind::Delete {
                targets: version[p..p + l].iter().map(|c| c.id).collect(),
            }
        }
        TextOp::Undo { .. } | TextOp::Revert { .. } => {
            panic!("the exhaustive enumeration has no control ops")
        }
    }
}

/// The author of the event with ID `id`: a function of the ID, so that
/// every delivery order of one event set builds the same events. Authors
/// never order anything; two actors still let the output check catch an
/// author mix-up.
fn text_author(id: u64) -> ActorId {
    ActorId::from_u64(1 + id % 2)
}

/// The depth-first walk (see the module docs). `split` counts 2-event
/// prefixes in walk order, for sharding.
fn text_walk(
    pass: Pass,
    path: &mut TextPath,
    state: &TextReplicas,
    canonical: bool,
    split: &mut usize,
    counts: &mut TextCounts,
) {
    let k = path.events.len();
    if k == pass.target {
        counts.orders += 1;
        if canonical {
            counts.histories += 1;
            let flags = path.flags.last().copied().unwrap_or(0);
            for (f, n) in counts.flags.iter_mut().enumerate() {
                *n += u64::from(flags >> f & 1);
            }
        }
        return;
    }
    if k == TEXT_SPLIT_DEPTH {
        let index = *split;
        *split += 1;
        if let Some((shard, of)) = pass.shard
            && index % of != shard
        {
            return;
        }
    }
    for mask in 0u8..(1 << k) {
        if !is_antichain(&path.closure, mask) {
            continue;
        }
        let down = down_set(&path.closure, mask);
        let version = text_visible_at(path, down);
        let text_parents: Frontier = (0..k)
            .filter(|&i| mask & (1 << i) != 0)
            .map(|i| path.events[i].id)
            .collect();
        for op in text_ops(u32::try_from(version.len()).unwrap(), pass.texts) {
            let kind = text_kind(&op, &version);
            for id in 1..=u64::try_from(TEXT_EVENTS).unwrap() {
                if path.ids.contains(&id) {
                    continue;
                }
                let event = TextEvent {
                    id: OpId::from_u64(id),
                    author: text_author(id),
                    intent: IntentId::from_u64(id),
                    text_parents: text_parents.clone(),
                    auth_deps: Frontier::root(),
                    op: op.clone(),
                };
                let next = text_step(state, path, &event);
                let flags = path.flags.last().copied().unwrap_or(0)
                    | text_new_flags(path, down, id, mask.count_ones(), &kind);
                let child_canonical = canonical && stays_canonical(&path.ids, mask, id);
                path.events.push(event);
                path.closure.push(down | (1 << k));
                path.ids.push(id);
                path.kind.push(kind.clone());
                path.flags.push(flags);
                text_walk(pass, path, &next, child_canonical, split, counts);
                path.events.pop();
                path.closure.pop();
                path.ids.pop();
                path.kind.pop();
                path.flags.pop();
            }
        }
    }
}

fn text_pass(pass: Pass) -> TextCounts {
    let mut counts = TextCounts::default();
    let mut split = 0;
    text_walk(
        pass,
        &mut TextPath::default(),
        &TextReplicas::new(),
        true,
        &mut split,
        &mut counts,
    );
    counts
}

/// Pinned sizes of the text enumeration, so that a silently shrinking
/// enumeration fails: `(histories, delivery paths)` per event count.
///
/// Value-variation layer ([`TEXT_ALL_INSERTS`]), 1 to 3 events.
const TEXT_VALUE_SIZES: [(u64, u64); 3] = [(24, 24), (1_536, 1_752), (133_464, 208_368)];
/// The 4-event level with [`TEXT_INSERTS`], per shard.
const TEXT_SHARD_SIZES: [(u64, u64); TEXT_SHARDS] = [(84_570, 218_412), (88_202, 218_412)];

/// Every text history of at most [`TEXT_VALUE_EVENTS`] = 3 events with
/// every insert text of 1–2 characters over `{a, b}`, in every delivery
/// order, by increasing event count. This layer varies character values
/// (so an implementation that rebuilds values from offsets fails here) and
/// contains the `"a"`/`"ab"` bound up to 3 events. Also checks that the
/// enumeration contains each required kind of case.
#[test]
fn text_every_history_up_to_3_events_with_every_text() {
    let started = Instant::now();
    let mut flags = [0u64; 6];
    for target in 1..=TEXT_VALUE_EVENTS {
        let counts = text_pass(Pass {
            target,
            shard: None,
            texts: &TEXT_ALL_INSERTS,
        });
        eprintln!(
            "text, {target} events, every text: {} histories, {} (history, order) pairs",
            counts.histories, counts.orders
        );
        assert_eq!(
            (counts.histories, counts.orders),
            TEXT_VALUE_SIZES[target - 1],
            "the enumeration size changed"
        );
        for (total, n) in flags.iter_mut().zip(counts.flags) {
            *total += n;
        }
    }
    for (name, n) in FLAG_NAMES.iter().zip(flags) {
        eprintln!("text, up to 3 events: {n} histories with {name}");
        assert!(n > 0, "the enumeration has no history with {name}");
    }
    eprintln!("text, up to 3 events: {:?}", started.elapsed());
}

/// One shard of the 4-event text histories, in every delivery order.
fn text_4_event_shard(shard: usize) {
    let started = Instant::now();
    let counts = text_pass(Pass {
        target: TEXT_EVENTS,
        shard: Some((shard, TEXT_SHARDS)),
        texts: &TEXT_INSERTS,
    });
    eprintln!(
        "text, 4 events, shard {shard} of {TEXT_SHARDS}: {} histories, {} (history, order) \
         pairs, {:?}; flags {:?}",
        counts.histories,
        counts.orders,
        started.elapsed(),
        counts.flags
    );
    assert_eq!(
        (counts.histories, counts.orders),
        TEXT_SHARD_SIZES[shard],
        "the enumeration size changed"
    );
}

#[test]
fn text_every_4_event_history_shard_0() {
    text_4_event_shard(0);
}

#[test]
fn text_every_4_event_history_shard_1() {
    text_4_event_shard(1);
}

// ===========================================================================
// Text with control ops (B3 U4)
// ===========================================================================

/// Bounded exhaustive check of text undo (B3 U4, `docs/work/1b-b3.md`;
/// spec `docs/work/1b-undo.md` U11). Owned by U4; the tree half of this
/// file is U3's.
///
/// **Bound.** Every history of at most [`TEXT_EVENTS`] = 4 events with one
/// or two control ops (at most 2, U11), where:
///
/// - parents, primary ops and op IDs are as in the 1a text bound above
///   (antichain parents, `"a"`/`"ab"` inserts and deletes of length 1–2 at
///   every valid position, IDs `1..=4` in every assignment); positions are
///   valid against undo-aware visibility, taken from the generators'
///   [`UndoTextModel`], so the enumeration does not depend on the replicas
///   under test;
/// - every primary op takes each of the three U11 keys
///   ([`UNDO_KEYS`]: `(A, 0)`, `(A, 1)`, `(B, 0)`), and its author is the
///   key's author;
/// - a control op is every valid `Undo` (of a key with a primary op in its
///   past, V1) and every valid `Revert` (a non-empty sorted set of control
///   ops of its past); its own author and intent are derived from its ID,
///   `UNDO_KEYS[id % 3]`. Control ops are never coverable and their key
///   never orders anything, so the derivation loses no case, and it lets a
///   control op share a key with primary ops, which an implementation that
///   covers control ops fails on.
///
/// **Histories without control ops are not counted here.** They are the
/// 1a bound above: without an `Undo` the intent key of an op is read by
/// nothing, so enumerating keys there would only repeat those histories.
/// They are still walked as prefixes, and compared there.
///
/// **Not reachable in this bound**, with two control ops: a `Revert` of a
/// `Revert`, a `Revert` of two targets, and two `Revert`s of one target.
/// Fixtures E14, E15, E18 and the random sweep of `text_differential.rs`
/// cover those.
///
/// **Enumeration** as in the 1a text walk: a depth-first walk over
/// delivery sequences, one new valid event per step, counted as a history
/// when the sequence is `causal_order` of its set. A primary op is not
/// tried as the last event of a history with no control op, since that
/// history would not be counted. The comparison (all three U9 outputs of
/// `ReferenceText`, `EgWalkerText::new()`,
/// `EgWalkerText::without_optimizations()` and the model, after every
/// event) runs on the replicas; the count tests run the same walk from the
/// model alone. Every layer and shard asserts its exact size and that every
/// coverage flag (`FLAG_NAMES`) occurs. Histories without a control op are
/// compared in full by the 1a walk, whose step also asserts empty
/// `undone()` and `control()`.
///
/// **Size** (2026-11-23): 72 and 10,872 histories of 2 and 3 events (72
/// and 16,416 delivery paths); 1,189,464 histories of 4 events with
/// 3,067,920 delivery paths, split into `SHARDS` = 16 tests by the index of
/// the 2-event prefix. In a debug build, counting from the model alone
/// takes 3–6 s per shard (60 s CPU for the 4-event level). The comparison
/// with the real replicas, debug build, 2026-11-23, on a 12-core machine
/// with the default 12 test threads: the 16 shards took 45 s wall time
/// together; each of the first 12 (running at once) took 27–30 s, each of
/// the last 4 took 16–17 s. If a shard exceeds 60 s, raise `SHARDS` (and
/// re-pin `SHARD_SIZES`).
mod text_undo {
    use super::{
        TEXT_EVENTS, TEXT_INSERTS, TEXT_SPLIT_DEPTH, Trusted, down_set, is_antichain,
        stays_canonical, text_ops, text_trace,
    };
    use deve_crdt::testkit::{UNDO_KEYS, UndoTextModel};
    use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, VisibleChar};
    use deve_crdt::{ControlState, UndoneOp};
    use deve_model::{Frontier, IntentKey, OpId, TextEvent, TextOp};
    use std::collections::BTreeSet;
    use std::time::Instant;

    /// Most control ops in a history.
    const CONTROL_OPS: usize = 2;
    /// Number of 4-event shards.
    const SHARDS: usize = 16;

    /// Number of coverage flags.
    const FLAGS: usize = 11;
    /// Coverage flags of a counted history.
    const FLAG_NAMES: [&str; FLAGS] = [
        "an Undo covering a delete (un-delete)",
        "two concurrent Undos of one key",
        "a Revert",
        "an op of the key concurrent with its Undo (coverage is the replay past)",
        "an Undo covering two concurrent ops (an intent in two branches)",
        "an edit after a control op (undo-aware positions)",
        "an Undo with an op of the same author and another intent in its past",
        "an Undo with an op of the same intent and another author in its past",
        "an Undo of the key of a control op in its past (control ops are not coverable)",
        "an insert between two characters of another insert that is undone",
        "an edit concurrent with a control op (prepare and effect versions differ)",
    ];

    /// The current delivery sequence.
    #[derive(Default)]
    struct Path {
        events: Vec<TextEvent>,
        /// Closure of each event, itself included, as a mask over positions.
        closure: Vec<u8>,
        ids: Vec<u64>,
        /// For an insert, the inserts owning its visible neighbours at
        /// `pos − 1` and `pos` of its parent version, when both exist and
        /// are the same insert; otherwise `None`.
        inside: Vec<Option<OpId>>,
        controls: usize,
    }

    /// The replicas of one node of the walk.
    #[derive(Clone)]
    struct Replicas {
        model: UndoTextModel,
        /// `None` when only counting.
        compared: Option<(ReferenceText, EgWalkerText, EgWalkerText, Trusted)>,
    }

    type Output = (Vec<VisibleChar>, Vec<UndoneOp>, Vec<ControlState>);

    fn output<R: TextReplica>(r: &R) -> Output {
        (r.visible(), r.undone(), r.control())
    }

    #[derive(Default, Debug)]
    struct Counts {
        /// Delivery paths with exactly the target length and a control op.
        orders: u64,
        /// Histories (event sets) with exactly the target length and a
        /// control op.
        histories: u64,
        flags: [u64; FLAGS],
    }

    #[derive(Clone, Copy)]
    struct Pass {
        target: usize,
        shard: Option<(usize, usize)>,
        compare: bool,
    }

    fn is_control(op: &TextOp) -> bool {
        matches!(op, TextOp::Undo { .. } | TextOp::Revert { .. })
    }

    fn key_of(e: &TextEvent) -> IntentKey {
        IntentKey {
            author: e.author,
            intent: e.intent,
        }
    }

    /// The ops of one new event at the version `down` (a mask), with
    /// `visible` its undo-aware visible characters.
    fn candidates(path: &Path, down: u8, visible: &[VisibleChar], last: bool) -> Vec<TextOp> {
        let in_down = |i: usize| down & (1 << i) != 0;
        let mut ops = Vec::new();
        // The last event of a history with no control op must be one.
        if !(last && path.controls == 0) {
            ops.extend(text_ops(
                u32::try_from(visible.len()).unwrap(),
                &TEXT_INSERTS,
            ));
        }
        if path.controls < CONTROL_OPS {
            for target in UNDO_KEYS {
                let covers = (0..path.events.len()).any(|i| {
                    in_down(i)
                        && !is_control(&path.events[i].op)
                        && key_of(&path.events[i]) == target
                });
                if covers {
                    ops.push(TextOp::Undo { target });
                }
            }
            let controls: Vec<OpId> = (0..path.events.len())
                .filter(|&i| in_down(i) && is_control(&path.events[i].op))
                .map(|i| path.events[i].id)
                .collect();
            for subset in 1u32..(1 << controls.len()) {
                let mut targets: Vec<OpId> = (0..controls.len())
                    .filter(|&j| subset & (1 << j) != 0)
                    .map(|j| controls[j])
                    .collect();
                targets.sort_unstable();
                ops.push(TextOp::Revert { targets });
            }
        }
        ops
    }

    /// The event with ID `id`: a primary op once per key, a control op
    /// with its derived key.
    fn events_for(op: &TextOp, id: u64, text_parents: &Frontier) -> Vec<TextEvent> {
        let event = |key: IntentKey| TextEvent {
            id: OpId::from_u64(id),
            author: key.author,
            intent: key.intent,
            text_parents: text_parents.clone(),
            auth_deps: Frontier::root(),
            op: op.clone(),
        };
        if is_control(op) {
            vec![event(UNDO_KEYS[usize::try_from(id % 3).unwrap()])]
        } else {
            UNDO_KEYS.into_iter().map(event).collect()
        }
    }

    /// For an insert, the insert owning both of its neighbours (see
    /// [`Path::inside`]).
    fn inside_of(op: &TextOp, visible: &[VisibleChar]) -> Option<OpId> {
        let TextOp::Insert { pos, .. } = op else {
            return None;
        };
        let p = usize::try_from(*pos).unwrap();
        let left = visible.get(p.checked_sub(1)?)?.id;
        let right = visible.get(p)?.id;
        (left.op == right.op).then_some(left.op)
    }

    /// Applies `event` to clones of `state`, comparing every replica's U9
    /// output with the reference when comparing. Panics with a trace on a
    /// rejection or a disagreement.
    fn step(state: &Replicas, path: &Path, event: &TextEvent) -> Replicas {
        let trace = || {
            let mut sequence = path.events.clone();
            sequence.push(event.clone());
            text_trace(&sequence)
        };
        let mut next = state.clone();
        if let Err(err) = next.model.apply(event) {
            panic!("the model rejected an in-bound event: {err}\n{}", trace());
        }
        if let Some((reference, optimized, plain, trusted)) = &mut next.compared {
            for (name, result) in [
                ("ReferenceText", reference.apply(event)),
                ("EgWalkerText::new()", optimized.apply(event)),
                ("EgWalkerText::without_optimizations()", plain.apply(event)),
            ] {
                if let Err(err) = result {
                    panic!("{name} rejected an in-bound event: {err}\n{}", trace());
                }
            }
            trusted.step(event, optimized, &trace);
            let want = output(reference);
            for (name, got) in [
                ("EgWalkerText::new()", output(optimized)),
                ("EgWalkerText::without_optimizations()", output(plain)),
                ("the generators' UndoTextModel", output(&next.model)),
            ] {
                assert!(
                    got == want,
                    "U9 disagreement after the last event of this delivery sequence:\n{}\
                     ReferenceText: {want:?}\n{name}: {got:?}",
                    trace()
                );
            }
        }
        next
    }

    /// Coverage flags of a complete history, as a bit set.
    fn flags(path: &Path) -> u16 {
        let n = path.events.len();
        let ev = &path.events;
        let past = |a: usize, b: usize| path.closure[b] & (1 << a) != 0; // a ≤ b
        let concurrent = |a: usize, b: usize| !past(a, b) && !past(b, a);
        let mut f = 0u16;
        for u in 0..n {
            let TextOp::Undo { target } = ev[u].op else {
                continue;
            };
            let covered: Vec<usize> = (0..n)
                .filter(|&o| past(o, u) && !is_control(&ev[o].op) && key_of(&ev[o]) == target)
                .collect();
            if covered
                .iter()
                .any(|&o| matches!(ev[o].op, TextOp::Delete { .. }))
            {
                f |= 1 << 0;
            }
            if (0..n).any(|v| {
                v != u
                    && concurrent(u, v)
                    && matches!(ev[v].op, TextOp::Undo { target: t } if t == target)
            }) {
                f |= 1 << 1;
            }
            if (0..n)
                .any(|o| concurrent(o, u) && !is_control(&ev[o].op) && key_of(&ev[o]) == target)
            {
                f |= 1 << 3;
            }
            if covered
                .iter()
                .any(|&a| covered.iter().any(|&b| concurrent(a, b)))
            {
                f |= 1 << 4;
            }
            for o in (0..n).filter(|&o| o != u && past(o, u)) {
                let k = key_of(&ev[o]);
                if is_control(&ev[o].op) {
                    if k == target {
                        f |= 1 << 8;
                    }
                } else if k.author == target.author && k.intent != target.intent {
                    f |= 1 << 6;
                } else if k.intent == target.intent && k.author != target.author {
                    f |= 1 << 7;
                }
            }
            for (i, inside) in path.inside.iter().enumerate() {
                if let Some(owner) = inside
                    && covered.iter().any(|&o| ev[o].id == *owner)
                    && !covered.contains(&i)
                {
                    f |= 1 << 9;
                }
            }
        }
        for i in 0..n {
            if matches!(ev[i].op, TextOp::Revert { .. }) {
                f |= 1 << 2;
            }
            if !is_control(&ev[i].op)
                && (0..n).any(|c| c != i && past(c, i) && is_control(&ev[c].op))
            {
                f |= 1 << 5;
            }
            if !is_control(&ev[i].op) && (0..n).any(|c| concurrent(c, i) && is_control(&ev[c].op)) {
                f |= 1 << 10;
            }
        }
        f
    }

    fn walk(
        pass: Pass,
        path: &mut Path,
        state: &Replicas,
        canonical: bool,
        split: &mut usize,
        counts: &mut Counts,
    ) {
        let k = path.events.len();
        if k == pass.target {
            if path.controls > 0 {
                counts.orders += 1;
                if canonical {
                    counts.histories += 1;
                    let f = flags(path);
                    for (b, n) in counts.flags.iter_mut().enumerate() {
                        *n += u64::from(f >> b & 1);
                    }
                }
            }
            return;
        }
        if k == TEXT_SPLIT_DEPTH {
            let index = *split;
            *split += 1;
            if let Some((shard, of)) = pass.shard
                && index % of != shard
            {
                return;
            }
        }
        for mask in 0u8..(1 << k) {
            if !is_antichain(&path.closure, mask) {
                continue;
            }
            let down = down_set(&path.closure, mask);
            let version: BTreeSet<OpId> = (0..k)
                .filter(|&i| down & (1 << i) != 0)
                .map(|i| path.events[i].id)
                .collect();
            let visible = state.model.visible_at(&version);
            let text_parents: Frontier = (0..k)
                .filter(|&i| mask & (1 << i) != 0)
                .map(|i| path.events[i].id)
                .collect();
            for op in candidates(path, down, &visible, k + 1 == pass.target) {
                let inside = inside_of(&op, &visible);
                for id in 1..=u64::try_from(TEXT_EVENTS).unwrap() {
                    if path.ids.contains(&id) {
                        continue;
                    }
                    for event in events_for(&op, id, &text_parents) {
                        let next = step(state, path, &event);
                        let child_canonical = canonical && stays_canonical(&path.ids, mask, id);
                        path.controls += usize::from(is_control(&event.op));
                        path.events.push(event);
                        path.closure.push(down | (1 << k));
                        path.ids.push(id);
                        path.inside.push(inside);
                        walk(pass, path, &next, child_canonical, split, counts);
                        let event = path.events.pop().unwrap();
                        path.closure.pop();
                        path.ids.pop();
                        path.inside.pop();
                        path.controls -= usize::from(is_control(&event.op));
                    }
                }
            }
        }
    }

    fn pass(pass: Pass) -> Counts {
        let mut counts = Counts::default();
        let mut split = 0;
        let state = Replicas {
            model: UndoTextModel::default(),
            compared: pass.compare.then(|| {
                (
                    ReferenceText::default(),
                    EgWalkerText::new(),
                    EgWalkerText::without_optimizations(),
                    Trusted::default(),
                )
            }),
        };
        walk(
            pass,
            &mut Path::default(),
            &state,
            true,
            &mut split,
            &mut counts,
        );
        counts
    }

    /// Pinned `(histories, delivery paths)` with a control op, for 2 and 3
    /// events (2026-11-23).
    const SIZES: [(u64, u64); 2] = [(72, 72), (10_872, 16_416)];
    /// The 4-event level, per shard (2026-11-23): 1,189,464 histories and
    /// 3,067,920 delivery paths in all.
    const SHARD_SIZES: [(u64, u64); SHARDS] = [
        (68_149, 182_554),
        (81_620, 205_882),
        (71_793, 186_554),
        (77_580, 206_908),
        (72_102, 183_578),
        (75_820, 198_348),
        (70_126, 179_966),
        (79_898, 202_772),
        (71_457, 180_988),
        (74_881, 197_556),
        (66_377, 176_988),
        (79_201, 196_530),
        (68_346, 179_964),
        (82_043, 205_090),
        (72_300, 183_576),
        (77_771, 200_666),
    ];

    fn up_to_3_events(compare: bool) {
        let started = Instant::now();
        let mut flags = [0u64; FLAGS];
        for target in 2..TEXT_EVENTS {
            let counts = pass(Pass {
                target,
                shard: None,
                compare,
            });
            eprintln!(
                "text undo, {target} events: {} histories, {} (history, order) pairs; flags {:?}",
                counts.histories, counts.orders, counts.flags
            );
            assert_eq!(
                (counts.histories, counts.orders),
                SIZES[target - 2],
                "the enumeration size changed"
            );
            for (total, n) in flags.iter_mut().zip(counts.flags) {
                *total += n;
            }
        }
        eprintln!("text undo, up to 3 events: {:?}", started.elapsed());
        flags_hit(&flags);
    }

    /// Asserts that every flag is set somewhere.
    fn flags_hit(flags: &[u64; FLAGS]) {
        for (name, n) in FLAG_NAMES.iter().zip(flags) {
            eprintln!("text undo: {n} histories with {name}");
            assert!(*n > 0, "the enumeration has no history with {name}");
        }
    }

    /// One shard of the 4-event level; every shard has every flag.
    fn shard(shard: usize, compare: bool) {
        let started = Instant::now();
        let counts = pass(Pass {
            target: TEXT_EVENTS,
            shard: Some((shard, SHARDS)),
            compare,
        });
        eprintln!(
            "text undo, 4 events, shard {shard} of {SHARDS}: {} histories, {} (history, order) \
             pairs, {:?}",
            counts.histories,
            counts.orders,
            started.elapsed(),
        );
        assert_eq!(
            (counts.histories, counts.orders),
            SHARD_SIZES[shard],
            "the enumeration size changed"
        );
        flags_hit(&counts.flags);
    }

    /// Counts and coverage of the bound up to 3 events, from the model
    /// alone.
    #[test]
    fn text_undo_enumeration_up_to_3_events() {
        up_to_3_events(false);
    }

    /// Every replica agrees after every event of every history up to 3
    /// events with a control op, in every delivery order.
    #[test]
    fn text_undo_every_history_up_to_3_events() {
        up_to_3_events(true);
    }

    /// Per shard of the 4-event level: a count test from the model alone,
    /// which runs now, and the comparison of every replica. At
    /// integration the comparison asserts the same counts, so the count
    /// tests may then be dropped.
    macro_rules! shards {
        ($($n:literal: $count:ident, $compare:ident;)*) => {$(
            #[test]
            fn $count() {
                shard($n, false);
            }

            #[test]
            fn $compare() {
                shard($n, true);
            }
        )*};
    }

    shards! {
        0: text_undo_enumeration_4_events_shard_0, text_undo_every_4_event_history_shard_0;
        1: text_undo_enumeration_4_events_shard_1, text_undo_every_4_event_history_shard_1;
        2: text_undo_enumeration_4_events_shard_2, text_undo_every_4_event_history_shard_2;
        3: text_undo_enumeration_4_events_shard_3, text_undo_every_4_event_history_shard_3;
        4: text_undo_enumeration_4_events_shard_4, text_undo_every_4_event_history_shard_4;
        5: text_undo_enumeration_4_events_shard_5, text_undo_every_4_event_history_shard_5;
        6: text_undo_enumeration_4_events_shard_6, text_undo_every_4_event_history_shard_6;
        7: text_undo_enumeration_4_events_shard_7, text_undo_every_4_event_history_shard_7;
        8: text_undo_enumeration_4_events_shard_8, text_undo_every_4_event_history_shard_8;
        9: text_undo_enumeration_4_events_shard_9, text_undo_every_4_event_history_shard_9;
        10: text_undo_enumeration_4_events_shard_10, text_undo_every_4_event_history_shard_10;
        11: text_undo_enumeration_4_events_shard_11, text_undo_every_4_event_history_shard_11;
        12: text_undo_enumeration_4_events_shard_12, text_undo_every_4_event_history_shard_12;
        13: text_undo_enumeration_4_events_shard_13, text_undo_every_4_event_history_shard_13;
        14: text_undo_enumeration_4_events_shard_14, text_undo_every_4_event_history_shard_14;
        15: text_undo_enumeration_4_events_shard_15, text_undo_every_4_event_history_shard_15;
    }
}

// ===========================================================================
// Tree (owned by U3, `docs/work/1b-b3.md`)
// ===========================================================================

use deve_crdt::{ControlState, UndoneOp};
use deve_model::IntentKey;

type Tree = BTreeMap<NodeId, TreeEntry>;

/// One bound of the tree enumeration (see the module docs).
#[derive(Clone, Copy, Debug)]
struct TreeBound {
    /// Most events in a history.
    events: usize,
    /// Most moves (creating or not).
    moves: usize,
    /// Most control ops.
    controls: usize,
    /// Most `New` moves, so most nodes.
    nodes: usize,
    /// Whether a move's intent key ranges over [`TREE_KEYS`]. Without
    /// control ops keys are never read, so the move-only bound fixes them
    /// (author 1, intent = op ID) instead.
    keyed: bool,
}

/// The 1a bound, migrated to V4: up to 4 moves over 3 nodes.
const MOVE_BOUND: TreeBound = TreeBound {
    events: 4,
    moves: 4,
    controls: 0,
    nodes: 3,
    keyed: false,
};

/// The gate's undo bound: up to 4 events, at most 3 moves and at most 2
/// control ops, over 3 nodes. U11's bound with one event fewer (see the
/// module docs).
const UNDO_BOUND: TreeBound = TreeBound {
    events: 4,
    moves: 3,
    controls: 2,
    nodes: 3,
    keyed: true,
};

/// U11's tree bound: up to 3 moves plus 2 control ops over 3 nodes. Run
/// only on demand, in a release build (see the module docs).
const U11_BOUND: TreeBound = TreeBound {
    events: 5,
    moves: 3,
    controls: 2,
    nodes: 3,
    keyed: true,
};

/// Shards of [`U11_BOUND`], one thread each.
const U11_SHARDS: usize = 12;

/// Intent keys `(author, intent)` of U11: `(A, 0)`, `(A, 1)`, `(B, 0)`;
/// the author is part of the key.
const TREE_KEYS: [(u64, u64); 3] = [(1, 0), (1, 1), (2, 0)];

/// Number of shards per bound.
const TREE_SHARDS: usize = 3;

fn at(parent: NodeId, name: &str) -> TreeEntry {
    TreeEntry {
        parent,
        name: name.to_owned(),
    }
}

/// The U9 output of a tree replica.
#[derive(Clone, PartialEq, Eq, Debug)]
struct TreeOutput {
    nodes: Tree,
    undone: Vec<UndoneOp>,
    control: Vec<ControlState>,
}

fn tree_output(replica: &MoveTree) -> TreeOutput {
    TreeOutput {
        nodes: replica.nodes(),
        undone: replica.undone(),
        control: replica.control(),
    }
}

/// `(child, new_parent, name)` of a move; a creating move's node is its own
/// `OpId`. `None` for a control op.
fn move_parts(e: &TreeEvent) -> Option<(NodeId, NodeId, &str)> {
    match &e.op {
        TreeOp::Move(m) => {
            let child = match m.child {
                NodeRef::Existing(id) => id,
                NodeRef::New(_) => NodeId(e.id.0),
            };
            Some((child, m.new_parent, m.name.as_str()))
        }
        TreeOp::Undo { .. } | TreeOp::Revert { .. } => None,
    }
}

fn creates(e: &TreeEvent) -> bool {
    matches!(&e.op, TreeOp::Move(m) if matches!(m.child, NodeRef::New(_)))
}

/// The oracle: the definitional tree output of `events`
/// (`docs/work/1b-undo.md` §2, §4; `1a-semantics.md` §3), and the moves
/// that `do_op` skips in it.
///
/// Copied from U3's `tests/tree_moveop.rs` rather than imported, so that
/// this file stands on its own. Replay pasts are explicit closure sets; a
/// control op is effective iff no effective `Revert` lists it, decided in
/// reverse topological order; a move is undone iff an effective `Undo`
/// covers it; the moves that are not undone are taken in increasing
/// `(lamport, id)`, with Lamport numbers on the full tree DAG, and each
/// goes through `do_op`: skipped if `child == new_parent` or `child` is an
/// ancestor of `new_parent`, otherwise `child ↦ (new_parent, name)`.
fn definitional(events: &[TreeEvent]) -> (TreeOutput, Vec<&TreeEvent>) {
    let order = causal_order(events).expect("oracle input is a valid event set");
    let mut past: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    let mut lamport: BTreeMap<OpId, u64> = BTreeMap::new();
    for e in &order {
        let mut closure = BTreeSet::new();
        for p in e.parents.iter() {
            closure.insert(*p);
            closure.extend(past[p].iter().copied());
        }
        past.insert(e.id, closure);
        let l = 1 + e.parents.iter().map(|p| lamport[p]).max().unwrap_or(0);
        lamport.insert(e.id, l);
    }
    let key = |e: &TreeEvent| IntentKey {
        author: e.author,
        intent: e.intent,
    };
    let mut covers: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    for u in &order {
        if let TreeOp::Undo { target } = &u.op {
            let set = order
                .iter()
                .filter(|o| move_parts(o).is_some() && key(o) == *target)
                .filter(|o| past[&u.id].contains(&o.id))
                .map(|o| o.id)
                .collect();
            covers.insert(u.id, set);
        }
    }
    let mut effective: BTreeMap<OpId, bool> = BTreeMap::new();
    for c in order.iter().rev() {
        if move_parts(c).is_none() {
            let cancelled = order.iter().any(|r| match &r.op {
                TreeOp::Revert { targets } => targets.contains(&c.id) && effective[&r.id],
                _ => false,
            });
            effective.insert(c.id, !cancelled);
        }
    }
    let mut undone: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
    for (&u, set) in &covers {
        if effective[&u] {
            for &o in set {
                undone.entry(o).or_default().push(u);
            }
        }
    }
    let mut reach: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    for c in &order {
        match &c.op {
            TreeOp::Undo { .. } => {
                reach.insert(c.id, covers[&c.id].clone());
            }
            TreeOp::Revert { targets } => {
                let set = targets.iter().flat_map(|t| reach[t].clone()).collect();
                reach.insert(c.id, set);
            }
            TreeOp::Move(_) => {}
        }
    }
    let mut moves: Vec<&TreeEvent> = order
        .iter()
        .copied()
        .filter(|e| move_parts(e).is_some() && !undone.contains_key(&e.id))
        .collect();
    moves.sort_by_key(|e| (lamport[&e.id], e.id));
    let mut tree = Tree::new();
    let mut skipped = Vec::new();
    for e in moves {
        let (child, new_parent, name) = move_parts(e).unwrap();
        if walks_up_to(&tree, new_parent, child) {
            skipped.push(e);
        } else {
            tree.insert(child, at(new_parent, name));
        }
    }
    let mut controls: Vec<&TreeEvent> = order
        .iter()
        .copied()
        .filter(|e| move_parts(e).is_none())
        .collect();
    controls.sort_by_key(|e| e.id);
    let out = TreeOutput {
        nodes: tree,
        undone: undone
            .into_iter()
            .map(|(op, mut covered_by)| {
                covered_by.sort_unstable();
                UndoneOp { op, covered_by }
            })
            .collect(),
        control: controls
            .into_iter()
            .map(|c| ControlState {
                id: c.id,
                author: c.author,
                effective_on: if effective[&c.id] {
                    reach[&c.id].iter().copied().collect()
                } else {
                    Vec::new()
                },
            })
            .collect(),
    };
    (out, skipped)
}

/// Whether walking up from `from` (inclusive) reaches `target`.
fn walks_up_to(tree: &Tree, from: NodeId, target: NodeId) -> bool {
    let mut seen = BTreeSet::new();
    let mut cur = from;
    loop {
        if cur == target {
            return true;
        }
        assert!(seen.insert(cur), "oracle tree has a cycle");
        match tree.get(&cur) {
            Some(entry) => cur = entry.parent,
            None => return false,
        }
    }
}

/// A history in `causal_order`, with closures as position masks.
#[derive(Default)]
struct TreeSet {
    events: Vec<TreeEvent>,
    closure: Vec<u8>,
    ids: Vec<u64>,
}

/// Every event of the bound with ID `id` and parents `mask` (an antichain
/// of `s`) that may follow `s`: the alphabet of the module docs.
fn tree_candidates(s: &TreeSet, mask: u8, id: u64, bound: TreeBound) -> Vec<TreeEvent> {
    let down = down_set(&s.closure, mask);
    let parents: Frontier = (0..s.events.len())
        .filter(|&i| mask & (1 << i) != 0)
        .map(|i| s.events[i].id)
        .collect();
    let in_down: Vec<&TreeEvent> = (0..s.events.len())
        .filter(|&i| down & (1 << i) != 0)
        .map(|i| &s.events[i])
        .collect();
    let moves = s.events.iter().filter(|e| move_parts(e).is_some()).count();
    let news = s.events.iter().filter(|e| creates(e)).count();
    let controls = s.events.len() - moves;
    let created: Vec<NodeId> = in_down
        .iter()
        .filter(|e| creates(e))
        .map(|e| NodeId(e.id.0))
        .collect();
    let mut places = vec![NodeId::ROOT, NodeId::TRASH];
    places.extend(&created);
    let event = |(author, intent): (u64, u64), op: TreeOp| TreeEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(author),
        intent: IntentId::from_u64(intent),
        parents: parents.clone(),
        op,
    };
    let mv = |child: NodeRef, new_parent: NodeId| {
        TreeOp::Move(TreeMove {
            child,
            new_parent,
            name: format!("m{id}"),
        })
    };

    let mut out = Vec::new();
    if moves < bound.moves {
        let keys: Vec<(u64, u64)> = if bound.keyed {
            TREE_KEYS.to_vec()
        } else {
            vec![(1, id)]
        };
        for &k in &keys {
            if news < bound.nodes {
                for &p in &places {
                    out.push(event(
                        k,
                        mv(NodeRef::New(deve_crdt::testkit::derived_kind(id)), p),
                    ));
                }
            }
            for &c in &created {
                for &p in &places {
                    out.push(event(k, mv(NodeRef::Existing(c), p)));
                }
            }
        }
    }
    if controls < bound.controls {
        // A control op's own key never matters except that it must not be
        // covered; derive it from the ID (it varies over the assignments).
        let own = TREE_KEYS[usize::try_from(id).unwrap() % TREE_KEYS.len()];
        for (author, intent) in TREE_KEYS {
            let target = IntentKey {
                author: ActorId::from_u64(author),
                intent: IntentId::from_u64(intent),
            };
            let covers = in_down.iter().any(|e| {
                move_parts(e).is_some() && e.author == target.author && e.intent == target.intent
            });
            if covers {
                out.push(event(own, TreeOp::Undo { target }));
            }
        }
        let mut ctl: Vec<OpId> = in_down
            .iter()
            .filter(|e| move_parts(e).is_none())
            .map(|e| e.id)
            .collect();
        ctl.sort_unstable();
        for subset in 1u32..(1 << ctl.len()) {
            let targets = (0..ctl.len())
                .filter(|&i| subset & (1 << i) != 0)
                .map(|i| ctl[i])
                .collect();
            out.push(event(own, TreeOp::Revert { targets }));
        }
    }
    out
}

#[derive(Default, Debug)]
struct TreeCounts {
    /// Histories by number of events (index 0 unused); every size below
    /// the bound's last is counted in shard 0 only.
    histories: Vec<u64>,
    /// (history, order) pairs of the histories one event below the bound.
    orders_below: u64,
    /// Histories at the bound, and their (history, order) pairs.
    histories_top: u64,
    orders_top: u64,
    /// `apply` calls in the lattices, and on histories at the bound.
    lattice_applies: u64,
    applies_top: u64,
    /// Every 64th history at the bound, and how many of those have each
    /// feature of [`TREE_FEATURES`].
    sampled: u64,
    features: [u64; TREE_FEATURES.len()],
}

/// Features counted on the sampled histories.
const TREE_FEATURES: [&str; 8] = [
    "a skipped move",
    "a skipped cycle",
    "a move to TRASH",
    "two concurrent events",
    "an undone move",
    "a cancelled control op",
    "a Revert",
    "a node whose creation is undone",
];

/// The features of one history (see [`TREE_FEATURES`]). The move-only
/// features come from `testkit::tree_stats` where it applies (no control
/// op), and from the oracle otherwise.
fn tree_features(h: &[TreeEvent]) -> [bool; TREE_FEATURES.len()] {
    let (out, skipped) = definitional(h);
    let has_control = h.iter().any(|e| move_parts(e).is_none());
    let (skip, cycle, trash, concurrent) = if has_control {
        let lamport = {
            let mut l: BTreeMap<OpId, u64> = BTreeMap::new();
            for e in causal_order(h).unwrap() {
                let v = 1 + e.parents.iter().map(|p| l[p]).max().unwrap_or(0);
                l.insert(e.id, v);
            }
            l
        };
        let mut levels = BTreeMap::<u64, usize>::new();
        for v in lamport.values() {
            *levels.entry(*v).or_default() += 1;
        }
        (
            !skipped.is_empty(),
            skipped.iter().any(|e| {
                let (c, p, _) = move_parts(e).unwrap();
                c != p
            }),
            h.iter()
                .any(|e| move_parts(e).is_some_and(|(_, p, _)| p == NodeId::TRASH)),
            levels.values().any(|&n| n > 1),
        )
    } else {
        let s = tree_stats(h);
        (
            s.skipped > 0,
            s.cycle_skips > 0,
            s.trash_moves > 0,
            s.concurrent > 0,
        )
    };
    let undone: BTreeSet<OpId> = out.undone.iter().map(|u| u.op).collect();
    [
        skip,
        cycle,
        trash,
        concurrent,
        !undone.is_empty(),
        out.control.iter().any(|c| c.effective_on.is_empty()),
        h.iter().any(|e| matches!(e.op, TreeOp::Revert { .. })),
        h.iter().any(|e| creates(e) && undone.contains(&e.id)),
    ]
}

fn tree_trace(events: &[&TreeEvent]) -> String {
    let mut out = String::new();
    for (step, e) in events.iter().enumerate() {
        let parents: Vec<u64> = e.parents.iter().map(|p| rank(&p.0)).collect();
        let _ = writeln!(
            out,
            "  id {} (causal position {step}), parents {parents:?}, author {:?}, intent {:?}: {:?}",
            rank(&e.id.0),
            e.author,
            e.intent,
            e.op
        );
    }
    out
}

/// `causal_order` of a small set given by position closures and IDs, as
/// positions.
fn small_causal_order(closure: &[u8], ids: &[u64]) -> Vec<usize> {
    let n = ids.len();
    let mut placed = 0u8;
    let mut order = Vec::with_capacity(n);
    for _ in 0..n {
        let pick = (0..n)
            .filter(|&i| placed & (1 << i) == 0 && closure[i] & !(1 << i) & !placed == 0)
            .min_by_key(|&i| ids[i])
            .expect("closures are acyclic");
        placed |= 1 << pick;
        order.push(pick);
    }
    order
}

/// Applies `x` to a copy of `state` and compares the output with `want`.
///
/// P2c-0 (`docs/work/2-p2c.md`, group A, "exhaustive"): the trusted entry
/// `apply_admitted`, on another copy with the reference replay past of
/// `all`, must give a `MoveTree` equal to `apply`'s (the derived equality
/// covers the whole state), without a judgment or a past walk. Every state
/// of the lattice is reached this way, so by induction a replica built by
/// the entry alone along any delivery order equals `apply`'s.
fn tree_apply(state: &MoveTree, x: &TreeEvent, want: &TreeOutput, all: &[&TreeEvent]) -> MoveTree {
    let mut trusted = state.clone();
    let before = trusted.replay_counters();
    let mut past = RefPast::of_tree(all.iter().copied());
    let kept: Vec<TreeEvent> = all
        .iter()
        .filter(|e| e.id != x.id)
        .map(|&e| e.clone())
        .collect();
    let questions = tree_questions(&kept, x);
    trusted.apply_admitted(x, &mut past).unwrap_or_else(|err| {
        panic!(
            "the trusted entry refused an in-bound event: {err}
{}",
            tree_trace(all)
        )
    });
    let after = trusted.replay_counters();
    assert!(
        asked_since(&past, 0) == questions
            && after.past_questions - before.past_questions == questions.len() as u64,
        "the trusted entry asked {:?} ({} counted), expected {questions:?}, id {} last:
{}",
        asked_since(&past, 0),
        after.past_questions - before.past_questions,
        rank(&x.id.0),
        tree_trace(all),
    );
    let mut state = state.clone();
    state
        .apply(x)
        .unwrap_or_else(|err| panic!("MoveTree rejected an in-bound event: {err}"));
    assert!(
        trusted == state
            && trusted.replayed_entries() == state.replayed_entries()
            && after.judgments == before.judgments
            && after.past_walk_steps.total() == before.past_walk_steps.total(),
        "the trusted entry disagrees with apply on this history, with id {} delivered last:
{}",
        rank(&x.id.0),
        tree_trace(all),
    );
    let got = tree_output(&state);
    if got != *want {
        panic!(
            "tree disagreement on this history, with id {} delivered last:\n{}\
             MoveTree: {got:?}\noracle: {want:?}",
            rank(&x.id.0),
            tree_trace(all),
        );
    }
    state
}

/// `TreeLoad` over a whole history gives the state of `apply` and places
/// each move once.
fn tree_load(all: &[&TreeEvent], want: &MoveTree) {
    let mut past = RefPast::of_tree(all.iter().copied());
    let mut load = TreeLoad::default();
    for e in all {
        load.apply_admitted(e, &mut past).unwrap();
    }
    let got = load.finish().unwrap();
    let moves = all.iter().filter(|e| matches!(e.op, TreeOp::Move(_)));
    assert!(
        got == *want && got.replayed_entries() == moves.count() as u64,
        "the load disagrees with apply on this history:\n{}",
        tree_trace(all),
    );
}

/// Checks one history `s` one event below the bound in every delivery
/// order (its down-set lattice), then every history `s + x` at the bound
/// with `x` maximal, each also through one `TreeLoad`.
fn tree_check(s: &TreeSet, bound: TreeBound, counts: &mut TreeCounts) {
    let n = s.events.len();
    let full = (1u8 << n) - 1;
    // `states[d]`: the distinct replica states over every delivery order of
    // the down-set `d`; `orders[d]`: the number of those orders.
    let mut states: Vec<Vec<MoveTree>> = vec![Vec::new(); 1 << n];
    let mut orders = vec![0u64; 1 << n];
    states[0].push(MoveTree::default());
    orders[0] = 1;
    let mut by_size: Vec<u8> = (0..=full).collect();
    by_size.sort_by_key(|m| m.count_ones());
    for &d in &by_size {
        if orders[usize::from(d)] == 0 {
            continue; // not a down-set
        }
        for x in 0..n {
            if d & (1 << x) != 0 || s.closure[x] & !(1 << x) & !d != 0 {
                continue;
            }
            let nd = d | (1 << x);
            orders[usize::from(nd)] += orders[usize::from(d)];
            let subset: Vec<TreeEvent> = (0..n)
                .filter(|&i| nd & (1 << i) != 0)
                .map(|i| s.events[i].clone())
                .collect();
            let want = definitional(&subset).0;
            let all: Vec<&TreeEvent> = subset.iter().collect();
            for state in states[usize::from(d)].clone() {
                let state = tree_apply(&state, &s.events[x], &want, &all);
                counts.lattice_applies += 1;
                if !states[usize::from(nd)].contains(&state) {
                    states[usize::from(nd)].push(state);
                }
            }
        }
    }
    counts.orders_below += orders[usize::from(full)];

    let finals = &states[usize::from(full)];
    let id = (1..=u64::try_from(bound.events).unwrap())
        .find(|v| !s.ids.contains(v))
        .expect("one ID is free");
    let mut ids = s.ids.clone();
    ids.push(id);
    for mask in 0u8..(1 << n) {
        if !is_antichain(&s.closure, mask) {
            continue;
        }
        let mut closure = s.closure.clone();
        closure.push(down_set(&s.closure, mask) | (1 << n));
        let order = small_causal_order(&closure, &ids);
        for x in tree_candidates(s, mask, id, bound) {
            let mut h: Vec<TreeEvent> = s.events.clone();
            h.push(x);
            let want = definitional(&h).0;
            let sorted: Vec<&TreeEvent> = order.iter().map(|&i| &h[i]).collect();
            let mut whole = None;
            for state in finals {
                whole = Some(tree_apply(state, &h[n], &want, &sorted));
                counts.applies_top += 1;
            }
            counts.orders_top += orders[usize::from(full)];
            // Count `h` once: at the `x` that is last in its causal order.
            if order.last() == Some(&n) {
                counts.histories_top += 1;
                tree_load(&sorted, &whole.expect("one state at least"));
                if counts.histories_top.is_multiple_of(64) {
                    counts.sampled += 1;
                    for (c, hit) in counts.features.iter_mut().zip(tree_features(&h)) {
                        *c += u64::from(hit);
                    }
                }
            }
        }
    }
}

/// Enumerates every history below the bound in `causal_order` (each set
/// once) and checks those one event below it whose index is `shard`
/// modulo `of`.
fn tree_walk(
    s: &mut TreeSet,
    bound: TreeBound,
    (shard, of): (usize, usize),
    index: &mut usize,
    counts: &mut TreeCounts,
) {
    let k = s.events.len();
    if k == bound.events - 1 {
        if *index % of == shard {
            counts.histories[k] += 1;
            tree_check(s, bound, counts);
        }
        *index += 1;
        return;
    }
    if shard == 0 && k > 0 {
        counts.histories[k] += 1;
    }
    for mask in 0u8..(1 << k) {
        if !is_antichain(&s.closure, mask) {
            continue;
        }
        let down = down_set(&s.closure, mask);
        for id in 1..=u64::try_from(bound.events).unwrap() {
            if s.ids.contains(&id) || !stays_canonical(&s.ids, mask, id) {
                continue;
            }
            for x in tree_candidates(s, mask, id, bound) {
                s.events.push(x);
                s.closure.push(down | (1 << k));
                s.ids.push(id);
                tree_walk(s, bound, (shard, of), index, counts);
                s.events.pop();
                s.closure.pop();
                s.ids.pop();
            }
        }
    }
}

/// Runs one shard of `bound` and returns its counts: histories of each
/// size below the top (shard 0 has every smaller size, every shard its
/// own histories one below the top), their delivery orders one below the
/// top, then histories at the top and their delivery orders. These count
/// the semantic objects, not `apply` calls (which depend on how many
/// replica states compare equal).
fn tree_shard(bound: TreeBound, shard: usize) -> Vec<u64> {
    tree_shard_of(bound, shard, TREE_SHARDS)
}

fn tree_shard_of(bound: TreeBound, shard: usize, of: usize) -> Vec<u64> {
    let started = Instant::now();
    let mut counts = TreeCounts {
        histories: vec![0; bound.events],
        ..TreeCounts::default()
    };
    let mut index = 0;
    tree_walk(
        &mut TreeSet::default(),
        bound,
        (shard, of),
        &mut index,
        &mut counts,
    );
    eprintln!(
        "tree {bound:?}, shard {shard} of {of}: {counts:?}, {:?}",
        started.elapsed()
    );
    // Without control ops only the first four features can occur.
    let required = if bound.controls > 0 {
        TREE_FEATURES.len()
    } else {
        4
    };
    for (name, &n) in TREE_FEATURES.iter().zip(&counts.features).take(required) {
        assert!(n > 0, "no sampled history has {name}");
    }
    let mut sizes = counts.histories[1..].to_vec();
    sizes.extend([counts.orders_below, counts.histories_top, counts.orders_top]);
    sizes
}

/// Pinned sizes per shard of [`MOVE_BOUND`], so that a silently shrinking
/// enumeration fails: histories of 1, 2 and 3 moves, orders of the 3-move
/// ones, 4-move histories and their orders (see [`tree_shard`]). Totals:
/// 8, 168, 4,640, 7,392, 99,360 and 249,984.
const MOVE_SHARD_SIZES: [[u64; 6]; TREE_SHARDS] = [
    [8, 168, 1_547, 2_466, 33_128, 83_532],
    [0, 0, 1_547, 2_466, 33_140, 83_568],
    [0, 0, 1_546, 2_460, 33_092, 82_884],
];

/// Pinned sizes per shard of [`UNDO_BOUND`]: histories of 1, 2 and 3
/// events, orders of the 3-event ones, 4-event histories and their orders.
/// Totals: 24, 1,584, 136,728, 216,144, 1,162,104 and 2,870,784.
const UNDO_SHARD_SIZES: [[u64; 6]; TREE_SHARDS] = [
    [24, 1_584, 45_576, 72_148, 396_271, 968_316],
    [0, 0, 45_576, 72_076, 383_293, 960_708],
    [0, 0, 45_576, 71_920, 382_540, 941_760],
];

/// Pinned sizes per shard of [`U11_BOUND`]: histories of 1 to 4 events,
/// orders of the 4-event ones, 5-event histories and their orders. Totals:
/// 30, 2,640, 341,820, 5,810,520, 14,353,920, 61,027,680 and 267,336,000.
const U11_SHARD_SIZES: [[u64; 7]; U11_SHARDS] = [
    [
        30, 2_640, 341_820, 484_210, 1_205_249, 5_307_478, 22_811_400,
    ],
    [0, 0, 0, 484_210, 1_198_416, 4_927_601, 22_310_520],
    [0, 0, 0, 484_210, 1_198_448, 5_251_679, 22_255_238],
    [0, 0, 0, 484_210, 1_196_785, 4_997_167, 22_312_833],
    [0, 0, 0, 484_210, 1_195_218, 5_099_102, 22_188_614],
    [0, 0, 0, 484_210, 1_184_166, 4_881_778, 21_590_389],
    [0, 0, 0, 484_210, 1_205_140, 5_296_805, 22_849_652],
    [0, 0, 0, 484_210, 1_197_964, 4_999_196, 22_670_240],
    [0, 0, 0, 484_210, 1_198_939, 5_272_216, 22_404_432],
    [0, 0, 0, 484_210, 1_197_072, 4_956_639, 21_987_779],
    [0, 0, 0, 484_210, 1_193_916, 5_124_058, 22_211_718],
    [0, 0, 0, 484_210, 1_182_607, 4_913_961, 21_743_185],
];

#[test]
fn tree_every_history_up_to_4_moves_shard_0() {
    assert_eq!(tree_shard(MOVE_BOUND, 0), MOVE_SHARD_SIZES[0]);
}

#[test]
fn tree_every_history_up_to_4_moves_shard_1() {
    assert_eq!(tree_shard(MOVE_BOUND, 1), MOVE_SHARD_SIZES[1]);
}

#[test]
fn tree_every_history_up_to_4_moves_shard_2() {
    assert_eq!(tree_shard(MOVE_BOUND, 2), MOVE_SHARD_SIZES[2]);
}

#[test]
fn tree_undo_every_history_up_to_4_events_shard_0() {
    assert_eq!(tree_shard(UNDO_BOUND, 0), UNDO_SHARD_SIZES[0]);
}

#[test]
fn tree_undo_every_history_up_to_4_events_shard_1() {
    assert_eq!(tree_shard(UNDO_BOUND, 1), UNDO_SHARD_SIZES[1]);
}

#[test]
fn tree_undo_every_history_up_to_4_events_shard_2() {
    assert_eq!(tree_shard(UNDO_BOUND, 2), UNDO_SHARD_SIZES[2]);
}

/// U11's full tree bound, on demand:
/// `cargo test --release --locked -p deve-crdt --test exhaustive -- --ignored`.
/// Far longer in debug (see the module docs).
///
/// Run on 2026-11-23 at `64e2d0eaf` plus the B3 U3 review fixes (a replay
/// counter in `MoveTree`, no change to the replayed semantics), in a
/// release build on a 12-thread machine: passed, 109.27 s test wall time
/// (2:02 with the build). The test asserts [`U11_SHARD_SIZES`] exactly, so
/// the counts of that run are its totals: 30, 2,640, 341,820 and 5,810,520
/// histories of 1 to 4 events (14,353,920 delivery orders of the 4-event
/// ones), and 61,027,680 histories of 5 events with 267,336,000 delivery
/// orders. Each prefix of each order is compared with the definitional
/// oracle in all three U9 outputs.
#[test]
#[ignore = "U11's full tree bound: minutes in release, far longer in debug"]
fn tree_undo_every_history_of_u11_bound() {
    let sizes: Vec<Vec<u64>> = std::thread::scope(|scope| {
        let shards: Vec<_> = (0..U11_SHARDS)
            .map(|s| scope.spawn(move || tree_shard_of(U11_BOUND, s, U11_SHARDS)))
            .collect();
        shards.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(sizes, U11_SHARD_SIZES.map(Vec::from));
}
