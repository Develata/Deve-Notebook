//! Tests of the shared `testkit` (W4, `docs/work/1a.md`): the generators
//! are deterministic, valid and cover what the differential gates need;
//! delivery orders are exactly the causal ones.

use deve_crdt::testkit::{
    Rng, TextHistoryConfig, TextUndoConfig, TreeHistoryConfig, TreeUndoConfig, UNDO_KEYS,
    UndoTextModel, concurrent_events, delivery_orders, random_delivery_order, text_history,
    text_stats, text_undo_history, tree_history, tree_stats, tree_undo_history,
};
use deve_crdt::text::{ReferenceText, TextReplica};
use deve_crdt::tree::{MoveTree, TreeEntry, TreeReplica};
use deve_crdt::{ControlState, Event, UndoneOp, causal_order};
use deve_model::{
    ActorId, Frontier, IntentId, IntentKey, NodeId, NodeRef, OpId, TextEvent, TextOp, TreeEvent,
    TreeMove, TreeOp,
};
use std::collections::{BTreeMap, BTreeSet};

mod common;

/// Seeds of the coverage tests.
const SEEDS: u64 = 300;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// FNV-1a over a byte stream: a fingerprint for pinned outputs.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn u64(&mut self, n: u64) {
        self.bytes(&n.to_be_bytes());
    }
}

fn fingerprint_frontier(h: &mut Fnv, f: &Frontier) {
    h.u64(u64::try_from(f.len()).unwrap());
    for id in f.iter() {
        h.bytes(&id.0);
    }
}

fn text_fingerprint(events: &[TextEvent]) -> u64 {
    let mut h = Fnv::new();
    for e in events {
        h.bytes(&e.id.0);
        h.bytes(&e.author.0);
        fingerprint_frontier(&mut h, &e.text_parents);
        fingerprint_frontier(&mut h, &e.auth_deps);
        match &e.op {
            TextOp::Insert { pos, text } => {
                h.u64(0);
                h.u64(u64::from(*pos));
                h.u64(u64::try_from(text.len()).unwrap());
                h.bytes(text.as_bytes());
            }
            TextOp::Delete { pos, len } => {
                h.u64(1);
                h.u64(u64::from(*pos));
                h.u64(u64::from(*len));
            }
            TextOp::Undo { .. } | TextOp::Revert { .. } => {
                panic!("the generators emit no control ops")
            }
        }
    }
    h.0
}

/// The move of a generated event (the generators emit only moves).
fn move_of(e: &TreeEvent) -> &TreeMove {
    match &e.op {
        TreeOp::Move(m) => m,
        other => panic!("generators emit only moves, got {other:?}"),
    }
}

/// The node a generated move acts on: the created node (the move's own ID)
/// for a creating move.
fn child_of(e: &TreeEvent) -> NodeId {
    match move_of(e).child {
        NodeRef::Existing(id) => id,
        NodeRef::New(_) => NodeId(e.id.0),
    }
}

fn is_creating(e: &TreeEvent) -> bool {
    matches!(move_of(e).child, NodeRef::New(_))
}

fn tree_fingerprint(events: &[TreeEvent]) -> u64 {
    let mut h = Fnv::new();
    for e in events {
        h.bytes(&e.id.0);
        h.bytes(&e.author.0);
        fingerprint_frontier(&mut h, &e.parents);
        h.u64(u64::from(is_creating(e)));
        h.bytes(&child_of(e).0);
        h.bytes(&move_of(e).new_parent.0);
        h.u64(u64::try_from(move_of(e).name.len()).unwrap());
        h.bytes(move_of(e).name.as_bytes());
    }
    h.0
}

/// The shapes the coverage tests sweep: 2–5 replicas, 1–40 steps, the
/// default rates (as in `text_differential.rs`).
fn text_cfg(seed: u64) -> TextHistoryConfig {
    TextHistoryConfig {
        replicas: 2 + usize::try_from(seed % 4).unwrap(),
        steps: 1 + usize::try_from(seed * 7 % 40).unwrap(),
        ..TextHistoryConfig::default()
    }
}

/// The same shapes with control ops at the default rates.
fn undo_cfg(seed: u64) -> TextUndoConfig {
    TextUndoConfig {
        text: text_cfg(seed),
        ..TextUndoConfig::default()
    }
}

fn tree_cfg(seed: u64) -> TreeHistoryConfig {
    TreeHistoryConfig {
        replicas: 2 + usize::try_from(seed % 4).unwrap(),
        steps: 1 + usize::try_from(seed * 7 % 40).unwrap(),
        ..TreeHistoryConfig::default()
    }
}

/// Checks the generation model on a history in creation order: parents
/// are earlier events, IDs are distinct and from `1..=steps`, and every
/// event has its author's previous event in its causal past (each replica
/// edits its own current version).
fn check_shape<E: Event>(events: &[E], author: impl Fn(&E) -> ActorId, steps: usize) {
    let mut closure: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    let mut last_by_author: BTreeMap<ActorId, OpId> = BTreeMap::new();
    let steps = u64::try_from(steps).unwrap();
    for e in events {
        let id = e.id();
        let n = u64::from_be_bytes(id.0[24..].try_into().unwrap());
        assert!((1..=steps).contains(&n), "id {n} outside 1..={steps}");
        assert!(!closure.contains_key(&id), "duplicate id {id:?}");
        let mut past = BTreeSet::from([id]);
        for p in e.parents().iter() {
            past.extend(closure.get(p).expect("parents are earlier events"));
        }
        if let Some(prev) = last_by_author.insert(author(e), id) {
            assert!(
                past.contains(&prev),
                "{id:?} does not see its author's previous event"
            );
        }
        closure.insert(id, past);
    }
}

fn is_causal<E: Event>(events: &[E], order: &[usize]) -> bool {
    let mut seen = BTreeSet::new();
    let mut indices: Vec<usize> = order.to_vec();
    indices.sort_unstable();
    let ids: BTreeSet<OpId> = events.iter().map(Event::id).collect();
    indices == (0..events.len()).collect::<Vec<_>>()
        && order.iter().all(|&i| {
            let ok = events[i]
                .parents()
                .iter()
                .all(|p| !ids.contains(p) || seen.contains(p));
            seen.insert(events[i].id());
            ok
        })
}

