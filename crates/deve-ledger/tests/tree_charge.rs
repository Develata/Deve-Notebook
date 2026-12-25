//! A tree view's charge against the heap its drop frees
//! (`docs/work/2-p5.md`, "The tree's own charge"): with `h` the bytes that a
//! drop frees, at least `h` and at most `2,340 + 3h`.
//!
//! The shapes are views out of a store. The generated histories and the
//! clones are kernel events with IDs of their own, so their maps fill in the
//! orders that leave the most room.
#![cfg(all(feature = "store", feature = "testkit"))]
#![allow(unsafe_code)]

extern crate deve_ledger as reference_crate;
mod common;
mod harness;
mod persistent;
mod support;

use deve_crdt::{LogCorrupt, ReplayPast};
use deve_ledger::store::{Options, Store, TreeView};
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, IntentKey, NodeId, NodeKind, NodeRef, OpId, Payload,
    TreeEvent, TreeMove, TreeOp,
};
use harness::{descriptor, frame, signed};
use persistent::{Directory, NO_TIME};
use proptest::prelude::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::HashMap;
use support::{Signed, World, repo};

struct Counting;

thread_local! {
    /// The bytes this thread has allocated and not freed. By thread, because
    /// the test runner's own thread allocates too. It can be negative.
    static LIVE: Cell<i64> = const { Cell::new(0) };
}

fn live() -> i64 {
    LIVE.get()
}

// SAFETY: allocation and deallocation forward the pointer/layout contracts
// unchanged to System. The inherited zeroing and resizing methods use them.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller supplies a valid allocation layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.set(LIVE.get() + layout.size() as i64);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.set(LIVE.get() - layout.size() as i64);
        // SAFETY: the caller supplies the pointer and layout of this allocation.
        unsafe { System.dealloc(ptr, layout) };
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

struct History {
    world: World,
    ops: Vec<Signed>,
}

impl History {
    fn push(&mut self, parents: &[OpId], intent: u64, payload: Payload) -> OpId {
        let mut op = self.world.get("c0").op.clone();
        op.parents = parents.iter().copied().collect();
        op.intent = IntentId::from_u64(intent);
        op.payload = payload;
        self.ops.push(signed(op, "D1"));
        self.ops.last().unwrap().id
    }

    fn last(&self) -> OpId {
        self.ops.last().unwrap().id
    }

    /// The last op, or nothing before the first.
    fn head(&self) -> Vec<OpId> {
        self.ops.last().map(|op| op.id).into_iter().collect()
    }

    fn key(&self, intent: u64) -> IntentKey {
        IntentKey {
            author: self.world.get("c0").op.author,
            intent: IntentId::from_u64(intent),
        }
    }

    fn undo(&mut self, intent: u64) -> OpId {
        let target = self.key(intent);
        let own = 1 << 40 | self.ops.len() as u64;
        self.push(&self.head(), own, Payload::Undo { target })
    }

    fn revert(&mut self, mut targets: Vec<OpId>) -> OpId {
        targets.sort_unstable();
        let own = 1 << 40 | self.ops.len() as u64;
        self.push(&self.head(), own, Payload::Revert { targets })
    }
}

fn create(name: String) -> Payload {
    Payload::Move(TreeMove {
        child: NodeRef::New(NodeKind::Doc),
        new_parent: NodeId::ROOT,
        name,
    })
}

fn rename(node: OpId, name: String) -> Payload {
    Payload::Move(TreeMove {
        child: NodeRef::Existing(NodeId(node.0)),
        new_parent: NodeId::ROOT,
        name,
    })
}

const SHAPES: [&str; 18] = [
    "flat",
    "chained",
    "long names",
    "short names",
    "many parents",
    "undone",
    "undone and redone",
    "renames",
    "an undone intent",
    "an intent undone once",
    "as many undos as moves",
    "undos side by side",
    "undos of eight moves",
    "undos in the worst order",
    "roots undone by one",
    "roots of one intent",
    "layers of undos",
    "layers of reverts",
];

