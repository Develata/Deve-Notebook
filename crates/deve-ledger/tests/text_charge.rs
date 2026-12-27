//! A text replica's charge against the heap its drop frees, for the views
//! and the judging replicas of a real store (D106): never below it, and
//! above it only by the estimates of the kernel's maps.
//!
//! A judging replica can only be taken out of the store with
//! `store-metrics`. Its tests are in the module `judging` and are compiled
//! with that feature alone; without it this file checks the views.
//!
//! `deve-crdt`'s own tests hold every part of the sum exactly. These hold
//! that the store charges the value it keeps, at the time it keeps it:
//! loaded, updated commit by commit, cloned and grown on, after a refused
//! op and after a trial that was rolled back. A view is kept here by the
//! test; the total that a cache of views keeps is not tested here.
#![cfg(all(feature = "store", feature = "testkit"))]

extern crate deve_ledger as reference_crate;
#[path = "common/allocations.rs"]
mod allocations;
mod common;
#[path = "text_charge/covers.rs"]
mod covers;
mod harness;
mod persistent;
mod support;

use deve_crdt::text::ChangeSink;
use deve_ledger::store::{CommitInfo, Options, Store, TextView};
use deve_ledger::{Response, State};
use deve_model::{BranchId, DocId, Frontier, IntentId, IntentKey, OpId, Payload};
use harness::{descriptor, frame, insert, node, text_op};
use persistent::{Directory, NO_TIME};
use support::{Signed, World, repo};

struct Ignore;
impl ChangeSink for Ignore {
    fn insert(&mut self, _: u32, _: OpId, _: u32, _: u32) {}
    fn delete(&mut self, _: u32, _: u32) {}
}

const SHAPES: [&str; 9] = [
    "appends",
    "scattered inserts",
    "words and deletes",
    "an intent of many ops",
    "an undone intent",
    "typing and undos",
    "undos of the first op",
    "two open branches",
    "branches and merges",
];

/// `n` ops on the document of `c0`, after `t0` ("ab").
fn history(world: &World, shape: &str, n: usize) -> Vec<Signed> {
    let mut ops: Vec<Signed> = Vec::with_capacity(n);
    let mut heads = vec![world.id("t0")];
    // Visible characters where the position depends on them.
    let mut len = 2;
    for i in 0..n as u64 {
        let own = 1_000 + i;
        let undo = |intent| Payload::Undo {
            target: IntentKey {
                author: world.get("t0").op.author,
                intent: IntentId::from_u64(intent),
            },
        };
        let (parents, intent, payload) = match shape {
            "appends" => {
                len += 1;
                (heads.clone(), own, insert(len - 1, "x"))
            }
            "scattered inserts" => {
                len += 1;
                let pos = (i * 0x9E37_79B1 % u64::from(len)) as u32;
                (heads.clone(), own, insert(pos, "x"))
            }
            "words and deletes" if i % 3 == 2 => {
                len -= 4;
                (heads.clone(), own, Payload::Delete { pos: 1, len: 4 })
            }
            "words and deletes" => {
                len += 6;
                (heads.clone(), own, insert(len / 2 - 3, "seven "))
            }
            "an intent of many ops" => (heads.clone(), 1_000, insert(1, "x")),
            // The first half is one intent; the rest undoes all of it.
            "an undone intent" if i >= (n as u64).div_ceil(2) => {
                (heads.clone(), 1 << 40 | i, undo(1_000))
            }
            "an undone intent" => (heads.clone(), 1_000, insert(0, "x")),
            "typing and undos" if i % 2 == 1 => (heads.clone(), 1 << 40 | i, undo(own - 1)),
            "undos of the first op" if i % 2 == 1 => (heads.clone(), 1 << 40 | i, undo(1_000)),
            "typing and undos" | "undos of the first op" => (heads.clone(), own, insert(0, "x")),
            // The odd ops make one branch, the even ones the other.
            "two open branches" => {
                let parent = i
                    .checked_sub(2)
                    .map_or(world.id("t0"), |k| ops[k as usize].id);
                (vec![parent], own, insert((i % 3) as u32, "x"))
            }
            // Eight ops a round: five on two branches, a merge, an undo of
            // an op of one branch, and one more.
            "branches and merges" => {
                let round = (i / 8 * 8) as usize;
                let start = round.checked_sub(1).map_or(world.id("t0"), |k| ops[k].id);
                let at = |k: usize| ops[round + k].id;
                match i % 8 {
                    0 | 1 => (vec![start], own, insert((i % 2) as u32, "ab")),
                    k @ 2..5 => (vec![at(k as usize - 2)], own, insert(1, "c")),
                    5 => (vec![at(3), at(4)], own, insert(2, "d")),
                    6 => (vec![at(5)], 1 << 40 | i, undo(own - 3)),
                    _ => (vec![at(6)], own, insert(0, "e")),
                }
            }
            _ => unreachable!(),
        };
        let op = text_op(world, "c0", payload, &parents, &[], intent);
        heads = vec![op.id];
        ops.push(op);
    }
    ops
}