fn ins(id: u64, parents: &[u64]) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        text_parents: parents.iter().map(|&p| OpId::from_u64(p)).collect(),
        auth_deps: Frontier::root(),
        op: TextOp::Insert {
            pos: 0,
            text: "x".to_owned(),
        },
    }
}

// ---------------------------------------------------------------------------
// Text generator
// ---------------------------------------------------------------------------

#[test]
fn text_history_is_deterministic_and_pinned() {
    let cfg = TextHistoryConfig::default();
    let a = text_history(&mut Rng::new(1), &cfg);
    let b = text_history(&mut Rng::new(1), &cfg);
    assert_eq!(a, b);
    assert_ne!(a, text_history(&mut Rng::new(2), &cfg));
    // Pinned output: the generator is platform-independent, so this value
    // holds everywhere. Changing the generator changes it; update it only
    // on purpose (other work items record results by seed).
    assert_eq!(text_fingerprint(&a), 0x61a4_e54a_d026_e3c5, "{a:#?}");
}

/// Every field of every event, intents and control ops included: the
/// pinned fingerprint of [`text_history_sweep_is_pinned`].
fn text_fingerprint_full(h: &mut Fnv, events: &[TextEvent]) {
    h.u64(u64::try_from(events.len()).unwrap());
    for e in events {
        h.bytes(&e.id.0);
        h.bytes(&e.author.0);
        h.bytes(&e.intent.0);
        fingerprint_frontier(h, &e.text_parents);
        fingerprint_frontier(h, &e.auth_deps);
        match &e.op {
            TextOp::Insert { pos, text } => {
                h.u64(0);
                h.u64(u64::from(*pos));
                h.u64(u64::try_from(text.len()).unwrap());
                h.bytes(text.as_bytes());
            }
            TextOp::Delete { pos, len } => {
                h.u64(1);
                h.u64(u64::from(*pos));
                h.u64(u64::from(*len));
            }
            TextOp::Undo { target } => {
                h.u64(2);
                h.bytes(&target.author.0);
                h.bytes(&target.intent.0);
            }
            TextOp::Revert { targets } => {
                h.u64(3);
                h.u64(u64::try_from(targets.len()).unwrap());
                for t in targets {
                    h.bytes(&t.0);
                }
            }
        }
    }
}

/// The 1a configurations keep producing exactly the 1a histories: every
/// field (intents included, which [`text_fingerprint`] leaves out) over the
/// coverage seed range. Pinned from the generator before B3 U4 changed it.
#[test]
fn text_history_sweep_is_pinned() {
    let mut h = Fnv::new();
    for seed in 0..SEEDS {
        text_fingerprint_full(&mut h, &text_history(&mut Rng::new(seed), &text_cfg(seed)));
    }
    assert_eq!(h.0, 0x5607_d987_6db5_58fc, "the 1a text histories changed");
}

#[test]
fn text_history_is_valid_in_its_generation_model() {
    let mut not_increasing = 0;
    let mut multi_author = 0;
    for seed in 0..SEEDS {
        let cfg = text_cfg(seed);
        let events = text_history(&mut Rng::new(seed), &cfg);
        assert!(events.len() <= cfg.steps);
        check_shape(&events, |e| e.author, cfg.steps);
        // Creation order is causal and every edit is in range at its
        // parent version: applying it to a reference replica succeeds.
        let mut replica = ReferenceText::default();
        for e in &events {
            replica
                .apply(e)
                .unwrap_or_else(|err| panic!("seed {seed}: {err}"));
        }
        let ids: Vec<OpId> = events.iter().map(|e| e.id).collect();
        not_increasing += u64::from(ids.windows(2).any(|w| w[0] > w[1]));
        let authors: BTreeSet<ActorId> = events.iter().map(|e| e.author).collect();
        assert!(authors.iter().all(|a| {
            let n = u64::from_be_bytes(a.0[24..].try_into().unwrap());
            (1..=u64::try_from(cfg.replicas).unwrap()).contains(&n)
        }));
        multi_author += u64::from(authors.len() > 1);
    }
    eprintln!(
        "of {SEEDS} text histories: IDs out of creation order {not_increasing}, \
         several authors {multi_author}"
    );
    assert!(not_increasing * 10 >= SEEDS * 8, "{not_increasing}");
    assert!(multi_author * 10 >= SEEDS * 8, "{multi_author}");
}

/// Coverage of the text generator over a fixed seed range: each property
/// must appear in at least the stated share of histories.
#[test]
fn text_generator_coverage() {
    let mut have = [0u64; 6];
    for seed in 0..SEEDS {
        let events = text_history(&mut Rng::new(seed), &text_cfg(seed));
        let s = text_stats(&events);
        for (n, hit) in have.iter_mut().zip([
            s.merges > 0,
            s.deletes > 0,
            s.multi_char_inserts > 0,
            s.non_ascii_inserts > 0,
            s.heads > 1,
            s.concurrent > 0,
        ]) {
            *n += u64::from(hit);
        }
    }
    let names = [
        "merges",
        "deletes",
        "multi-character inserts",
        "non-ASCII inserts",
        "multiple heads",
        "concurrency",
    ];
    for (name, n) in names.iter().zip(have) {
        eprintln!("text generator: {name} in {n} of {SEEDS} histories");
        assert!(n * 2 >= SEEDS, "{name} in only {n} of {SEEDS} histories");
    }
}

// ---------------------------------------------------------------------------
// Tree generator
// ---------------------------------------------------------------------------

#[test]
fn tree_history_is_deterministic_and_pinned() {
    let cfg = TreeHistoryConfig::default();
    let a = tree_history(&mut Rng::new(1), &cfg);
    assert_eq!(a, tree_history(&mut Rng::new(1), &cfg));
    assert_ne!(a, tree_history(&mut Rng::new(2), &cfg));
    assert_eq!(tree_fingerprint(&a), 0x6005_42cb_4993_e3ba, "{a:#?}");
}