fn history(shape: &str, n: usize) -> Vec<Signed> {
    let mut h = History {
        world: World::build(),
        ops: Vec::with_capacity(n),
    };
    let mut round: Vec<OpId> = vec![];
    for i in 0..n as u64 {
        let head = h.head();
        let name = format!("note {i}.md");
        match shape {
            "flat" => h.push(&[], i, create(name)),
            "chained" => h.push(&head, i, create(name)),
            "long names" => h.push(&[], i, create(format!("{i:0>250}"))),
            "short names" => h.push(&head, i, create("n".into())),
            // Rounds of 30 concurrent ops, each naming the round before.
            "many parents" => {
                let start = i as usize / 30 * 30;
                if start == i as usize {
                    round = h.ops[start.saturating_sub(30)..]
                        .iter()
                        .map(|o| o.id)
                        .collect();
                }
                h.push(&round, i, create(name))
            }
            // One in three creations.
            "undone" if i % 4 == 3 => h.undo(i - 2),
            "undone" => h.push(&head, i, create(name)),
            // Three creations, their undos, and one revert of the three.
            "undone and redone" => match i % 7 {
                0..3 => h.push(&head, i, create(name)),
                3..6 => h.undo(i - 3),
                _ => h.revert(h.ops[i as usize - 3..].iter().map(|o| o.id).collect()),
            },
            "renames" if i % 8 != 0 => {
                let node = h.ops[i as usize / 8 * 8].id;
                h.push(&head, i, rename(node, name))
            }
            "renames" => h.push(&head, i, create(name)),
            // One intent, undone by up to 12 ops, which all cover all of it.
            "an undone intent" if i as usize + (n / 4).min(12) >= n => h.undo(0),
            "an undone intent" => h.push(&head, 0, create(name)),
            "an intent undone once" if i as usize + 1 == n => h.undo(0),
            "an intent undone once" => h.push(&head, 0, create(name)),
            // The second half undoes the first, which is one intent: one
            // after the other, or all from the last move.
            "as many undos as moves" if i as usize >= n.div_ceil(2) => h.undo(0),
            "undos side by side" if i as usize >= n.div_ceil(2) => {
                let last = h.ops[n.div_ceil(2) - 1].id;
                let target = h.key(0);
                h.push(&[last], 1 << 40 | i, Payload::Undo { target })
            }
            "as many undos as moves" | "undos side by side" => h.push(&head, 0, create(name)),
            // The longest cover that is kept as a list.
            "undos of eight moves" if i >= 8 => h.undo(0),
            "undos of eight moves" => h.push(&head, 0, create(name)),
            // Eight moves, undos of all eight side by side, and a revert of
            // all undos. `worst_order` then moves the undos.
            "undos in the worst order" if i < 8 => h.push(&head, 0, create("n".into())),
            "undos in the worst order" if i as usize + 1 == n => {
                let undos: Vec<_> = h.ops[8..].iter().map(|op| op.id).collect();
                match undos.is_empty() {
                    true => h.undo(0),
                    false => {
                        round.clone_from(&undos);
                        let mut targets = undos;
                        targets.sort_unstable();
                        h.push(&round, 1 << 40 | i, Payload::Revert { targets })
                    }
                }
            }
            "undos in the worst order" => {
                let (last, target) = (h.ops[7].id, h.key(0));
                h.push(&[last], 1 << 40 | i, Payload::Undo { target })
            }
            // No undone move has a row in the tree, and these have no
            // parents either.
            "roots undone by one" if i as usize + 1 == n => {
                let moves: Vec<_> = h.ops.iter().map(|op| op.id).collect();
                let target = h.key(0);
                h.push(&moves, 1 << 40 | i, Payload::Undo { target })
            }
            "roots undone by one" => h.push(&[], 0, create(name)),
            // The most a charge exceeds the heap: nothing but moves.
            "roots of one intent" => h.push(&[], 0, create(format!("{i:x}"))),
            // One creation, undos in a line, and half as many reverts side
            // by side, each of all undos. With one revert more than a power
            // of two, the lists of reverts are half empty.
            "reverts side by side" if i == 0 => h.push(&[], 0, create("n".into())),
            "reverts side by side" if i as usize <= (n - 1) * 2 / 3 => h.undo(0),
            "reverts side by side" => {
                let undos = &h.ops[1..=(n - 1) * 2 / 3];
                let last = undos.last().unwrap().id;
                let mut targets: Vec<_> = undos.iter().map(|op| op.id).collect();
                targets.sort_unstable();
                h.push(&[last], 1 << 40 | i, Payload::Revert { targets })
            }
            // 12 parents each: the smallest set of two leaves. Undos of the
            // 12 creations before them, and reverts of the 12 ops before.
            "layers of undos" | "layers of reverts" => {
                let (at, row) = (i as usize, i as usize / 12);
                let before: Vec<_> = h.ops[(row * 12).saturating_sub(12)..row * 12]
                    .iter()
                    .map(|op| op.id)
                    .collect();
                let own = 1 << 40 | i;
                match (shape, row) {
                    (_, 0) => h.push(&[], i, create(name)),
                    ("layers of undos", _) if row % 2 == 0 => h.push(&before, i, create(name)),
                    ("layers of undos", _) | (_, 1) => {
                        let target = h.key(i - 12);
                        h.push(&before, own, Payload::Undo { target })
                    }
                    _ => {
                        let targets = vec![before[at % 12]];
                        h.push(&before, own, Payload::Revert { targets })
                    }
                }
            }
            _ => unreachable!(),
        };
        round = if shape == "many parents" {
            round
        } else {
            vec![h.last()]
        };
    }
    if shape == "undos in the worst order" && n > 9 {
        worst_order(&mut h.ops[8..n - 1]);
    }
    h.ops
}

