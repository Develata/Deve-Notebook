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
//! **Bound.** Every history of at most [`TREE_EVENTS`] = 4 moves, each
//! moving one of 3 nodes under `ROOT`, `TRASH` or one of the 3 nodes (15
//! moves, self-moves included), with parents an antichain of earlier events
//! (non-antichain frontiers name the same versions and are not enumerated),
//! op IDs taking the values `1..=4` in every assignment, and names `m<id>`.
//!
//! **Checks.** For every 3-move history `S` (all of them, under every
//! naming of nodes): its down-set lattice in every delivery order, comparing
//! `MoveTree::nodes()` with [`sorted_replay`] after every event. Every
//! smaller history is a down-set of some `S`. Then every 4-move history
//! `H = S + x` with `x` maximal in `H`: apply `x` to every distinct final
//! state of `S` and compare with `sorted_replay(H)`. Every delivery order
//! of `H` ends with a maximal event `x` after an order of `H − x`, so this
//! covers every order of `H`.
//!
//! **Why merging states is sound.** In the lattice, states reached by
//! different orders of one down-set are merged when they are equal.
//! `MoveTree: PartialEq` compares the whole state (tree, log and Lamport
//! map, all ordered collections), and `apply` is a deterministic function
//! of that state and the event, so equal states have equal futures.
//! Unequal states are all kept.
//!
//! **Deduplication of 4-move histories.** Only histories whose nodes are
//! named in order of first appearance are checked: scan `causal_order(H)`,
//! each move's child and then its new parent; the first node seen must be
//! node 1, the next new one node 2, then node 3. Every history is a
//! renaming of exactly one such history (rename by first appearance; the
//! scan order depends only on IDs and parents). The semantics
//! (`1a-semantics.md` §3) use nodes only through equality and parent links,
//! so the sorted replay of a renamed history is the renamed tree.
//!
//! This is a deviation from the `1a.md` bound, which names no
//! deduplication, and it assumes that `MoveTree` is equally oblivious to
//! node IDs. That holds by reading `src/tree/moveop.rs` (at 0bacbbc3d): it
//! uses a `NodeId` only as a key of `get`/`insert`/`remove` on its tree
//! map, in `==` comparisons and in `is_reserved`, and it never iterates,
//! ranges over or sorts by node order (`nodes()` returns the map, compared
//! as a map). Renaming non-reserved nodes therefore commutes with `apply`.
//! It is also tested: histories of up to 3 moves are checked under every
//! naming. Re-read `moveop.rs` if it changes. Without the deduplication
//! the 4-move level is 19,845,000 applications; measured on 2026-11-22 in
//! a debug build over 12 tree shards, this test binary took 67 s wall
//! time and 397 s CPU, against 30 s and 184 s with it (3,323,376
//! applications).
//!
//! **Size** (2026-11-22): 60, 4,050 and 256,500 histories of 1, 2 and 3
//! moves (567,000 orders of the 3-move ones); 1,856,682 name-canonical
//! 4-move histories with 8,138,880 delivery orders. A mutant `MoveTree`
//! that orders moves by ID alone, ignoring Lamport numbers, passes every
//! 3-move history and fails at 4 moves. The work is split into
//! [`TREE_SHARDS`] tests by the index of `S`.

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
// Tree
// ===========================================================================

type Tree = BTreeMap<NodeId, TreeEntry>;

/// Most events in a tree history.
const TREE_EVENTS: usize = 4;
/// Moves: 3 children times 5 parents (`ROOT`, `TRASH`, the 3 nodes).
const TREE_MOVES: usize = 15;
/// Number of shards.
const TREE_SHARDS: usize = 3;

fn at(parent: NodeId, name: &str) -> TreeEntry {
    TreeEntry {
        parent,
        name: name.to_owned(),
    }
}

/// The oracle: the sorted-replay tree of `events` (1a-semantics §3).
///
/// Copied from W3's `tests/tree_moveop.rs` rather than imported, so that
/// this file stands on its own.
///
/// Lamport numbers are computed over the set (`1 + max` over parents);
/// events are then taken in increasing `(lamport, id)` and each goes through
/// `do_op`: skipped if `child == new_parent` or `child` is an ancestor of
/// `new_parent`, otherwise `child ↦ (new_parent, name)`.
fn sorted_replay(events: &[TreeEvent]) -> Tree {
    let order = causal_order(events).expect("oracle input is a valid event set");
    let mut lamport: BTreeMap<OpId, u64> = BTreeMap::new();
    for e in &order {
        let l = 1 + e.parents.iter().map(|p| lamport[p]).max().unwrap_or(0);
        lamport.insert(e.id, l);
    }
    let mut sorted = order;
    sorted.sort_by_key(|e| (lamport[&e.id], e.id));

    let mut tree = Tree::new();
    for e in sorted {
        let (child, new_parent, name) = move_parts(e);
        if !walks_up_to(&tree, new_parent, child) {
            tree.insert(child, at(new_parent, name));
        }
    }
    tree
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

/// Move number `m` of the bound: child node `1 + m / 5`, under `ROOT`,
/// `TRASH` or node `1..=3`.
fn tree_event(id: u64, parents: Frontier, m: usize) -> TreeEvent {
    let m = u64::try_from(m).unwrap();
    TreeEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        parents,
        op: TreeOp::Move(TreeMove {
            child: NodeRef::Existing(NodeId::from_u64(1 + m / 5)),
            new_parent: match m % 5 {
                0 => NodeId::ROOT,
                1 => NodeId::TRASH,
                n => NodeId::from_u64(n - 1),
            },
            name: format!("m{id}"),
        }),
    }
}