/// Pins every field of the move-only histories over the coverage seed
/// range (pinned from the generator before B3 U4 added control ops to it),
/// so that [`tree_undo_history`] leaves [`tree_history`] unchanged.
#[test]
fn tree_history_sweep_is_pinned() {
    let mut h = Fnv::new();
    for seed in 0..SEEDS {
        let events = tree_history(&mut Rng::new(seed), &tree_cfg(seed));
        h.u64(u64::try_from(events.len()).unwrap());
        h.u64(tree_fingerprint(&events));
        for e in &events {
            h.bytes(&e.intent.0);
        }
    }
    assert_eq!(
        h.0, 0x8218_d041_ed6f_9b15,
        "the move-only tree histories changed"
    );
}

/// Whether `e` is a move that creates its node (any op kind).
fn creates(e: &TreeEvent) -> bool {
    matches!(
        &e.op,
        TreeOp::Move(TreeMove {
            child: NodeRef::New(deve_model::NodeKind::Dir),
            ..
        })
    )
}

/// An independent validity check of a tree history in creation order;
/// returns the number of created nodes. Parents are earlier events. Every
/// op is checked against its strict past, the union of its parents'
/// closures (the op itself is added only afterwards, for its successors):
///
/// - V4: a move names only ROOT, TRASH and nodes created by a move in its
///   past (a created node is the creating move's ID);
/// - V1: an `Undo` has a move of its target key in its past; a `Revert`
///   lists a non-empty, strictly ascending set of control ops of its past.
fn check_tree_validity(events: &[TreeEvent], seed: u64) -> usize {
    let mut closure: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    let mut by_id: BTreeMap<OpId, &TreeEvent> = BTreeMap::new();
    let mut created = 0;
    for e in events {
        let mut past = BTreeSet::new();
        for p in e.parents.iter() {
            past.extend(closure.get(p).expect("parents are earlier events"));
        }
        let creator_in_past =
            |n: NodeId| past.iter().any(|c| creates(by_id[c]) && NodeId(c.0) == n);
        match &e.op {
            TreeOp::Move(m) => {
                if let NodeRef::Existing(n) = m.child {
                    assert!(
                        !n.is_reserved() && creator_in_past(n),
                        "seed {seed}: {:?} moves a node that is not created in its past",
                        e.id
                    );
                }
                let p = m.new_parent;
                assert!(
                    p == NodeId::ROOT || p == NodeId::TRASH || creator_in_past(p),
                    "seed {seed}: {:?} moves under a node that is not created in its past",
                    e.id
                );
            }
            TreeOp::Undo { target } => {
                assert!(
                    past.iter().any(|o| {
                        let o = by_id[o];
                        matches!(o.op, TreeOp::Move(_))
                            && (IntentKey {
                                author: o.author,
                                intent: o.intent,
                            }) == *target
                    }),
                    "seed {seed}: {:?} undoes a key with no move in its past",
                    e.id
                );
            }
            TreeOp::Revert { targets } => {
                assert!(!targets.is_empty(), "seed {seed}: empty revert");
                assert!(targets.windows(2).all(|w| w[0] < w[1]), "seed {seed}");
                for t in targets {
                    assert!(
                        past.contains(t) && !matches!(by_id[t].op, TreeOp::Move(_)),
                        "seed {seed}: {:?} reverts {t:?}, no control op of its past",
                        e.id
                    );
                }
            }
        }
        created += usize::from(creates(e));
        past.insert(e.id);
        closure.insert(e.id, past);
        by_id.insert(e.id, e);
    }
    created
}

/// The validity check uses the strict past: a single creating move under
/// the node it creates is not V4-valid (U3 review finding 3).
#[test]
#[should_panic(expected = "moves under a node that is not created in its past")]
fn tree_validity_check_rejects_a_creation_under_itself() {
    let e = TreeEvent {
        id: OpId::from_u64(1),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(1),
        parents: Frontier::root(),
        op: TreeOp::Move(TreeMove {
            child: NodeRef::New(deve_model::NodeKind::Dir),
            new_parent: NodeId::from_u64(1),
            name: "n1".to_owned(),
        }),
    };
    check_tree_validity(&[e], 0);
}

#[test]
fn tree_history_is_valid_in_its_generation_model() {
    for seed in 0..SEEDS {
        let cfg = tree_cfg(seed);
        let events = tree_history(&mut Rng::new(seed), &cfg);
        check_shape(&events, |e| e.author, cfg.steps);
        let names: BTreeSet<&str> = events.iter().map(|e| move_of(e).name.as_str()).collect();
        assert_eq!(names.len(), events.len(), "names are distinct");
        let created = check_tree_validity(&events, seed);
        assert!(created <= cfg.nodes, "seed {seed}: {created} nodes created");
        // Valid events: MoveTree takes them in creation order and in a
        // random causal order, and converges.
        let mut creation = MoveTree::default();
        for e in &events {
            creation.apply(e).unwrap();
        }
        let order = random_delivery_order(&events, &mut Rng::new(seed ^ 0xa5a5));
        let mut shuffled = MoveTree::default();
        for &i in &order {
            shuffled.apply(&events[i]).unwrap();
        }
        assert_eq!(creation.nodes(), shuffled.nodes(), "seed {seed}");
    }
}

/// Coverage of the tree generator over a fixed seed range.
#[test]
fn tree_generator_coverage() {
    let mut have = [0u64; 5];
    for seed in 0..SEEDS {
        let events = tree_history(&mut Rng::new(seed), &tree_cfg(seed));
        let s = tree_stats(&events);
        for (n, hit) in have.iter_mut().zip([
            s.skipped > 0,
            s.cycle_skips > 0,
            s.trash_moves > 0,
            s.concurrent > 0,
            s.merges > 0,
        ]) {
            *n += u64::from(hit);
        }
    }
    let rules = [
        ("skipped moves", 2),
        ("skipped cycle attempts", 4),
        ("moves to TRASH", 2),
        ("concurrency", 2),
        ("merges", 2),
    ];
    for ((name, share), n) in rules.iter().zip(have) {
        eprintln!("tree generator: {name} in {n} of {SEEDS} histories");
        assert!(
            n * share >= SEEDS,
            "{name} in only {n} of {SEEDS} histories (want 1/{share})"
        );
    }
}

// ---------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------

