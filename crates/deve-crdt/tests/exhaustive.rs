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
//! event in every order". A path counts as a history when its sequence is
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
//! unreachable: a move under a never-created node, two concurrent first
//! moves of one label (two creations of one node), and a node leaving
//! `nodes()` when a lower-timestamp move arrives late (in a move-only V4
//! history no move with a lower timestamp than a node's creation can name
//! it; a node now leaves only by undo, which [`UNDO_BOUND`] covers). A
//! three-way cycle now needs 6 events (3 creations and 3 concurrent
//! moves) and is outside the bound; `tests/tree_moveop.rs` checks it in
//! every order, and its proptest reaches longer cycles.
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
//! build; it passed on 2026-11-23 in 125 s wall time on 12 threads: 30,
//! 2,640, 341,820 and 5,810,520 histories of 1 to 4 events (14,353,920
//! orders of the 4-event ones), and 61,027,680 5-event histories with
//! 267,336,000 delivery orders.
//!
//! **Mutants**, checked in a scratch copy of `src/tree/moveop.rs` on
//! 2026-11-23:
//!
//! - moves ordered by op ID alone, ignoring Lamport numbers, fails the
//!   [`MOVE_BOUND`] shards;
//! - move timestamps from heights on the DAG with control ops contracted
//!   (U14's Lamport row) fails the [`UNDO_BOUND`] shards, first at
//!   `c → U(c) → m` and `c → n`, where `m` must replay last.

use deve_crdt::causal_order;
use deve_crdt::testkit::tree_stats;
use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, VisibleChar, to_string};
use deve_crdt::tree::{MoveTree, TreeEntry, TreeReplica};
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

/// The three replicas compared at every node.
#[derive(Clone)]
struct TextReplicas {
    reference: ReferenceText,
    optimized: EgWalkerText,
    plain: EgWalkerText,
}

impl TextReplicas {
    fn new() -> Self {
        Self {
            reference: ReferenceText::default(),
            optimized: EgWalkerText::new(),
            plain: EgWalkerText::without_optimizations(),
        }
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

/// Applies `event` to clones of `state` and compares the three replicas.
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
                NodeRef::New => NodeId(e.id.0),
            };
            Some((child, m.new_parent, m.name.as_str()))
        }
        TreeOp::Undo { .. } | TreeOp::Revert { .. } => None,
    }
}

fn creates(e: &TreeEvent) -> bool {
    matches!(&e.op, TreeOp::Move(m) if m.child == NodeRef::New)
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
                    out.push(event(k, mv(NodeRef::New, p)));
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
fn tree_apply(state: &MoveTree, x: &TreeEvent, want: &TreeOutput, all: &[&TreeEvent]) -> MoveTree {
    let mut state = state.clone();
    state
        .apply(x)
        .unwrap_or_else(|err| panic!("MoveTree rejected an in-bound event: {err}"));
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

/// Checks one history `s` one event below the bound in every delivery
/// order (its down-set lattice), then every history `s + x` at the bound
/// with `x` maximal.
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
            for state in finals {
                tree_apply(state, &h[n], &want, &sorted);
                counts.applies_top += 1;
            }
            counts.orders_top += orders[usize::from(full)];
            // Count `h` once: at the `x` that is last in its causal order.
            if order.last() == Some(&n) {
                counts.histories_top += 1;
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
/// About 2 minutes on 12 threads in a release build (2026-11-23); far
/// longer in debug (see the module docs).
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
