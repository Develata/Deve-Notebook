//! `heap_bytes` against the allocator: the map estimates on their own, then
//! every other part exactly.
#![allow(unsafe_code)]

use super::super::doc::{Doc, Edit};
use super::super::store::{CHUNK, Chunked};
use super::super::{EgWalkerText, TextReplica};
use super::*;
use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Counting;

thread_local! {
    static LIVE: Cell<isize> = const { Cell::new(0) };
}

// SAFETY: both methods forward the pointer and layout contracts unchanged
// to System; the inherited ones use them. The counter is this thread's
// own, needs no allocation and has no destructor.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller supplies a valid allocation layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.set(LIVE.get() + layout.size() as isize);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.set(LIVE.get() - layout.size() as isize);
        // SAFETY: the caller supplies the pointer and its layout.
        unsafe { System.dealloc(ptr, layout) };
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The bytes that dropping `value` frees on this thread.
fn freed<T>(value: T) -> usize {
    let before = LIVE.get();
    drop(value);
    usize::try_from(before - LIVE.get()).expect("a drop frees")
}

#[test]
fn heap_of_a_vec_is_exact() {
    for n in [0, 1, 4, 5, 100] {
        let v: Vec<u64> = (0..n).collect();
        let want = vec(&v);
        assert_eq!(freed(v), want);
    }
}

/// Ascending, descending and scattered keys, then removals down to an
/// empty map, and a clone at each step.
#[test]
fn heap_of_a_btree_map_is_bounded() {
    fn check<K: Copy + Ord, V: Copy>(map: &BTreeMap<K, V>, node: usize) {
        let bound = btree_map(map);
        let held = freed(map.clone());
        assert!(held <= bound, "{} entries: {held} > {bound}", map.len());
        assert!(
            10 * bound <= 24 * held + 20 * node,
            "{} entries: {bound} against {held}",
            map.len()
        );
    }
    fn shapes<V: Copy>(value: V, node: usize) {
        for step in [1u64, 1_000_003, 0x9E37_79B9_7F4A_7C15] {
            let mut map = BTreeMap::new();
            let key = |i: u64| [i.wrapping_mul(step), i];
            for i in 0..3_000 {
                map.insert(key(i), value);
                check(&map, node);
            }
            for i in (0..3_000).rev().filter(|i| i % 7 != 0) {
                map.remove(&key(i));
                check(&map, node);
            }
            for i in 0..3_000 {
                map.remove(&key(i));
            }
            // The map itself, not a clone: it may keep its root.
            let bound = btree_map(&map);
            assert!(freed(map) <= bound);
        }
    }
    // Ascending keys leave six entries in a leaf and seven children under an
    // inner node. Without one key of each leaf the leaves are at their least,
    // and 3% of the bound is left. Without a leaf of each seven the inner
    // nodes are at theirs too, and 1% is left.
    let least = |inner: bool, percent| {
        let mut map = BTreeMap::new();
        for i in 0..9_800u64 {
            map.insert([i, i], 0u32);
        }
        for i in (0..9_800).filter(|i| i % 7 == 0 || inner && i % 49 < 7) {
            map.remove(&[i, i]);
        }
        check(&map, 232);
        let (bound, held) = (btree_map(&map), freed(map));
        assert!(held <= bound, "{held} > {bound}");
        assert!(100 * bound < percent * held, "{bound} against {held}");
    };
    least(false, 104);
    least(true, 101);
    shapes(0u32, 232);
    shapes([0u64; 4], 544);
}

#[test]
fn heap_of_a_hash_map_is_bounded() {
    for n in (0..200).chain([448, 449, 7_168, 7_169, 50_000]) {
        let mut map = HashMap::new();
        for i in 0..n {
            map.insert((i as u32, [i as u64; 2]), 0u32);
        }
        for map in [map.clone(), map] {
            let bound = hash_map(&map);
            let held = freed(map);
            assert!(
                held <= bound && bound <= held + 23,
                "{n} entries: {bound} against {held}"
            );
        }
    }
}