/// The heads of a parent-closed list after `t0`.
fn heads(world: &World, ops: &[Signed]) -> Frontier {
    let named: std::collections::BTreeSet<_> =
        ops.iter().flat_map(|op| op.op.parents.iter()).collect();
    let ids = [world.id("t0")].into_iter().chain(ops.iter().map(|o| o.id));
    ids.filter(|id| !named.contains(id)).collect()
}

fn freed<T>(value: T) -> u64 {
    let before = allocations::snapshot().live;
    drop(value);
    before.wrapping_sub(allocations::snapshot().live) as u64
}

/// `charge` against what dropping `value` frees. A view lives in a box in
/// the cache, and so does a judging replica: `value` is that box.
fn check<T>(case: &str, charge: u64, value: Box<T>) {
    let freed = freed(value);
    println!(
        "{case}: charged {charge} B, freed {freed} B, {:.3}",
        charge as f64 / freed as f64
    );
    assert!(freed <= charge, "{case}: {charge} B under {freed} B");
    // For these shapes, which have one author. It bounds no other input:
    // what a charge can be above is each map's own error, and `deve-crdt`'s
    // tests hold the maps to that (`egwalker/heap.rs`).
    assert!(
        charge <= freed + freed / 4 + 1_000,
        "{case}: {charge} B for {freed} B"
    );
}

fn check_view(case: &str, view: TextView) {
    let view = Box::new(view);
    check(case, view.charge().unwrap(), view);
}

/// Each visible character by its insert and offset. Two replicas of one
/// version can cut the same characters into other runs.
fn characters(view: &TextView) -> Vec<(OpId, u32)> {
    let runs = view.visible_runs();
    runs.flat_map(|(id, from, len)| (from..from + len).map(move |i| (id, i)))
        .collect()
}

/// `answers` admit `n` new ops.
fn admitted(answers: &[Response], n: usize, case: &str) {
    assert_eq!(answers.len(), n, "{case}");
    for answer in answers {
        assert_eq!(answer, &Response::New(State::Admitted), "{case}");
    }
}

/// Delivers one op as a host does, with its commit's information captured.
/// The judging replica it was judged on is then resident.
fn deliver(store: &mut Store, doc: DocId, wire: &[u8], case: &str) -> CommitInfo {
    let slice = store.deliver_product_slice(&[wire], Default::default(), NO_TIME);
    let slice = slice.unwrap();
    admitted(&slice.responses, 1, case);
    let resident = store.test_hot().iter().any(|(kept, _)| *kept == doc);
    assert!(resident, "{case}: no judging replica after a product slice");
    slice.commit.unwrap()
}

fn create(dir: &Directory, world: &World) -> Store {
    let options = Options {
        replica_budget: u64::MAX,
        ..Options::default()
    };
    let mut store = Store::create(&dir.0, &descriptor(), repo("R1"), options, NO_TIME).unwrap();
    store.set_shadow_oracle(false);
    for name in ["g1", "c0", "t0"] {
        let answer = store.deliver(&frame(world.get(name)), NO_TIME).unwrap();
        admitted(&[answer], 1, name);
    }
    store
}

/// Every shape at `sizes`: the loaded view and its clone, and up to `live`
/// ops also a view and a clone of it that were kept up to date, the clone
/// from the middle on. The kept ones show what the loaded one shows.
fn bounds(sizes: &[usize], live: usize) {
    let world = World::build();
    let doc = node(&world, "c0");
    for shape in SHAPES {
        for &n in sizes {
            let ops = history(&world, shape, n);
            let wires: Vec<_> = ops.iter().map(frame).collect();
            let dir = Directory::new();
            let mut store = create(&dir, &world);
            let reader = store.reader();
            let view = |heads: &Frontier| {
                let view = reader.text_view(doc, heads, BranchId::MAIN).unwrap();
                view.unwrap().0
            };
            let case = |how: &str| format!("{shape}, {n} ops, {how}");
            let mut kept = Vec::new();
            if n <= live {
                kept.push(view(&[world.id("t0")].into()));
                for (i, wire) in wires.iter().enumerate() {
                    let commit = deliver(&mut store, doc, wire, &case("live"));
                    if i == n / 2 {
                        kept.push(kept[0].clone());
                    }
                    for view in &mut kept {
                        assert!(reader.update_text(view, &commit, &mut Ignore).unwrap());
                    }
                }
            } else {
                let wires: Vec<_> = wires.iter().map(Vec::as_slice).collect();
                let answers = store.test_ingest_history(&wires).unwrap();
                admitted(&answers, n, &case("one batch"));
            }
            let loaded = view(&heads(&world, &ops));
            for (view, how) in kept.into_iter().zip(["kept", "kept, a clone grown on"]) {
                assert_eq!(characters(&view), characters(&loaded), "{}", case(how));
                assert_eq!(view.text(), loaded.text(), "{}", case(how));
                check_view(&case(how), view);
            }
            check_view(&case("a clone"), loaded.clone());
            check_view(&case("loaded"), loaded);
        }
    }
}