#[test]
fn text_stats_counts_a_hand_built_history() {
    let mut events = vec![ins(1, &[]), ins(2, &[1]), ins(3, &[1]), ins(4, &[2, 3])];
    events[1].op = TextOp::Insert {
        pos: 1,
        text: "é!".to_owned(),
    };
    events[2].op = TextOp::Delete { pos: 0, len: 1 };
    events.push(ins(5, &[1]));
    let s = text_stats(&events);
    assert_eq!(
        (s.events, s.inserts, s.deletes, s.merges, s.heads),
        (5, 4, 1, 1, 2)
    );
    assert_eq!((s.multi_char_inserts, s.non_ascii_inserts), (1, 1));
    // Levels: 1 → 1; 2, 3, 5 → 2; 4 → 3.
    assert_eq!(s.concurrent, 3);
    assert_eq!(concurrent_events(&events[..2]), 0);
}

#[test]
fn tree_stats_counts_a_hand_built_history() {
    // The node a creating move makes is that move's ID.
    let node = NodeId::from_u64;
    let mv = |id: u64, parents: &[u64], child: NodeRef, parent: NodeId| TreeEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        parents: parents.iter().map(|&p| OpId::from_u64(p)).collect(),
        op: TreeOp::Move(TreeMove {
            child,
            new_parent: parent,
            name: format!("n{id}"),
        }),
    };
    let old = |n: u64| NodeRef::Existing(node(n));
    let mut events = vec![
        // V4-valid: nodes 1 and 2 are created by moves 1 and 2.
        mv(
            1,
            &[],
            NodeRef::New(deve_model::NodeKind::Dir),
            NodeId::ROOT,
        ),
        mv(2, &[1], NodeRef::New(deve_model::NodeKind::Dir), node(1)),
        // Concurrent: 1 under 2 (a cycle, skipped) and 2 under 1.
        mv(3, &[2], old(1), node(2)),
        mv(4, &[2], old(2), node(1)),
        mv(5, &[3, 4], old(2), node(2)),
        mv(6, &[5], old(2), NodeId::TRASH),
    ];
    let s = tree_stats(&events);
    assert_eq!((s.events, s.merges, s.heads, s.concurrent), (6, 1, 1, 2));
    assert_eq!((s.trash_moves, s.self_moves, s.controls), (1, 1, 0));
    // Sorted: 1, 2 (creations), then 3 (node 1 under node 2: node 1 is node
    // 2's parent, so a cycle, skipped), then 4 (node 2 under node 1: already
    // so, applied), 5 (self-move, skipped), 6.
    assert_eq!((s.skipped, s.cycle_skips), (2, 1));

    // A control op is counted and otherwise ignored.
    events.push(TreeEvent {
        id: OpId::from_u64(7),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(7),
        parents: Frontier::from_iter([OpId::from_u64(6)]),
        op: TreeOp::Revert {
            targets: vec![OpId::from_u64(99)],
        },
    });
    let t = tree_stats(&events);
    assert_eq!((t.events, t.controls), (7, 1));
    assert_eq!(
        (t.skipped, t.cycle_skips, t.trash_moves, t.self_moves),
        (2, 1, 1, 1)
    );
}

// ---------------------------------------------------------------------------
// Delivery orders
// ---------------------------------------------------------------------------

#[test]
fn delivery_orders_are_exactly_the_causal_orders() {
    // Antichain of three: all 6 permutations.
    let antichain = vec![ins(3, &[]), ins(1, &[]), ins(2, &[])];
    let orders = delivery_orders(&antichain, 100);
    assert_eq!(orders.len(), 6);
    assert_eq!(orders.iter().collect::<BTreeSet<_>>().len(), 6);
    assert_eq!(orders[0], vec![0, 1, 2], "lowest ready index first");

    // A chain has one order; a diamond 1 < {2, 3} < 4 has two.
    let chain = vec![ins(3, &[2]), ins(1, &[]), ins(2, &[1])];
    assert_eq!(delivery_orders(&chain, 100), vec![vec![1, 2, 0]]);
    let diamond = vec![ins(4, &[2, 3]), ins(2, &[1]), ins(1, &[]), ins(3, &[1])];
    let orders = delivery_orders(&diamond, 100);
    assert_eq!(orders, vec![vec![2, 1, 3, 0], vec![2, 3, 1, 0]]);
    assert!(orders.iter().all(|o| is_causal(&diamond, o)));

    // `limit` caps the result; parents outside the set are ignored.
    assert_eq!(delivery_orders(&antichain, 4).len(), 4);
    let partial = vec![ins(5, &[9]), ins(6, &[5])];
    assert_eq!(delivery_orders(&partial, 100), vec![vec![0, 1]]);
    assert_eq!(
        delivery_orders::<TextEvent>(&[], 100),
        vec![Vec::<usize>::new()]
    );
}

#[test]
fn random_delivery_order_is_causal_and_reaches_every_order() {
    // 1 < {2, 3} < 4, plus 5 concurrent with everything: 2 · 5 = 10 orders.
    let events = vec![
        ins(4, &[2, 3]),
        ins(2, &[1]),
        ins(1, &[]),
        ins(3, &[1]),
        ins(5, &[]),
    ];
    let all: BTreeSet<Vec<usize>> = delivery_orders(&events, 1_000).into_iter().collect();
    assert_eq!(all.len(), 10);
    let mut rng = Rng::new(7);
    let mut seen = BTreeSet::new();
    for _ in 0..500 {
        let order = random_delivery_order(&events, &mut rng);
        assert!(is_causal(&events, &order), "{order:?}");
        seen.insert(order);
    }
    assert_eq!(seen, all);
    // Deterministic per seed.
    assert_eq!(
        random_delivery_order(&events, &mut Rng::new(3)),
        random_delivery_order(&events, &mut Rng::new(3))
    );
}

#[test]
fn causal_order_and_generated_histories_agree_on_causality() {
    for seed in 0..50 {
        let events = text_history(&mut Rng::new(seed), &text_cfg(seed));
        assert!(causal_order(&events).is_ok());
        let order = random_delivery_order(&events, &mut Rng::new(seed));
        assert!(is_causal(&events, &order));
    }
}

// ---------------------------------------------------------------------------
// Edges: parents outside the set, duplicate IDs, config limits
// ---------------------------------------------------------------------------

fn tree_mv(id: u64, parents: &[u64]) -> TreeEvent {
    TreeEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        parents: parents.iter().map(|&p| OpId::from_u64(p)).collect(),
        op: TreeOp::Move(TreeMove {
            child: NodeRef::Existing(NodeId::from_u64(1)),
            new_parent: NodeId::ROOT,
            name: format!("n{id}"),
        }),
    }
}