/// The order of arrival that leaves the fewest entries in the nodes of a map
/// by ID: the six greatest first, then ascending blocks of six, descending
/// within each. Every full node then splits into six entries, which fill up
/// again, and five, which stay.
fn worst_order(ops: &mut [Signed]) {
    ops.sort_unstable_by_key(|op| op.id);
    let high = ops.len().min(6);
    ops.rotate_right(high);
    let (high, low) = ops.split_at_mut(high);
    high.reverse();
    low.chunks_mut(6).for_each(<[_]>::reverse);
}

/// The heads of a parent-closed list.
fn heads(ops: &[Signed]) -> Frontier {
    let named: std::collections::BTreeSet<_> =
        ops.iter().flat_map(|op| op.op.parents.iter()).collect();
    let heads = ops.iter().map(|op| op.id);
    heads.filter(|id| !named.contains(id)).collect()
}

/// Both bounds.
fn hold(charge: u64, heap: u64) -> bool {
    heap <= charge && charge <= 2_340 + 3 * heap
}

fn check(shape: &str, how: &str, n: usize, view: TreeView) {
    let charge = view.charge().unwrap();
    let before = live();
    drop(view);
    let freed = u64::try_from(before - live()).unwrap();
    let ratio = charge as f64 / freed as f64;
    println!("{shape}, {how}, {n} ops: charged {charge} B, freed {freed} B, {ratio:.3}");
    assert!(
        hold(charge, freed),
        "{shape}, {how}, {n} ops: charged {charge} B, freed {freed} B"
    );
}

/// `shapes` at `sizes`, loaded. The same view kept up to date from the
/// empty one, up to `stepped` ops, has the same charge and the same bounds.
fn bounds(shapes: &[&str], sizes: &[usize], stepped: usize) {
    for &shape in shapes {
        for &n in sizes {
            let ops = history(shape, n);
            let wires: Vec<_> = ops.iter().map(frame).collect();
            let wires: Vec<_> = wires.iter().map(Vec::as_slice).collect();
            let world = World::build();
            let dir = Directory::new();
            let mut store = Store::create(
                &dir.0,
                &descriptor(),
                repo("R1"),
                Options::default(),
                NO_TIME,
            )
            .unwrap();
            store.set_shadow_oracle(false);
            store.deliver(&frame(world.get("g1")), NO_TIME).unwrap();
            let reader = store.reader();
            let view = |heads: &Frontier| {
                let view = reader.tree_view(heads, BranchId::MAIN).unwrap();
                view.unwrap().0
            };
            let empty = view(&Frontier::default());
            let mut kept = view(&Frontier::default());
            let (charge, before) = (empty.charge(), live());
            drop(empty);
            // The empty view owns no heap: what it is charged is set aside.
            assert_eq!((charge, live()), (Some(2340), before));
            if n <= stepped {
                for wire in &wires {
                    let limits = Default::default();
                    let delivery = store
                        .deliver_product_slice(&[wire], limits, NO_TIME)
                        .unwrap();
                    let commit = delivery.commit.unwrap();
                    assert!(reader.update_tree(&mut kept, &commit).unwrap());
                }
            } else {
                store.test_ingest_history(&wires).unwrap();
            }
            let heads = heads(&ops);
            // The first load fills what the reader keeps of its own.
            drop(view(&heads));
            let loaded = view(&heads);
            assert_eq!(loaded.iter().count(), store.test_tree().iter().count());
            if n <= 1_024 {
                // The generated histories load without a store, and count the
                // targets by themselves: with the same result.
                let mut graph = Graph::of(&ops);
                let events = graph.events.clone();
                let bare = TreeView::test_loaded(&events, &mut graph);
                assert_eq!(bare.charge(), loaded.charge(), "{shape}, {n} ops");
                assert!(bare.nodes() == loaded.nodes(), "{shape}, {n} ops");
            }
            if n <= stepped {
                assert_eq!(kept.charge(), loaded.charge(), "{shape}, {n} ops");
                check(shape, "kept", n, kept);
            }
            check(shape, "loaded", n, loaded);
        }
    }
}