/// `(child, new_parent, name)` of a move event; a creating move's node is
/// its own `OpId`. The oracle models moves only.
fn move_parts(e: &TreeEvent) -> (NodeId, NodeId, &str) {
    match &e.op {
        TreeOp::Move(m) => {
            let child = match m.child {
                NodeRef::Existing(id) => id,
                NodeRef::New => NodeId(e.id.0),
            };
            (child, m.new_parent, m.name.as_str())
        }
        TreeOp::Undo { .. } | TreeOp::Revert { .. } => {
            panic!("the oracle models move-only histories")
        }
    }
}

/// A history of up to 3 moves in `causal_order`, with closures as position
/// masks.
#[derive(Default)]
struct TreeSet {
    events: Vec<TreeEvent>,
    closure: Vec<u8>,
    ids: Vec<u64>,
}

#[derive(Default, Debug)]
struct TreeCounts {
    /// Histories of 1 and 2 moves (counted in shard 0 only).
    histories_1: u64,
    histories_2: u64,
    /// 3-move histories, and their (history, order) pairs.
    histories_3: u64,
    orders_3: u64,
    /// `apply` calls in the 3-move lattices.
    lattice_applies: u64,
    /// Name-canonical 4-move histories, and their (history, order) pairs.
    histories_4: u64,
    orders_4: u64,
    /// `apply` calls on 4-move histories.
    applies_4: u64,
    /// Every 64th name-canonical 4-move history, and how many of those have
    /// a skipped move, a skipped cycle, a `TRASH` move and two concurrent
    /// moves (from `testkit::tree_stats`).
    sampled: u64,
    sampled_skipped: u64,
    sampled_cycles: u64,
    sampled_trash: u64,
    sampled_concurrent: u64,
}