/// Drops `text`, maps first: the maps free at most their estimate, the map
/// of intents at most 23 bytes less, and everything else exactly what
/// `heap_bytes` counts for it. So a part left out of the sum fails here
/// whenever it holds a byte.
fn audit(mut text: EgWalkerText, case: &str) {
    let claimed = text.heap_bytes();
    let mut estimates = 0;
    let mut take = |estimate: usize, held: usize| {
        assert!(held <= estimate, "{case}: a map of {held} > {estimate}");
        estimates += estimate;
        estimate - held
    };
    let (authors, intents) = text.store.take_maps();
    take(btree_map(&authors), freed(authors));
    let above = take(hash_map(&intents), freed(intents));
    assert!(above <= 23, "{case}: the map of intents, {above} above");
    for walker in text.walker.iter_mut().chain(&mut text.retained) {
        let (keys, stops) = walker.take_maps();
        take(btree_map(&keys), freed(keys));
        take(btree_map(&stops), freed(stops));
    }
    assert_eq!(
        (freed(text) + estimates) as u64,
        claimed,
        "{case}: freed, against heap_bytes"
    );
}

/// One writer's history, each op after the one before.
struct Line {
    text: EgWalkerText,
    head: Option<OpId>,
    ops: u64,
}

impl Line {
    fn new() -> Self {
        Self {
            text: EgWalkerText::new(),
            head: None,
            ops: 0,
        }
    }

    fn event(&self, parents: Frontier, intent: u64, op: TextOp) -> TextEvent {
        TextEvent {
            id: OpId::from_u64(self.ops + 1),
            author: ActorId::from_u64(1),
            intent: IntentId::from_u64(intent),
            text_parents: parents,
            auth_deps: Frontier::root(),
            op,
        }
    }

    fn push(&mut self, intent: u64, op: TextOp) {
        let event = self.event(self.head.into_iter().collect(), intent, op);
        self.text.apply(&event).unwrap();
        self.head = Some(event.id);
        self.ops += 1;
    }

    fn insert(&mut self, pos: u32) {
        let text = "x".into();
        self.push(self.ops, TextOp::Insert { pos, text });
    }

    fn undo(&mut self, intent: u64) {
        let target = IntentKey {
            author: ActorId::from_u64(1),
            intent: IntentId::from_u64(intent),
        };
        self.push(1 << 40 | self.ops, TextOp::Undo { target });
    }
}

/// Around every doubling, and where the first and the second chunk fill.
/// The clones grow on: one's last chunk starts at its length, which is no
/// power of two, and has to end at `CHUNK`.
#[test]
fn heap_is_exact_where_a_capacity_grows() {
    let chunk = CHUNK as u64;
    let mut sizes: Vec<u64> = (2..=13).flat_map(|k| [1 << k, (1 << k) + 1]).collect();
    sizes.extend([0, 1, 49, 97, 193, 385, 769, 3_073, 6_145]);
    let mut line = Line::new();
    let mut clones = Vec::new();
    for n in 0..=2 * chunk + 1 {
        if sizes.contains(&n) {
            audit(line.text.clone(), &format!("a clone at {n}"));
        }
        if [3, 100, 2_500, chunk - 1, chunk, chunk + 700].contains(&n) {
            clones.push((n, line.text.clone()));
        }
        for (from, clone) in &mut clones {
            if n > *from && (sizes.contains(&n) || n == 2 * *from + 1) {
                audit(clone.clone(), &format!("a clone's clone, {from} to {n}"));
            }
        }
        let event = line.event(
            line.head.into_iter().collect(),
            n,
            TextOp::Insert {
                // Every second one breaks the run, so the document grows.
                pos: if n % 2 == 0 { 0 } else { n as u32 },
                text: "x".into(),
            },
        );
        for (_, clone) in &mut clones {
            clone.apply(&event).unwrap();
        }
        line.text.apply(&event).unwrap();
        line.head = Some(event.id);
        line.ops += 1;
    }
    // Two full chunks of a real replica, each walked.
    line.text.check_invariants().unwrap();
    for (from, clone) in clones {
        audit(clone, &format!("a clone grown from {from}"));
    }
    audit(line.text, "the original");
}

/// The originals, not clones, at each doubling of a short history.
#[test]
fn heap_is_exact_for_each_length() {
    for n in 0..150 {
        let mut line = Line::new();
        for i in 0..n {
            line.insert((i * 7 % (i + 1)) as u32);
        }
        audit(line.text, &format!("{n} inserts"));
    }
}

