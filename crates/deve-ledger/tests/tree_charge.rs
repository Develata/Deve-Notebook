//! A tree view's charge against the heap its drop frees
//! (`docs/work/2-p5.md`, "The tree's own charge"): never below it, and at
//! most twice it, but for the two states named there: the empty view, and
//! moves without parents that are all undone.
//!
//! The shapes and sizes here are not those of the fit, which counted bare
//! kernel trees; these views come out of a store. One test runs at a time,
//! so nothing else allocates in a window.
#![cfg(all(feature = "store", feature = "testkit"))]
#![allow(unsafe_code)]

extern crate deve_ledger as reference_crate;
mod common;
mod harness;
mod persistent;
mod support;

use deve_ledger::store::{Options, Store, TreeView};
use deve_model::{
    BranchId, Frontier, IntentId, IntentKey, NodeId, NodeKind, NodeRef, OpId, Payload, TreeMove,
};
use harness::{descriptor, frame, signed};
use persistent::{Directory, NO_TIME};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use support::{Signed, World, repo};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: allocation and deallocation forward the pointer/layout contracts
// unchanged to System. The inherited zeroing and resizing methods use them.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller supplies a valid allocation layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size(), Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller supplies the pointer and layout of this allocation.
        unsafe { System.dealloc(ptr, layout) };
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;
static ALONE: Mutex<()> = Mutex::new(());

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

const SHAPES: [&str; 17] = [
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

fn check(shape: &str, how: &str, n: usize, view: TreeView) {
    let charge = view.charge().unwrap();
    let before = LIVE.load(Relaxed);
    drop(view);
    let freed = before.checked_sub(LIVE.load(Relaxed)).unwrap() as u64;
    let ratio = charge as f64 / freed as f64;
    println!("{shape}, {how}, {n} ops: charged {charge} B, freed {freed} B, {ratio:.3}");
    let most = if shape == "roots undone by one" { 3 } else { 2 };
    assert!(
        freed <= charge && charge <= most * freed,
        "{shape}, {how}, {n} ops: charged {charge} B, freed {freed} B"
    );
}

/// `shapes` at `sizes`, loaded. The same view kept up to date from the
/// empty one, up to `live` ops, has the same charge and the same bounds.
fn bounds(shapes: &[&str], sizes: &[usize], live: usize) {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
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
            let (charge, before) = (empty.charge(), LIVE.load(Relaxed));
            drop(empty);
            // The empty view owns no heap: what it is charged is set aside.
            assert_eq!((charge, LIVE.load(Relaxed)), (Some(2340), before));
            if n <= live {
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
            if n <= live {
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

#[test]
#[ignore = "16,384 ops in 17 shapes and 100,000 in two"]
fn tree_charge_bounds_what_is_freed_at_100k() {
    bounds(&SHAPES, &[2_050, 16_384], 0);
    bounds(&["flat", "chained"], &[100_000], 0);
}