fn tree_trace(events: &[&TreeEvent]) -> String {
    let mut out = String::new();
    for (step, e) in events.iter().enumerate() {
        let parents: Vec<u64> = e.parents.iter().map(|p| rank(&p.0)).collect();
        let _ = writeln!(
            out,
            "  id {} (causal position {step}), parents {parents:?}: {:?} under {:?}",
            rank(&e.id.0),
            move_parts(e).0,
            move_parts(e).1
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

/// Whether the history's nodes are named by first appearance in
/// `causal_order` (see the module docs).
fn names_canonical(events: &[&TreeEvent], order: &[usize]) -> bool {
    let mut seen = 0u64;
    for &i in order {
        for node in [move_parts(events[i]).0, move_parts(events[i]).1] {
            if node.is_reserved() {
                continue;
            }
            let label = rank(&node.0);
            if label > seen + 1 {
                return false;
            }
            seen = seen.max(label);
        }
    }
    true
}

/// Checks one 3-move history `s` in every delivery order, then every
/// name-canonical 4-move history `s + x` with `x` maximal.
fn tree_check(s: &TreeSet, counts: &mut TreeCounts) {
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
            let want = sorted_replay(&subset);
            for state in states[usize::from(d)].clone() {
                let mut state = state;
                state
                    .apply(&s.events[x])
                    .unwrap_or_else(|err| panic!("MoveTree rejected an in-bound event: {err}"));
                counts.lattice_applies += 1;
                if state.nodes() != want {
                    let all: Vec<&TreeEvent> = subset.iter().collect();
                    panic!(
                        "tree disagreement on this history, with id {} delivered last:\n{}\
                         MoveTree: {:?}\nsorted replay: {want:?}",
                        rank(&s.events[x].id.0),
                        tree_trace(&all),
                        state.nodes()
                    );
                }
                if !states[usize::from(nd)].contains(&state) {
                    states[usize::from(nd)].push(state);
                }
            }
        }
    }
    counts.histories_3 += 1;
    counts.orders_3 += orders[usize::from(full)];

    let finals = &states[usize::from(full)];
    let id = (1..=u64::try_from(TREE_EVENTS).unwrap())
        .find(|v| !s.ids.contains(v))
        .expect("3 of 4 IDs are used");
    let mut ids = s.ids.clone();
    ids.push(id);
    for mask in 0u8..(1 << n) {
        if !is_antichain(&s.closure, mask) {
            continue;
        }
        let mut closure = s.closure.clone();
        closure.push(down_set(&s.closure, mask) | (1 << n));
        let order = small_causal_order(&closure, &ids);
        let parents: Frontier = (0..n)
            .filter(|&i| mask & (1 << i) != 0)
            .map(|i| s.events[i].id)
            .collect();
        for m in 0..TREE_MOVES {
            let x = tree_event(id, parents.clone(), m);
            let mut all: Vec<&TreeEvent> = s.events.iter().collect();
            all.push(&x);
            if !names_canonical(&all, &order) {
                continue;
            }
            let h: Vec<TreeEvent> = all.iter().map(|&e| e.clone()).collect();
            let want = sorted_replay(&h);
            for state in finals {
                let mut state = state.clone();
                state
                    .apply(&x)
                    .unwrap_or_else(|err| panic!("MoveTree rejected an in-bound event: {err}"));
                counts.applies_4 += 1;
                if state.nodes() != want {
                    let sorted: Vec<&TreeEvent> = order.iter().map(|&i| all[i]).collect();
                    panic!(
                        "tree disagreement on this history, with id {id} delivered last:\n{}\
                         MoveTree: {:?}\nsorted replay: {want:?}",
                        tree_trace(&sorted),
                        state.nodes()
                    );
                }
            }
            counts.orders_4 += orders[usize::from(full)];
            // Count `h` once: at the `x` that is last in its causal order.
            if order.last() == Some(&n) {
                counts.histories_4 += 1;
                if counts.histories_4.is_multiple_of(64) {
                    let stats = tree_stats(&h);
                    counts.sampled += 1;
                    counts.sampled_skipped += u64::from(stats.skipped > 0);
                    counts.sampled_cycles += u64::from(stats.cycle_skips > 0);
                    counts.sampled_trash += u64::from(stats.trash_moves > 0);
                    counts.sampled_concurrent += u64::from(stats.concurrent > 0);
                }
            }
        }
    }
}

/// Enumerates every history of up to 3 moves in `causal_order` (each set
/// once) and checks the 3-move ones whose index is `shard` modulo `of`.
fn tree_walk(s: &mut TreeSet, shard: usize, of: usize, index: &mut usize, counts: &mut TreeCounts) {
    let k = s.events.len();
    if shard == 0 {
        match k {
            1 => counts.histories_1 += 1,
            2 => counts.histories_2 += 1,
            _ => {}
        }
    }
    if k == TREE_EVENTS - 1 {
        if *index % of == shard {
            tree_check(s, counts);
        }
        *index += 1;
        return;
    }
    for mask in 0u8..(1 << k) {
        if !is_antichain(&s.closure, mask) {
            continue;
        }
        let down = down_set(&s.closure, mask);
        let parents: Frontier = (0..k)
            .filter(|&i| mask & (1 << i) != 0)
            .map(|i| s.events[i].id)
            .collect();
        for id in 1..=u64::try_from(TREE_EVENTS).unwrap() {
            if s.ids.contains(&id) || !stays_canonical(&s.ids, mask, id) {
                continue;
            }
            for m in 0..TREE_MOVES {
                s.events.push(tree_event(id, parents.clone(), m));
                s.closure.push(down | (1 << k));
                s.ids.push(id);
                tree_walk(s, shard, of, index, counts);
                s.events.pop();
                s.closure.pop();
                s.ids.pop();
            }
        }
    }
}

/// Pinned sizes per shard, so that a silently shrinking enumeration fails:
/// histories of 1 and 2 moves (shard 0 only), 3-move histories and their
/// delivery orders, name-canonical 4-move histories and their delivery
/// orders. These count the semantic objects, not `apply` calls (which
/// depend on how many replica states compare equal). Totals: 60, 4,050,
/// 256,500, 567,000, 1,856,682 and 8,138,880.
const TREE_SHARD_SIZES: [[u64; 6]; TREE_SHARDS] = [
    [60, 4_050, 85_500, 189_000, 648_459, 2_798_496],
    [0, 0, 85_500, 189_000, 589_329, 2_627_424],
    [0, 0, 85_500, 189_000, 618_894, 2_712_960],
];

fn tree_shard(shard: usize) {
    let started = Instant::now();
    let mut counts = TreeCounts::default();
    let mut index = 0;
    tree_walk(
        &mut TreeSet::default(),
        shard,
        TREE_SHARDS,
        &mut index,
        &mut counts,
    );
    eprintln!(
        "tree, shard {shard} of {TREE_SHARDS}: {counts:?}, {:?}",
        started.elapsed()
    );
    assert_eq!(
        [
            counts.histories_1,
            counts.histories_2,
            counts.histories_3,
            counts.orders_3,
            counts.histories_4,
            counts.orders_4,
        ],
        TREE_SHARD_SIZES[shard],
        "the enumeration size changed"
    );
    assert!(counts.sampled_skipped > 0 && counts.sampled_cycles > 0);
    assert!(counts.sampled_trash > 0 && counts.sampled_concurrent > 0);
}

#[test]
fn tree_every_history_up_to_4_moves_shard_0() {
    tree_shard(0);
}

#[test]
fn tree_every_history_up_to_4_moves_shard_1() {
    tree_shard(1);
}

#[test]
fn tree_every_history_up_to_4_moves_shard_2() {
    tree_shard(2);
}