/// The covers of two intents undone again and again, one of 200 ops, known
/// by its ends, and one of 60, in lists; with the state the last undo keeps,
/// and the same history after a primary op has dropped it.
#[test]
fn heap_is_exact_with_covers_and_a_retained_state() {
    let undone = || {
        let mut line = Line::new();
        for i in 0..200 {
            let text = "abc".into();
            line.push(7, TextOp::Insert { pos: i / 2, text });
        }
        for i in 0..60 {
            let text = "d".into();
            line.push(8, TextOp::Insert { pos: i, text });
        }
        for _ in 0..50 {
            line.undo(7);
            line.undo(8);
        }
        line
    };
    let line = undone();
    assert_eq!(line.text.store.ctl_pool_len(), 50 * (2 + 60));
    assert!(line.text.retained.is_some() && line.text.walker.is_none());
    let kept = line.text.heap_bytes();
    audit(line.text, "retained");
    let mut line = undone();
    line.insert(0);
    assert!(line.text.retained.is_none());
    assert!(line.text.heap_bytes() < kept);
    audit(line.text, "dropped");
}

/// A clone that goes on with undos. What it keeps starts at its length:
/// after `n` undos the pool of the lists holds `2n` entries, or `60n`. Each
/// clone passes its next two doublings, and is dropped itself, not cloned
/// again, since a clone has no spare room.
#[test]
fn heap_is_exact_in_a_clone_that_goes_on_with_undos() {
    for (intents, stored) in [(1, 2), (2, 60)] {
        for undos in [0, 1, 2, 3, 5, 7, 8, 9, 31, 33] {
            let mut line = Line::new();
            for i in 0..120 {
                let text = "x".into();
                line.push(u64::from(i % intents), TextOp::Insert { pos: i, text });
            }
            for _ in 0..undos {
                line.undo(0);
            }
            assert_eq!(line.text.store.ctl_pool_len(), undos * stored);
            let from = line.text.clone();
            for more in 0..=3 * undos + 9 {
                let mut clone = from.clone();
                let mut last = OpId::from_u64(120 + undos as u64);
                for i in 0..more as u64 {
                    let target = IntentKey {
                        author: ActorId::from_u64(1),
                        intent: IntentId::from_u64(0),
                    };
                    let mut undo = line.event(
                        [last].into_iter().collect(),
                        1 << 41,
                        TextOp::Undo { target },
                    );
                    undo.id = OpId::from_u64(1_000 + i);
                    clone.apply(&undo).unwrap();
                    last = undo.id;
                }
                audit(
                    clone,
                    &format!("{intents} intents, a clone at {undos}, and {more}"),
                );
            }
        }
    }
}

/// A refused event moves the kept state and back: that can split a leaf,
/// and the room stays.
#[test]
fn heap_is_exact_after_a_refused_event() {
    let mut line = Line::new();
    for i in 0..100 {
        line.insert(i / 3);
    }
    let base = line.head;
    for i in 0..100 {
        line.insert(i / 2);
    }
    // A second head at `base`: its state stays, since two heads are open.
    let insert = |pos| TextOp::Insert {
        pos,
        text: "yy".into(),
    };
    let side: Frontier = base.into_iter().collect();
    let event = line.event(side.clone(), 1_000, insert(5));
    line.text.apply(&event).unwrap();
    line.ops += 1;
    assert!(line.text.walker.is_some());
    let mut before = line.text.clone();
    for parents in [side, Frontier::from([event.id]), Frontier::root()] {
        let event = line.event(parents, 1_001, insert(u32::MAX));
        line.text.apply(&event).unwrap_err();
        before.apply(&event).unwrap_err();
    }
    audit(before, "refused, a clone");
    audit(line.text, "refused");
}

/// Growth, truncation, to nothing too, and growth from there and from a
/// clone.
#[test]
fn heap_of_a_chunked_list_is_exact() {
    for grown in [0, 1, 5, 3_000, CHUNK, CHUNK + 1, 2 * CHUNK + 9] {
        for kept in [0, 1, 700, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK] {
            for clone in [false, true] {
                for more in [0, 1, 6, CHUNK, CHUNK + 2] {
                    let mut list = Chunked::default();
                    (0..grown as u32).for_each(|i| list.push(i));
                    list.truncate(kept);
                    if clone {
                        list = list.clone();
                    }
                    (0..more as u32).for_each(|i| list.push(i));
                    list.check().unwrap();
                    let want = list.heap();
                    assert_eq!(freed(list), want, "{grown}, {kept}, {clone}, {more}");
                }
            }
        }
    }
}