/// The log is a deque that doubles, so it is full at a power of two.
#[test]
fn tree_charge_bounds_what_is_freed() {
    bounds(&SHAPES, &[3, 8, 25, 256, 1_024], 25);
}

/// 129 reverts of 256 undos: both directions of the lists hold 3 MB.
#[test]
fn tree_charge_counts_the_lists_of_reverts() {
    bounds(&["reverts side by side"], &[8, 386], 25);
}

/// A graph of kernel events and its replay pasts. Nothing in
/// [`ReplayPast::contains`] allocates.
#[derive(Default)]
struct Graph {
    events: Vec<TreeEvent>,
    /// `past[i]`: which of the events before `i` are in its past.
    past: Vec<Vec<bool>>,
    index: HashMap<OpId, usize>,
}

impl Graph {
    fn push(&mut self, id: u64, parents: &[usize], intent: u64, op: TreeOp) {
        self.add(TreeEvent {
            id: OpId::from_u64(id),
            author: AUTHOR,
            intent: IntentId::from_u64(intent),
            parents: parents.iter().map(|&p| self.events[p].id).collect(),
            op,
        });
    }

    fn add(&mut self, event: TreeEvent) {
        let i = self.events.len();
        let mut past = vec![false; i];
        for id in event.parents.iter() {
            let p = self.index[id];
            past[p] = true;
            for (all, one) in past.iter_mut().zip(&self.past[p]) {
                *all |= one;
            }
        }
        self.past.push(past);
        self.index.insert(event.id, i);
        self.events.push(event);
    }

    /// The kernel events of a store's ops.
    fn of(ops: &[Signed]) -> Self {
        let mut graph = Self::default();
        for Signed { id, op, .. } in ops {
            graph.add(TreeEvent {
                id: *id,
                author: op.author,
                intent: op.intent,
                parents: op.parents.clone(),
                op: match &op.payload {
                    Payload::Move(change) => TreeOp::Move(change.clone()),
                    Payload::Undo { target } => TreeOp::Undo { target: *target },
                    Payload::Revert { targets } => TreeOp::Revert {
                        targets: targets.clone(),
                    },
                    _ => unreachable!(),
                },
            });
        }
        graph
    }

    /// The events in the past of an event with `parents` that `keep` takes.
    fn below(&self, parents: &[usize], keep: impl Fn(&TreeOp) -> bool) -> Vec<usize> {
        let inside = |i: usize| {
            parents
                .iter()
                .any(|&p| p == i || (i < p && self.past[p][i]))
        };
        let events = self.events.iter().enumerate();
        let kept = events.filter(|(i, e)| inside(*i) && keep(&e.op));
        kept.map(|(i, _)| i).collect()
    }
}

impl ReplayPast for Graph {
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        let (event, candidate) = (self.index[&event], self.index[&candidate]);
        Ok(candidate < event && self.past[event][candidate])
    }
}

const AUTHOR: ActorId = ActorId::from_u64(1);

/// The ID of the `i`th event. The orders fill the maps by ID in different
/// ways: ascending and descending leave six entries in a node, and the last
/// one five ([`worst_order`]).
fn id(order: u8, i: u64) -> u64 {
    const FIRST: u64 = 1 << 32;
    match order % 4 {
        0 => FIRST + i,
        1 => 2 * FIRST - i,
        2 => FIRST + (i.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 16),
        _ if i < 6 => 2 * FIRST - i,
        _ => FIRST + (i - 6) / 6 * 6 + 5 - (i - 6) % 6,
    }
}

/// Runs `f` and adds what it allocated and did not free to `held`.
fn holding<T>(held: &mut u64, f: impl FnOnce() -> T) -> T {
    let before = live();
    let result = f();
    *held = held.checked_add_signed(live() - before).unwrap();
    result
}

/// One step of a generated history: what it does, and three choices.
type Step = (u8, u16, u16, u16);