/// Statistics use the DAG induced on the set: an event whose frontier
/// names two ops, one of them outside the set, is not a merge.
#[test]
fn stats_ignore_parents_outside_the_set() {
    let text = vec![ins(1, &[]), ins(2, &[1, 99]), ins(3, &[98, 99])];
    let s = text_stats(&text);
    assert_eq!((s.merges, s.heads), (0, 2));
    let both = vec![ins(1, &[]), ins(2, &[]), ins(3, &[1, 2, 99])];
    assert_eq!(text_stats(&both).merges, 1);

    let tree = vec![tree_mv(1, &[]), tree_mv(2, &[1, 99]), tree_mv(3, &[98, 99])];
    let s = tree_stats(&tree);
    assert_eq!((s.merges, s.heads), (0, 2));
    let both = vec![tree_mv(1, &[]), tree_mv(2, &[]), tree_mv(3, &[1, 2, 99])];
    assert_eq!(tree_stats(&both).merges, 1);
}

#[test]
#[should_panic(expected = "two events share the ID")]
fn delivery_orders_reject_duplicate_ids() {
    delivery_orders(&[ins(1, &[]), ins(1, &[])], 10);
}

#[test]
#[should_panic(expected = "two events share the ID")]
fn stats_reject_duplicate_ids() {
    text_stats(&[ins(1, &[]), ins(2, &[1]), ins(1, &[])]);
}

#[test]
fn delivery_orders_with_limit_zero_or_a_cycle_are_empty() {
    assert!(delivery_orders(&[ins(1, &[])], 0).is_empty());
    assert!(delivery_orders::<TextEvent>(&[], 0).is_empty());
    assert!(delivery_orders(&[ins(1, &[2]), ins(2, &[1])], 10).is_empty());
}

/// The largest node budget works at one step, for many seeds: the first
/// move is a creating move, as no replica knows a node yet.
#[test]
fn tree_history_accepts_the_largest_node_budget() {
    for seed in 0..64 {
        let cfg = TreeHistoryConfig {
            replicas: 1,
            steps: 1,
            nodes: usize::MAX,
            ..TreeHistoryConfig::default()
        };
        let events = tree_history(&mut Rng::new(seed), &cfg);
        assert_eq!(events.len(), 1);
        assert!(is_creating(&events[0]));
        assert!(!child_of(&events[0]).is_reserved());
    }
}

/// With a budget of one node the history creates it and moves only it (a
/// replica that has not learned of it produces no event).
#[test]
fn tree_history_respects_a_one_node_budget() {
    for seed in 0..SEEDS {
        let cfg = TreeHistoryConfig {
            nodes: 1,
            ..tree_cfg(seed)
        };
        let events = tree_history(&mut Rng::new(seed), &cfg);
        assert!(events.iter().filter(|e| is_creating(e)).count() <= 1);
        let creator = events
            .iter()
            .find(|e| is_creating(e))
            .map(|e| NodeId(e.id.0));
        for e in &events {
            assert_eq!(Some(child_of(e)), creator, "seed {seed}");
        }
    }
}

#[test]
#[should_panic(expected = "empty node pool")]
fn tree_history_rejects_an_empty_node_budget() {
    let cfg = TreeHistoryConfig {
        nodes: 0,
        ..TreeHistoryConfig::default()
    };
    tree_history(&mut Rng::new(2), &cfg);
}

#[test]
#[should_panic(expected = "steps × max_insert exceeds u32::MAX")]
fn text_history_rejects_documents_past_u32() {
    let cfg = TextHistoryConfig {
        steps: 2,
        max_insert: usize::try_from(u32::MAX).unwrap(),
        ..TextHistoryConfig::default()
    };
    text_history(&mut Rng::new(1), &cfg);
}

// ---------------------------------------------------------------------------
// Undo model
// ---------------------------------------------------------------------------

/// The generators' undo model gives the hand-derived output of every text
/// undo fixture, in every causal delivery order (up to 2,000 per fixture)
/// and at every checkpoint.
#[test]
fn undo_model_passes_the_undo_fixtures() {
    common::undo_fixtures::check_text_undo_fixtures::<deve_crdt::testkit::UndoTextModel>(2_000);
}

/// The model returns the V1 errors of the fixtures and is unchanged by
/// them.
#[test]
fn undo_model_passes_the_validity_fixtures() {
    common::undo_fixtures::check_text_undo_errors::<deve_crdt::testkit::UndoTextModel>();
}