/// One op each of up to 40 authors, in a line and side by side: small
/// replicas in which the maps have a large part.
#[test]
fn heap_is_exact_with_many_authors() {
    let mut worst = 0.0f64;
    for authors in 1..=40 {
        for side_by_side in [false, true] {
            let mut line = Line::new();
            for author in 0..authors {
                let parents = line.head.filter(|_| !side_by_side).into_iter().collect();
                let text = "x".into();
                let mut event = line.event(parents, 1, TextOp::Insert { pos: 0, text });
                event.author = ActorId::from_u64(author + 1);
                line.text.apply(&event).unwrap();
                line.head = Some(event.id);
                line.ops += 1;
            }
            let case = format!("{authors} authors, side by side: {side_by_side}");
            audit(line.text.clone(), &format!("a clone, {case}"));
            let clone = line.text.clone();
            let claimed = clone.heap_bytes() as f64;
            worst = worst.max(claimed / freed(clone) as f64);
            audit(line.text, &case);
        }
    }
    println!("a clone is charged at most {worst:.3} of its heap");
    assert!(worst < 1.5);
}

/// The edit log is on only inside a call, so no replica above shows it.
#[test]
fn heap_of_a_document_counts_its_log() {
    let mut doc = Doc::with_capacity(4);
    for i in 0..40 {
        doc.insert(0, 2 * i, 1).unwrap();
    }
    doc.start_log(Vec::<Edit>::with_capacity(9));
    let want = doc.heap();
    assert_eq!(freed(doc), want);
}

/// Random histories of one to four replicas with undos, on the default
/// nodes, on nodes of three (splits, free nodes and tall trees), and
/// without optimizations.
#[cfg(feature = "testkit")]
#[test]
fn heap_is_exact_on_random_histories() {
    use crate::testkit::{
        Rng, TextHistoryConfig, TextUndoConfig, invalid_text_event, random_delivery_order,
        text_undo_history,
    };
    let (mut kept, mut retained, mut refused, mut free) = (0, 0, 0, 0);
    for seed in 0..96 {
        let mut rng = Rng::new(seed + 1);
        let small = seed % 4 != 0;
        let config = TextUndoConfig {
            text: TextHistoryConfig {
                replicas: 1 + seed as usize % 4,
                steps: if small { 40 } else { 300 },
                merge_percent: 10 + (seed % 5) as u8 * 10,
                delete_percent: (seed % 7) as u8 * 10,
                ..Default::default()
            },
            control_percent: (seed % 3) as u8 * 15,
            ..Default::default()
        };
        let events = text_undo_history(&mut rng, &config);
        let mut order = random_delivery_order(&events, &mut rng);
        // Clones have no spare room, so some originals end anywhere.
        if small {
            order.truncate(1 + rng.below(order.len() as u64) as usize);
        }
        for (mode, mut text) in [
            ("default", EgWalkerText::new()),
            ("nodes of 3", EgWalkerText::with_node_capacity(true, 3)),
            ("unoptimized", EgWalkerText::with_node_capacity(false, 3)),
        ] {
            let mut applied = Vec::new();
            let mut next_id = 1 << 40;
            for (n, &i) in order.iter().enumerate() {
                text.apply(&events[i]).unwrap();
                applied.push(events[i].clone());
                kept += usize::from(text.walker.is_some());
                retained += usize::from(text.retained.is_some());
                free += usize::from(text.doc.has_free_nodes());
                if n % if small { 4 } else { 50 } == 0 {
                    audit(text.clone(), &format!("seed {seed}, {mode}, clone at {n}"));
                    let (bad, _) = invalid_text_event(&applied, &mut rng, &mut next_id);
                    text.apply(&bad).unwrap_err();
                    refused += 1;
                }
                // Grow on from a clone in the middle.
                if n == order.len() / 2 && seed % 2 == 0 {
                    text = text.clone();
                }
            }
            text.check_invariants().unwrap();
            audit(text, &format!("seed {seed}, {mode}, at the end"));
        }
    }
    println!("{kept} kept states, {retained} retained, {refused} refused, {free} with free nodes");
    assert!(kept > 500 && retained > 500 && refused > 500 && free > 500);
}