/// What most steps of a generated history do, so that some histories come
/// near to the bound of each term.
#[derive(Clone, Copy, Debug)]
struct Bias {
    /// The order of the IDs ([`id`]).
    order: u8,
    /// Creations alone, without parents, each an intent of its own.
    flat: bool,
    /// The kind of 31 steps in 32, if any.
    kind: Option<u8>,
    /// Whether every step has many parents.
    wide: bool,
    /// Whether the history opens with eight moves of one intent, the longest
    /// cover that is kept as a list, and an `Undo` of it, and ends with a
    /// `Revert` of the control ops before.
    listed: bool,
}

const FLAT: Bias = Bias {
    order: 0,
    flat: true,
    kind: None,
    wide: false,
    listed: false,
};

fn bias() -> impl Strategy<Value = Bias> {
    let kind = prop::option::of(0u8..8);
    (0u8..4, any::<bool>(), kind, any::<bool>(), any::<bool>()).prop_map(
        |(order, flat, kind, wide, listed)| Bias {
            order,
            flat,
            kind,
            wide,
            listed: listed && !flat,
        },
    )
}

/// Extends `graph` by the event of one step. A choice that has nothing to act
/// on is a creation.
fn extend(graph: &mut Graph, bias: Bias, (kind, a, b, c): Step) {
    let Bias { order, flat, .. } = bias;
    let n = graph.events.len();
    // A step of the most frequent kind takes the choice that holds the most
    // for its charge: the opening's intent, or the newest control op.
    let (kind, usual) = match bias.kind {
        _ if bias.listed && n < 9 => (5 * u8::from(n == 8), true),
        Some(most) if kind >= 8 => (most, true),
        _ => (kind % 8, false),
    };
    let (a, b, c) = (a as usize, b as usize, c as usize);
    let parents: Vec<usize> = match n {
        0 => vec![],
        _ if flat => vec![],
        _ if bias.listed && n < 9 => vec![n - 1],
        _ if bias.wide => (n.saturating_sub(12)..n).collect(),
        _ if a % 8 == 0 => vec![],
        // Up to 40 of the newest, or the newest alone.
        _ if a % 8 == 1 => (n.saturating_sub(1 + b % 40)..n).collect(),
        _ if a % 8 == 2 => vec![b % n],
        _ => vec![n - 1],
    };
    let of = |found: &[usize], pick: usize| (!found.is_empty()).then(|| found[pick % found.len()]);
    let node = |i: usize| NodeId(graph.events[i].id.0);
    let moves = graph.below(&parents, |op| matches!(op, TreeOp::Move(_)));
    let created = graph.below(
        &parents,
        |op| matches!(op, TreeOp::Move(m) if matches!(m.child, NodeRef::New(_))),
    );
    let controls = graph.below(&parents, |op| !matches!(op, TreeOp::Move(_)));
    let name = "n".repeat(1 + if flat { 0 } else { c % 400 });
    let new_parent = match of(&created, b) {
        Some(i) if c % 3 == 0 => node(i),
        _ => NodeId::ROOT,
    };
    let creation = TreeOp::Move(TreeMove {
        child: NodeRef::New(NodeKind::Doc),
        new_parent,
        name: name.clone(),
    });
    let op = match kind {
        _ if flat => creation,
        3 | 4 => of(&created, c).map_or(creation, |i| {
            TreeOp::Move(TreeMove {
                child: NodeRef::Existing(node(i)),
                new_parent,
                name,
            })
        }),
        5 | 6 => of(&moves, if usual && bias.listed { 0 } else { b }).map_or(creation, |i| {
            let intent = graph.events[i].intent;
            let author = AUTHOR;
            TreeOp::Undo {
                target: IntentKey { author, intent },
            }
        }),
        7 if !controls.is_empty() => {
            // The newest, another one, or every one from some place on.
            let (last, some) = (controls.len() - 1, b % controls.len());
            let targets = match c % 8 {
                _ if usual => last..=last,
                0..5 => last..=last,
                5 | 6 => some..=some,
                _ => some..=last,
            };
            let ids = controls[targets].iter().map(|&i| graph.events[i].id);
            let mut targets: Vec<OpId> = ids.collect();
            targets.sort_unstable();
            TreeOp::Revert { targets }
        }
        _ => creation,
    };
    // One of a few intents, or its own, in the order of the IDs.
    let own = id(order, n as u64);
    let intent = match n {
        0..8 if bias.listed => 0,
        _ if flat || bias.listed || c % 4 >= 2 => own,
        _ => c as u64 % 5,
    };
    graph.push(own, &parents, intent, op);
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 2_000,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]
    /// Creations, renames, moves, undos and reverts, applied one by one to a
    /// loaded view, with clones between them. After every step, what the view
    /// holds is within both bounds. Nothing is dropped to measure it, since a
    /// clone holds less than its source.
    #[test]
    fn tree_charge_bounds_generated_histories(
        bias in bias(),
        loaded in 0usize..200,
        steps in prop::collection::vec(any::<Step>(), 1..260),
    ) {
        let mut graph = Graph::default();
        for &step in &steps {
            extend(&mut graph, bias, step);
        }
        if bias.listed {
            extend(&mut graph, bias, (7, 3, 0, 7));
        }
        let events = graph.events.clone();
        let (first, rest) = events.split_at(loaded.min(events.len()));
        let mut held = 0;
        let mut view = holding(&mut held, || TreeView::test_loaded(first, &mut graph));
        prop_assert!(hold(view.charge().unwrap(), held), "loaded: {held} B");
        for (i, event) in rest.iter().enumerate() {
            // A clone takes the view's place about once in 40 steps.
            if steps.get(first.len() + i).is_some_and(|step| step.3 % 40 == 7) {
                let mut of_clone = 0;
                let clone = holding(&mut of_clone, || view.clone());
                holding(&mut held, || drop(std::mem::replace(&mut view, clone)));
                prop_assert_eq!(held, 0, "the accounting");
                held = of_clone;
                let charge = view.charge().unwrap();
                prop_assert!(hold(charge, held), "clone: {charge} B for {held} B");
            }
            holding(&mut held, || view.test_apply(event, &mut graph));
            let charge = view.charge().unwrap();
            prop_assert!(hold(charge, held), "{event:?}: {charge} B for {held} B");
        }
        holding(&mut held, || drop(view));
        prop_assert_eq!(held, 0, "the accounting");
    }
}