/// The model equals `ReferenceText` on the 1a histories, after every event,
/// in creation order and in a random causal order.
#[test]
fn undo_model_equals_the_reference_without_control_ops() {
    for seed in 0..SEEDS {
        let events = text_history(&mut Rng::new(seed), &text_cfg(seed));
        let creation: Vec<usize> = (0..events.len()).collect();
        let random = random_delivery_order(&events, &mut Rng::new(seed ^ 0x5a5a));
        for order in [creation, random] {
            let mut model = UndoTextModel::default();
            let mut reference = ReferenceText::default();
            for &i in &order {
                model.apply(&events[i]).unwrap();
                reference.apply(&events[i]).unwrap();
                assert_eq!(model.visible(), reference.visible(), "seed {seed}");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Text generator with control ops
// ---------------------------------------------------------------------------

/// The `u64` that `from_u64` put into a test ID.
fn rank(bytes: &[u8]) -> u64 {
    u64::from_be_bytes(bytes[bytes.len() - 8..].try_into().unwrap())
}

#[test]
fn text_undo_history_is_deterministic_and_pinned() {
    let cfg = TextUndoConfig::default();
    let a = text_undo_history(&mut Rng::new(1), &cfg);
    assert_eq!(a, text_undo_history(&mut Rng::new(1), &cfg));
    assert_ne!(a, text_undo_history(&mut Rng::new(2), &cfg));
    let mut h = Fnv::new();
    text_fingerprint_full(&mut h, &a);
    assert_eq!(h.0, 0x9021_1087_4a94_bc5f, "{a:#?}");
    let mut h = Fnv::new();
    for seed in 0..SEEDS {
        text_fingerprint_full(
            &mut h,
            &text_undo_history(&mut Rng::new(seed), &undo_cfg(seed)),
        );
    }
    assert_eq!(h.0, 0xc000_c414_9580_1f76, "the swept histories changed");
}

/// Every generated history is valid where it was made: IDs, parents and
/// keys follow the generation model, every `Undo` covers a primary op of
/// its past (V1), every `Revert` lists distinct control ops of its past in
/// ID order (V1), and the undo model accepts the history in creation order
/// and in a random causal order.
#[test]
fn text_undo_history_is_valid_in_its_generation_model() {
    for seed in 0..SEEDS {
        let cfg = undo_cfg(seed);
        let events = text_undo_history(&mut Rng::new(seed), &cfg);
        let steps = u64::try_from(cfg.text.steps).unwrap();
        let mut closure: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
        let mut by_id: BTreeMap<OpId, &TextEvent> = BTreeMap::new();
        for e in &events {
            let n = rank(&e.id.0);
            assert!((1..=steps).contains(&n), "seed {seed}: id {n}");
            let mut past = BTreeSet::from([e.id]);
            for p in e.text_parents.iter() {
                past.extend(closure.get(p).expect("parents are earlier events"));
            }
            let key = deve_model::IntentKey {
                author: e.author,
                intent: e.intent,
            };
            let primary_in_past = |target| {
                past.iter().any(|o| {
                    let o = by_id.get(o).copied();
                    o.is_some_and(|o| {
                        matches!(o.op, TextOp::Insert { .. } | TextOp::Delete { .. })
                            && (deve_model::IntentKey {
                                author: o.author,
                                intent: o.intent,
                            }) == target
                    })
                })
            };
            match &e.op {
                TextOp::Insert { .. } | TextOp::Delete { .. } => {
                    assert!(UNDO_KEYS.contains(&key), "seed {seed}: primary key {key:?}");
                }
                TextOp::Undo { target } => {
                    let derived = UNDO_KEYS[usize::try_from(n % 3).unwrap()];
                    assert_eq!(key, derived, "seed {seed}: control key from the ID");
                    assert!(primary_in_past(*target), "seed {seed}: empty undo");
                }
                TextOp::Revert { targets } => {
                    let derived = UNDO_KEYS[usize::try_from(n % 3).unwrap()];
                    assert_eq!(key, derived, "seed {seed}: control key from the ID");
                    assert!(!targets.is_empty());
                    assert!(targets.windows(2).all(|w| w[0] < w[1]), "seed {seed}");
                    for t in targets {
                        assert!(past.contains(t) && *t != e.id, "seed {seed}");
                        assert!(matches!(
                            by_id[t].op,
                            TextOp::Undo { .. } | TextOp::Revert { .. }
                        ));
                    }
                }
            }
            closure.insert(e.id, past);
            by_id.insert(e.id, e);
        }
        let creation: Vec<usize> = (0..events.len()).collect();
        let random = random_delivery_order(&events, &mut Rng::new(seed ^ 0xa5a5));
        for order in [creation, random] {
            let mut model = UndoTextModel::default();
            for &i in &order {
                model
                    .apply(&events[i])
                    .unwrap_or_else(|err| panic!("seed {seed}: {err}"));
            }
        }
    }
}

/// Coverage of the generator with control ops over a fixed seed range:
/// each property in at least the stated share of histories.
#[test]
fn text_undo_generator_coverage() {
    let mut have = [0u64; 10];
    for seed in 0..SEEDS {
        let s = text_stats(&text_undo_history(&mut Rng::new(seed), &undo_cfg(seed)));
        for (n, hit) in have.iter_mut().zip([
            s.undos > 0,
            s.reverts > 0,
            s.reverts_of_reverts > 0,
            s.multi_target_reverts > 0,
            s.branched_undos > 0,
            s.delete_undos > 0,
            s.edits_after_control > 0,
            s.merges > 0,
            s.concurrent > 0,
            s.deletes > 0,
        ]) {
            *n += u64::from(hit);
        }
    }
    let rules = [
        ("undos", 2),
        ("reverts", 2),
        ("reverts of reverts", 6),
        ("multi-target reverts", 4),
        ("undos of an intent with ops in several branches", 5),
        ("undos covering a delete", 3),
        ("edits after a control op", 2),
        ("merges", 2),
        ("concurrency", 2),
        ("deletes", 2),
    ];
    for ((name, _), n) in rules.iter().zip(have) {
        eprintln!("text undo generator: {name} in {n} of {SEEDS} histories");
    }
    for ((name, share), n) in rules.iter().zip(have) {
        assert!(
            n * share >= SEEDS,
            "{name} in only {n} of {SEEDS} histories (want 1/{share})"
        );
    }
}

// ---------------------------------------------------------------------------
// Tree generator with control ops
// ---------------------------------------------------------------------------

/// The coverage shapes of [`tree_cfg`] with control ops at the default
/// rates.
fn tree_undo_cfg(seed: u64) -> TreeUndoConfig {
    TreeUndoConfig {
        tree: tree_cfg(seed),
        ..TreeUndoConfig::default()
    }
}

/// Every field of every tree event, control ops and intents included.
fn tree_fingerprint_full(h: &mut Fnv, events: &[TreeEvent]) {
    h.u64(u64::try_from(events.len()).unwrap());
    for e in events {
        h.bytes(&e.id.0);
        h.bytes(&e.author.0);
        h.bytes(&e.intent.0);
        fingerprint_frontier(h, &e.parents);
        match &e.op {
            TreeOp::Move(m) => {
                h.u64(0);
                match m.child {
                    NodeRef::New(_) => h.u64(0),
                    NodeRef::Existing(n) => {
                        h.u64(1);
                        h.bytes(&n.0);
                    }
                }
                h.bytes(&m.new_parent.0);
                h.u64(u64::try_from(m.name.len()).unwrap());
                h.bytes(m.name.as_bytes());
            }
            TreeOp::Undo { target } => {
                h.u64(2);
                h.bytes(&target.author.0);
                h.bytes(&target.intent.0);
            }
            TreeOp::Revert { targets } => {
                h.u64(3);
                h.u64(u64::try_from(targets.len()).unwrap());
                for t in targets {
                    h.bytes(&t.0);
                }
            }
        }
    }
}

#[test]
fn tree_undo_history_is_deterministic_and_pinned() {
    let cfg = TreeUndoConfig::default();
    let a = tree_undo_history(&mut Rng::new(1), &cfg);
    assert_eq!(a, tree_undo_history(&mut Rng::new(1), &cfg));
    assert_ne!(a, tree_undo_history(&mut Rng::new(2), &cfg));
    let mut h = Fnv::new();
    tree_fingerprint_full(&mut h, &a);
    assert_eq!(h.0, 0x0949_fc0c_ddb9_8ae9, "{a:#?}");
    let mut h = Fnv::new();
    for seed in 0..SEEDS {
        tree_fingerprint_full(
            &mut h,
            &tree_undo_history(&mut Rng::new(seed), &tree_undo_cfg(seed)),
        );
    }
    assert_eq!(h.0, 0xbe28_0634_cae5_55b2, "the swept histories changed");
}

/// The U9 output of a tree replica.
type TreeOutput = (
    BTreeMap<NodeId, TreeEntry>,
    Vec<UndoneOp>,
    Vec<ControlState>,
);

fn tree_output<R: TreeReplica>(replica: &R) -> TreeOutput {
    (replica.nodes(), replica.undone(), replica.control())
}

/// A sorted-replay reference for tree histories with control ops
/// (`docs/work/1b-undo.md` §2, §4 and U9), written for these tests:
///
/// - Lamport numbers on the full tree DAG, control ops included;
/// - a control op is effective iff no effective `Revert` lists it, decided
///   in reverse causal order (a `Revert` comes after its targets);
/// - an `Undo` covers the moves of its target key in its strict past; a
///   move is undone iff an effective `Undo` covers it;
/// - the moves that are not undone, in increasing `(lamport, id)`, each
///   skipped if `child` is `new_parent` or an ancestor of it, otherwise
///   placing `child` under `new_parent` with its name;
/// - `control()` lists every control op by ID with `reach(c)` if it is
///   effective, else nothing; `reach` of an `Undo` is what it covers, of a
///   `Revert` the union over its targets.
fn tree_sorted_replay(events: &[TreeEvent]) -> TreeOutput {
    let order = causal_order(events).expect("a valid history");
    let mut past: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    let mut lamport: BTreeMap<OpId, u64> = BTreeMap::new();
    for e in &order {
        let mut strict = BTreeSet::new();
        for p in e.parents.iter() {
            strict.insert(*p);
            strict.extend(past[p].iter().copied());
        }
        past.insert(e.id, strict);
        let l = 1 + e.parents.iter().map(|p| lamport[p]).max().unwrap_or(0);
        lamport.insert(e.id, l);
    }
    let key = |e: &TreeEvent| IntentKey {
        author: e.author,
        intent: e.intent,
    };
    let is_move = |e: &TreeEvent| matches!(e.op, TreeOp::Move(_));
    let covers = |u: &TreeEvent| -> BTreeSet<OpId> {
        let TreeOp::Undo { target } = u.op else {
            return BTreeSet::new();
        };
        order
            .iter()
            .filter(|o| is_move(o) && key(o) == target && past[&u.id].contains(&o.id))
            .map(|o| o.id)
            .collect()
    };
    let mut effective: BTreeMap<OpId, bool> = BTreeMap::new();
    for c in order.iter().rev().filter(|c| !is_move(c)) {
        let cancelled = order.iter().any(|r| match &r.op {
            TreeOp::Revert { targets } => targets.contains(&c.id) && effective[&r.id],
            _ => false,
        });
        effective.insert(c.id, !cancelled);
    }
    let mut undone: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
    let mut reach: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    for c in order.iter().filter(|c| !is_move(c)) {
        let r = match &c.op {
            TreeOp::Undo { .. } => covers(c),
            TreeOp::Revert { targets } => targets.iter().flat_map(|t| reach[t].clone()).collect(),
            TreeOp::Move(_) => unreachable!(),
        };
        if effective[&c.id] && matches!(c.op, TreeOp::Undo { .. }) {
            for &o in &r {
                undone.entry(o).or_default().push(c.id);
            }
        }
        reach.insert(c.id, r);
    }
    let mut moves: Vec<&TreeEvent> = order
        .iter()
        .copied()
        .filter(|e| is_move(e) && !undone.contains_key(&e.id))
        .collect();
    moves.sort_by_key(|e| (lamport[&e.id], e.id));
    let mut tree: BTreeMap<NodeId, TreeEntry> = BTreeMap::new();
    for e in moves {
        let TreeOp::Move(m) = &e.op else {
            unreachable!()
        };
        let child = match m.child {
            NodeRef::New(_) => NodeId(e.id.0),
            NodeRef::Existing(n) => n,
        };
        let mut cur = m.new_parent;
        let cycle = loop {
            if cur == child {
                break true;
            }
            match tree.get(&cur) {
                Some(entry) => cur = entry.parent,
                None => break false,
            }
        };
        if !cycle {
            tree.insert(
                child,
                TreeEntry {
                    parent: m.new_parent,
                    name: m.name.clone(),
                },
            );
        }
    }
    let undone = undone
        .into_iter()
        .map(|(op, mut covered_by)| {
            covered_by.sort_unstable();
            UndoneOp { op, covered_by }
        })
        .collect();
    let mut control: Vec<ControlState> = order
        .iter()
        .filter(|c| !is_move(c))
        .map(|c| ControlState {
            id: c.id,
            author: c.author,
            effective_on: if effective[&c.id] {
                reach[&c.id].iter().copied().collect()
            } else {
                Vec::new()
            },
        })
        .collect();
    control.sort_by_key(|c| c.id);
    (tree, undone, control)
}

/// Every generated history is V1- and V4-valid against the strict past of
/// each op ([`check_tree_validity`]), moves have keys from [`UNDO_KEYS`]
/// with the key's author, control ops have the key derived from their ID,
/// and move names are distinct.
#[test]
fn tree_undo_history_is_valid_in_its_generation_model() {
    for seed in 0..SEEDS {
        let cfg = tree_undo_cfg(seed);
        let events = tree_undo_history(&mut Rng::new(seed), &cfg);
        let steps = u64::try_from(cfg.tree.steps).unwrap();
        let mut names = BTreeSet::new();
        for e in &events {
            let n = rank(&e.id.0);
            assert!((1..=steps).contains(&n), "seed {seed}: id {n}");
            let key = IntentKey {
                author: e.author,
                intent: e.intent,
            };
            match &e.op {
                TreeOp::Move(m) => {
                    assert!(UNDO_KEYS.contains(&key), "seed {seed}: move key {key:?}");
                    assert!(names.insert(m.name.clone()), "seed {seed}: names repeat");
                }
                TreeOp::Undo { .. } | TreeOp::Revert { .. } => {
                    let derived = UNDO_KEYS[usize::try_from(n % 3).unwrap()];
                    assert_eq!(key, derived, "seed {seed}: control key from the ID");
                }
            }
        }
        let created = check_tree_validity(&events, seed);
        assert!(created <= cfg.tree.nodes, "seed {seed}: {created} nodes");
    }
}

/// `MoveTree` equals the sorted-replay reference on every U9 output: after
/// every event in creation order (each prefix is causally closed), and at
/// the end of a random causal order.
#[test]
fn tree_undo_history_matches_the_sorted_replay() {
    for seed in 0..SEEDS {
        let events = tree_undo_history(&mut Rng::new(seed), &tree_undo_cfg(seed));
        let mut replica = MoveTree::default();
        for (i, e) in events.iter().enumerate() {
            replica
                .apply(e)
                .unwrap_or_else(|err| panic!("seed {seed}: {err}"));
            assert_eq!(
                tree_output(&replica),
                tree_sorted_replay(&events[..=i]),
                "seed {seed}, after event {i}"
            );
        }
        let order = random_delivery_order(&events, &mut Rng::new(seed ^ 0x7ee));
        let mut shuffled = MoveTree::default();
        for &i in &order {
            shuffled.apply(&events[i]).unwrap();
        }
        assert_eq!(
            tree_output(&shuffled),
            tree_sorted_replay(&events),
            "seed {seed}, order {order:?}"
        );
    }
}

/// The reference on a hand-derived history: `c` creates a node, `u` undoes
/// `c`'s key, `r = Revert [u]` cancels `u` (the node stays), then `s = Revert [r]`
/// cancels `r`, so `u` is effective again and the node is gone; `reach(s) = {c}`.
#[test]
fn tree_sorted_replay_on_a_revert_of_a_revert() {
    let a = UNDO_KEYS[0];
    let ev = |id: u64, parent: u64, key: IntentKey, op: TreeOp| TreeEvent {
        id: OpId::from_u64(id),
        author: key.author,
        intent: key.intent,
        parents: (parent > 0)
            .then_some(OpId::from_u64(parent))
            .into_iter()
            .collect(),
        op,
    };
    let other = UNDO_KEYS[2];
    let events = vec![
        ev(
            1,
            0,
            a,
            TreeOp::Move(TreeMove {
                child: NodeRef::New(deve_model::NodeKind::Dir),
                new_parent: NodeId::ROOT,
                name: "c".to_owned(),
            }),
        ),
        ev(2, 1, other, TreeOp::Undo { target: a }),
        ev(
            3,
            2,
            other,
            TreeOp::Revert {
                targets: vec![OpId::from_u64(2)],
            },
        ),
    ];
    let c = OpId::from_u64(1);
    let (nodes, undone, control) = tree_sorted_replay(&events);
    assert_eq!(nodes.len(), 1);
    assert!(undone.is_empty());
    assert_eq!(
        control
            .iter()
            .map(|s| s.effective_on.clone())
            .collect::<Vec<_>>(),
        [vec![], vec![c]]
    );
    let mut events = events;
    events.push(ev(
        4,
        3,
        other,
        TreeOp::Revert {
            targets: vec![OpId::from_u64(3)],
        },
    ));
    let (nodes, undone, control) = tree_sorted_replay(&events);
    assert!(nodes.is_empty());
    assert_eq!(
        undone,
        [UndoneOp {
            op: c,
            covered_by: vec![OpId::from_u64(2)],
        }]
    );
    assert_eq!(
        control
            .iter()
            .map(|s| s.effective_on.clone())
            .collect::<Vec<_>>(),
        [vec![c], vec![], vec![c]]
    );
    assert_eq!(tree_output(&replay_tree(&events)), (nodes, undone, control));
}

fn replay_tree(events: &[TreeEvent]) -> MoveTree {
    deve_crdt::tree::replay(events).unwrap()
}

/// Coverage of the tree generator with control ops over a fixed seed
/// range: each property in at least the stated share of histories.
#[test]
fn tree_undo_generator_coverage() {
    let mut have = [0u64; 7];
    for seed in 0..SEEDS {
        let events = tree_undo_history(&mut Rng::new(seed), &tree_undo_cfg(seed));
        let by_id: BTreeMap<OpId, &TreeEvent> = events.iter().map(|e| (e.id, e)).collect();
        let is_revert = |e: &TreeEvent| matches!(e.op, TreeOp::Revert { .. });
        let (_, undone, control) = tree_sorted_replay(&events);
        let s = tree_stats(&events);
        for (n, hit) in have.iter_mut().zip([
            events.iter().any(|e| matches!(e.op, TreeOp::Undo { .. })),
            events.iter().any(is_revert),
            events.iter().any(|e| match &e.op {
                TreeOp::Revert { targets } => targets.iter().any(|t| is_revert(by_id[t])),
                _ => false,
            }),
            events.iter().any(|e| match &e.op {
                TreeOp::Revert { targets } => targets.len() > 1,
                _ => false,
            }),
            !undone.is_empty(),
            control
                .iter()
                .any(|c| c.effective_on.is_empty() && !is_revert(by_id[&c.id])),
            s.concurrent > 0,
        ]) {
            *n += u64::from(hit);
        }
    }
    let rules = [
        ("undos", 2),
        ("reverts", 3),
        ("reverts of reverts", 8),
        ("multi-target reverts", 6),
        ("moves undone at the end", 2),
        ("cancelled undos", 4),
        ("concurrency", 2),
    ];
    for ((name, _), n) in rules.iter().zip(have) {
        eprintln!("tree undo generator: {name} in {n} of {SEEDS} histories");
    }
    for ((name, share), n) in rules.iter().zip(have) {
        assert!(
            n * share >= SEEDS,
            "{name} in only {n} of {SEEDS} histories (want 1/{share})"
        );
    }
}