/// Where the arrays double from 4 on, and between.
#[test]
fn text_charge_bounds_what_is_freed() {
    bounds(&[1, 4, 5, 25, 64, 300], 64);
}

#[test]
#[ignore = "4,095 to 16,385 ops in nine shapes"]
fn text_charge_bounds_what_is_freed_at_16k() {
    bounds(&[1_024, 4_094, 4_097, 16_385], 0);
}

#[cfg(feature = "store-metrics")]
mod judging {
    use super::*;
    use deve_ledger::store::codec::RequestKey;
    use deve_ledger::store::{ReceiptState, Settlement};
    use support::key;

    /// The judging replica the store keeps for `doc`, taken out of it.
    pub(super) fn check_judge(case: &str, store: &mut Store, doc: DocId) {
        let kept = store.test_hot().iter().find(|(d, _)| *d == doc).unwrap().1;
        let judge = Box::new(store.metrics_take_replica(doc).unwrap().unwrap());
        assert_eq!(judge.charge(), Some(kept), "{case}");
        check(case, kept, judge);
    }

    /// Every shape at `sizes`, delivered op by op up to `live` ops, as a host
    /// does, and in one transaction above.
    fn bounds(sizes: &[usize], live: usize) {
        let world = World::build();
        let doc = node(&world, "c0");
        for shape in SHAPES {
            for &n in sizes {
                let ops = history(&world, shape, n);
                let wires: Vec<_> = ops.iter().map(frame).collect();
                let wires: Vec<_> = wires.iter().map(Vec::as_slice).collect();
                let dir = Directory::new();
                let mut store = create(&dir, &world);
                let case = format!("{shape}, {n} ops, judging");
                if n <= live {
                    for wire in wires {
                        deliver(&mut store, doc, wire, &case);
                    }
                } else {
                    let answers = store.test_ingest_history(&wires).unwrap();
                    admitted(&answers, n, &case);
                }
                check_judge(&case, &mut store, doc);
            }
        }
    }

    #[test]
    fn judging_charge_bounds_what_is_freed() {
        bounds(&[1, 4, 5, 25, 64, 300], 64);
    }

    #[test]
    #[ignore = "4,095 to 16,385 ops in nine shapes"]
    fn judging_charge_bounds_what_is_freed_at_16k() {
        bounds(&[1_024, 4_094, 4_097, 16_385], 0);
    }

    /// The state with open branches stays with the replica when an op is
    /// refused; a trial that is rolled back drops the replica, and the next op
    /// loads it again.
    #[test]
    fn judging_charge_holds_after_a_refusal_and_a_rollback() {
        let world = World::build();
        let doc = node(&world, "c0");
        for shape in SHAPES {
            let dir = Directory::new();
            let mut store = create(&dir, &world);
            let ops = history(&world, shape, 60);
            for op in &ops {
                deliver(&mut store, doc, &frame(op), shape);
            }
            for (i, parent) in [ops[20].id, ops[59].id, world.id("t0")].iter().enumerate() {
                let bad = text_op(&world, "c0", insert(9_999, "x"), &[*parent], &[], 5_000);
                let answer = store.deliver(&frame(&bad), NO_TIME).unwrap();
                assert!(
                    matches!(answer, Response::New(State::Rejected(_))),
                    "{shape}: {answer:?}"
                );
                store.test_check_hot().unwrap();
                check_judge(&format!("{shape}, refused {i}"), &mut store, doc);
                let good = text_op(
                    &world,
                    "c0",
                    insert(0, "x"),
                    &[*parent],
                    &[],
                    6_000 + i as u64,
                );
                deliver(&mut store, doc, &frame(&good), shape);
            }
            let good = text_op(&world, "c0", insert(0, "y"), &[ops[59].id], &[], 7_000);
            let request = RequestKey {
                creating_key: key("D1"),
                request_id: [1; 16],
            };
            let frames = [&frame(&good)[..], b"refused"];
            let answer = store
                .settle_signed_entry(request, repo("R1"), [1; 32], &frames, NO_TIME)
                .unwrap();
            assert!(
                matches!(&answer, Settlement::Receipt(r) if matches!(r.state, ReceiptState::Rejected { .. })),
                "{answer:?}"
            );
            assert!(store.test_hot().is_empty(), "the trial's replica is gone");
            deliver(&mut store, doc, &frame(&good), shape);
            store.test_check_hot().unwrap();
            check_judge(&format!("{shape}, rolled back"), &mut store, doc);
        }
    }
}
