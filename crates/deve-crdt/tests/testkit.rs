//! Tests of the shared `testkit` (W4, `docs/work/1a.md`): the generators
//! are deterministic, valid and cover what the differential gates need;
//! delivery orders are exactly the causal ones.

use deve_crdt::testkit::{
    Rng, TREE_MAX_NODES, TextHistoryConfig, TreeHistoryConfig, concurrent_events, delivery_orders,
    random_delivery_order, text_history, text_stats, tree_history, tree_node, tree_stats,
};
use deve_crdt::text::{ReferenceText, TextReplica};
use deve_crdt::tree::{MoveTree, TreeReplica};
use deve_crdt::{Event, causal_order};
use deve_model::{
    ActorId, Frontier, IntentId, NodeId, NodeRef, OpId, TextEvent, TextOp, TreeEvent, TreeMove,
    TreeOp,
};
use std::collections::{BTreeMap, BTreeSet};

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

/// The node a generated move acts on (the generators always name it).
fn child_of(e: &TreeEvent) -> NodeId {
    match move_of(e).child {
        NodeRef::Existing(id) => id,
        NodeRef::New => panic!("generators never emit creating moves"),
    }
}

fn tree_fingerprint(events: &[TreeEvent]) -> u64 {
    let mut h = Fnv::new();
    for e in events {
        h.bytes(&e.id.0);
        h.bytes(&e.author.0);
        fingerprint_frontier(&mut h, &e.parents);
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
    assert_eq!(tree_fingerprint(&a), 0xd706_f42e_0671_3a46, "{a:#?}");
}

#[test]
fn tree_history_is_valid_in_its_generation_model() {
    for seed in 0..SEEDS {
        let cfg = tree_cfg(seed);
        let events = tree_history(&mut Rng::new(seed), &cfg);
        check_shape(&events, |e| e.author, cfg.steps);
        let names: BTreeSet<&str> = events.iter().map(|e| move_of(e).name.as_str()).collect();
        assert_eq!(names.len(), events.len(), "names are distinct");
        let pool = u64::try_from(cfg.nodes).unwrap();
        for e in &events {
            let child = u64::from_be_bytes(child_of(e).0[24..].try_into().unwrap());
            assert!(!child_of(e).is_reserved() && (1..=pool).contains(&child));
        }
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
    let node = NodeId::from_u64;
    let mv = |id: u64, parents: &[u64], child: NodeId, parent: NodeId| TreeEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        parents: parents.iter().map(|&p| OpId::from_u64(p)).collect(),
        op: TreeOp::Move(TreeMove {
            child: NodeRef::Existing(child),
            new_parent: parent,
            name: format!("n{id}"),
        }),
    };
    let events = vec![
        mv(1, &[], node(1), NodeId::ROOT),
        mv(2, &[1], node(2), node(1)),
        // Concurrent: 1 under 2 (applied first by ID, so 4 is a cycle).
        mv(3, &[2], node(1), node(2)),
        mv(4, &[2], node(2), node(1)),
        mv(5, &[3, 4], node(3), node(3)),
        mv(6, &[5], node(3), NodeId::TRASH),
    ];
    let s = tree_stats(&events);
    assert_eq!((s.events, s.merges, s.heads, s.concurrent), (6, 1, 1, 2));
    assert_eq!((s.trash_moves, s.self_moves), (1, 1));
    // Sorted: 1, 2, then 3 (node 1 under node 2: node 1 is node 2's parent,
    // so a cycle, skipped), then 4 (node 2 under node 1: already so,
    // applied), 5 (self-move, skipped), 6.
    assert_eq!((s.skipped, s.cycle_skips), (2, 1));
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

/// The largest valid node pool works at one step, for many seeds (seed 2
/// reaches the `ROOT`-or-pool draw), and nodes stay in the pool.
#[test]
fn tree_history_accepts_the_largest_node_pool() {
    for seed in 0..64 {
        let cfg = TreeHistoryConfig {
            replicas: 1,
            steps: 1,
            nodes: TREE_MAX_NODES,
            ..TreeHistoryConfig::default()
        };
        let events = tree_history(&mut Rng::new(seed), &cfg);
        assert_eq!(events.len(), 1);
        let child = u64::from_be_bytes(child_of(&events[0]).0[24..].try_into().unwrap());
        assert!((1..=u64::from(u32::MAX)).contains(&child));
        assert!(!child_of(&events[0]).is_reserved());
    }
    assert_eq!(
        tree_node(TREE_MAX_NODES - 1),
        NodeId::from_u64(u64::from(u32::MAX))
    );
}

#[test]
#[should_panic(expected = "more than u32::MAX nodes")]
fn tree_history_rejects_a_node_pool_past_the_limit() {
    let cfg = TreeHistoryConfig {
        replicas: 1,
        steps: 1,
        nodes: usize::MAX,
        ..TreeHistoryConfig::default()
    };
    tree_history(&mut Rng::new(2), &cfg);
}

#[test]
#[should_panic(expected = "tree_node: n + 1 overflows u64")]
fn tree_node_rejects_the_last_index() {
    tree_node(usize::try_from(u64::MAX).unwrap());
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
