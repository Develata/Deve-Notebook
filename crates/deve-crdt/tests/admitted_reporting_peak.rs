//! Isolated allocator measurement for one uninterrupted restoration.
#![allow(unsafe_code)]

use deve_crdt::text::{ChangeSink, EgWalkerText};
use deve_crdt::{LogCorrupt, ReplayPast};
use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: allocation and deallocation forward the pointer/layout contracts
// unchanged to System. The inherited zeroing method uses the accounted alloc.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller supplies a valid allocation layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
            PEAK.fetch_max(live, Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller supplies the pointer and layout of this allocation.
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller supplies the pointer, layout and valid new size.
        let ptr = unsafe { System.realloc(ptr, layout, size) };
        if !ptr.is_null() {
            if size >= layout.size() {
                let live = LIVE.fetch_add(size - layout.size(), Relaxed) + size - layout.size();
                PEAK.fetch_max(live, Relaxed);
            } else {
                LIVE.fetch_sub(layout.size() - size, Relaxed);
            }
        }
        ptr
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

struct LinearPast;
impl ReplayPast for LinearPast {
    fn contains(&mut self, _: OpId, _: OpId) -> Result<bool, LogCorrupt> {
        panic!("the linear fixture is covered by its critical prefix");
    }
}

#[derive(Default)]
struct Count {
    inserts: usize,
    deletes: usize,
    first: Option<(u32, OpId, u32, u32)>,
}

impl ChangeSink for Count {
    fn insert(&mut self, pos: u32, op: OpId, offset: u32, len: u32) {
        self.inserts += 1;
        self.first.get_or_insert((pos, op, offset, len));
    }

    fn delete(&mut self, _: u32, _: u32) {
        self.deletes += 1;
    }
}

#[test]
fn admitted_reporting_million_character_undo_is_one_run() {
    const N: u32 = 1_000_000;
    let op = OpId::from_u64;
    let author = ActorId::from_u64(1);
    let event = |id, parents, payload| TextEvent {
        id: op(id),
        author,
        intent: IntentId::from_u64(id),
        text_parents: parents,
        auth_deps: Frontier::root(),
        op: payload,
    };
    let mut replica = EgWalkerText::new();
    replica
        .apply_admitted(
            &event(
                1,
                Frontier::root(),
                TextOp::Insert {
                    pos: 0,
                    text: "x".repeat(N as usize),
                },
            ),
            &mut LinearPast,
        )
        .unwrap();
    replica
        .apply_admitted(
            &event(
                2,
                Frontier::from([op(1)]),
                TextOp::Delete { pos: 0, len: N },
            ),
            &mut LinearPast,
        )
        .unwrap();
    assert!(replica.visible_runs().next().is_none());
    let undo = event(
        3,
        Frontier::from([op(2)]),
        TextOp::Undo {
            target: IntentKey {
                author,
                intent: IntentId::from_u64(2),
            },
        },
    );
    let mut sink = Count::default();
    let baseline = LIVE.load(Relaxed);
    PEAK.store(baseline, Relaxed);
    replica
        .apply_admitted_reporting(&undo, &mut LinearPast, &mut sink)
        .unwrap();
    let peak = PEAK.load(Relaxed);
    eprintln!(
        "million-character undo live heap: baseline={baseline} B peak={peak} B increase={} B",
        peak - baseline
    );
    assert_eq!((sink.inserts, sink.deletes), (1, 0));
    assert_eq!(sink.first, Some((0, op(1), 0, N)));
    assert_eq!(replica.visible_runs().collect::<Vec<_>>(), [(op(1), 0, N)]);
    assert_eq!(replica.replay_counters(), Default::default());
}