/// A clone's log is full, so the next move doubles it from the length and not
/// from a power of two. The second Codex review's case is the clone of 127.
#[test]
fn tree_charge_follows_a_clone_that_grows() {
    for order in 0..4 {
        for n in (1..=40).chain(
            [6, 7, 8, 9, 10]
                .into_iter()
                .flat_map(|k| (1 << k) - 1..=(1 << k) + 1),
        ) {
            let mut graph = Graph::default();
            for _ in 0..n + 3 {
                extend(&mut graph, Bias { order, ..FLAT }, (0, 0, 0, 0));
            }
            let events = graph.events.clone();
            let view = TreeView::test_loaded(&events[..n], &mut graph);
            let mut held = 0;
            let mut clone = holding(&mut held, || view.clone());
            for event in &events[n..] {
                assert!(hold(clone.charge().unwrap(), held), "{n} moves: {held} B");
                holding(&mut held, || clone.test_apply(event, &mut graph));
            }
            let charge = clone.charge().unwrap();
            assert!(hold(charge, held), "{n} moves: {charge} B for {held} B");
        }
    }
}

/// The map of placed nodes keeps its last leaf when the last node goes, so
/// the bound for a map counts every move there was, not the nodes there are.
#[test]
fn tree_charge_covers_an_emptied_map() {
    let mut graph = Graph::default();
    extend(&mut graph, FLAT, (0, 0, 0, 0));
    let target = IntentKey {
        author: AUTHOR,
        intent: graph.events[0].intent,
    };
    graph.push(id(0, 1), &[0], 9, TreeOp::Undo { target });
    let events = graph.events.clone();
    let (mut live, mut loaded) = (0, 0);
    let view = holding(&mut live, || {
        let mut view = TreeView::test_loaded(&events[..1], &mut graph);
        view.test_apply(&events[1], &mut graph);
        view
    });
    let other = holding(&mut loaded, || TreeView::test_loaded(&events, &mut graph));
    assert_eq!(view.iter().count(), 0);
    assert_eq!(view.charge(), other.charge());
    // One leaf of 11 IDs and entries, with its header.
    assert!(live > loaded, "live {live} B, loaded {loaded} B");
    assert!(hold(view.charge().unwrap(), live));
    assert!(hold(other.charge().unwrap(), loaded));
}

#[test]
#[ignore = "16,384 ops in 18 shapes and 100,000 in two"]
fn tree_charge_bounds_what_is_freed_at_100k() {
    bounds(&SHAPES, &[2_050, 16_384], 0);
    bounds(&["flat", "chained"], &[100_000], 0);
}
