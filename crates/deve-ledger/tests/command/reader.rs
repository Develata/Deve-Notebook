use super::harness::{frame, ledger, node, signed};
use super::support::{World, branch};
use super::*;
use deve_crdt::text::{ReferenceText, TextReplica};
use deve_crdt::tree::{MoveTree, TreeReplica};
use deve_ledger::store::{
    Admission, ChangeSink, CrashContent, CrashEvent, DeliveryBudget, DeliverySliceLimits,
    LiveCutInvalid, Reader, StoreError, ViewUpdateFault, ViewUpdatePoint, with_crash_observer,
    with_view_update_fault,
};
use deve_ledger::{Response, State};
use deve_model::{
    BranchId, Frontier, NodeId, OpId, Payload, Target, TextEvent, TextOp, TreeEvent, TreeOp,
};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

fn cap(frames: usize, bytes: usize) -> DeliverySliceLimits {
    DeliverySliceLimits {
        frames,
        bytes,
        time: Duration::MAX,
    }
}

#[test]
fn command_slice_empty_and_indivisible_first_frame() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    let before = tables(&store);
    let empty = store
        .deliver_product_slice(&[], DeliverySliceLimits::default(), CLOCK)
        .unwrap();
    assert_eq!(empty.consumed, 0);
    assert!(empty.responses.is_empty() && empty.commit.is_none());
    assert_eq!(tables(&store), before);
    let [g, c, t] = ["g1", "c0", "t0"].map(|id| frame(world.get(id)));
    let parked = store
        .deliver_product_slice(&[&t, &c], cap(2, usize::MAX), CLOCK)
        .unwrap();
    assert_eq!(parked.responses, [Response::New(State::Parked); 2]);
    assert!(parked.commit.is_none());
    let result = store
        .deliver_product_slice(&[&g, &g], cap(20, g.len() - 1), CLOCK)
        .unwrap();
    assert_eq!(result.consumed, 1);
    assert_eq!(result.responses, [Response::New(State::Admitted)]);
    assert_eq!(
        result
            .commit
            .unwrap()
            .admissions
            .iter()
            .map(|a| a.id)
            .collect::<Vec<_>>(),
        [world.id("g1"), world.id("c0"), world.id("t0")]
    );
}

/// `deliver_queued`, with the frames of each transaction that wrote. Its 4 ms slice is real time,
/// so a slow machine cuts where a fast one does not, and the commit numbers differ. No cut comes
/// before the slice is spent: `frames` stays under the other two bounds.
fn queued_with_cuts(store: &mut Store, frames: &[&[u8]]) -> (Vec<Response>, Vec<Range<usize>>) {
    let cuts = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&cuts);
    let total = frames.len();
    let begun = Cell::new(Instant::now());
    let responses = with_crash_observer(
        move |event| match event {
            CrashEvent::Begin(_) => begun.set(Instant::now()),
            CrashEvent::Content(_, CrashContent::Frames { start, end }, _) => {
                let spent = begun.get().elapsed() >= DeliverySliceLimits::default().time;
                assert!(end == total || spent, "cut after frame {end} of {total}");
                seen.borrow_mut().push(start..end);
            }
            _ => {}
        },
        false,
        || store.deliver_queued(frames, CLOCK).unwrap(),
    );
    (responses, cuts.take())
}

#[test]
fn command_slice_bounds_and_legacy_delivery_differential() {
    let world = World::build();
    let [g, c, t, k, a] = ["g1", "c0", "t0", "g2", "k1"].map(|id| frame(world.get(id)));
    let pool: &[&[u8]] = &[&t, &[0], &g, &c, &k, &a, &a];
    let (_batch, mut batch) = Database::create();
    let (_queued, mut queued) = Database::create();
    let (_replay, mut replay) = Database::create();
    let (_product, mut product) = Database::create();
    let mut next = 0;
    for (limits, count) in [
        (cap(2, usize::MAX), 2),
        (cap(6, g.len() + c.len() - 1), 1),
        (
            DeliverySliceLimits {
                time: Duration::ZERO,
                ..cap(5, usize::MAX)
            },
            1,
        ),
        (cap(4, 4 * 1024 * 1024), 3),
    ] {
        let slice = product
            .deliver_product_slice(&pool[next..], limits, CLOCK)
            .unwrap();
        assert_eq!(slice.consumed, count);
        let prefix = &pool[next..next + count];
        assert_eq!(slice.responses, batch.deliver_batch(prefix, CLOCK).unwrap());
        let (responses, cuts) = queued_with_cuts(&mut queued, prefix);
        assert_eq!(slice.responses, responses);
        let mut last_end = 0;
        for &Range { start, end } in &cuts {
            assert!(last_end <= start && start < end && end <= count);
            assert_eq!(
                replay.deliver_batch(&prefix[start..end], CLOCK).unwrap(),
                slice.responses[start..end]
            );
            last_end = end;
        }
        // Only refusals and duplicates may fall outside the reported cuts.
        for (i, response) in slice.responses.iter().enumerate() {
            if matches!(response, Response::New(_)) {
                assert!(
                    cuts.iter().any(|cut| cut.contains(&i)),
                    "no cut for new frame {}",
                    next + i
                );
            }
        }
        next += count;
        assert_eq!(tables(&product), tables(&batch));
        assert_eq!(tables(&queued), tables(&replay));
    }
    assert_eq!(next, pool.len());
    let defaults = DeliverySliceLimits::default();
    assert_eq!(
        (defaults.frames, defaults.bytes, defaults.time),
        (256, 4 * 1024 * 1024, Duration::from_millis(4))
    );
    let malformed: Vec<&[u8]> = vec![&[0]; 257];
    assert_eq!(
        product
            .deliver_product_slice(
                &malformed,
                DeliverySliceLimits {
                    time: Duration::MAX,
                    ..defaults
                },
                CLOCK
            )
            .unwrap()
            .consumed,
        256
    );
}

#[test]
fn command_live_cut_before_heads_prefix_and_rebuild() {
    let world = World::build();
    let (db, mut store) = Database::create();
    let doc = Target::Doc(node(&world, "c0"));
    let groups = [
        (doc, BranchId::MAIN),
        (Target::Tree, BranchId::MAIN),
        (doc, branch("B")),
    ];
    let reader = store.reader();
    let start = reader.live_tip(&groups).unwrap();
    assert!(start.heads.iter().all(Frontier::is_empty));
    let [g, c, t, x] = ["g1", "c0", "t0", "tX"].map(|id| frame(world.get(id)));
    let (answer, info) = store
        .settle_entry_with_commit(request("R", 1), repo("R1"), digest(&[&g]), &[&g], CLOCK)
        .unwrap();
    committed(answer);
    assert_eq!(info.unwrap().admissions[0].target, Target::Repository);
    store.deliver_batch(&[&c, &t], CLOCK).unwrap();
    let middle = reader.live_tip(&groups).unwrap();
    store.deliver(&x, CLOCK).unwrap();
    let tip = reader.live_tip(&groups).unwrap();
    let old = reader.live_cut(middle.position, &groups).unwrap().unwrap();
    assert_eq!(old.high_water, tip.position.number);
    assert_eq!(old.heads, middle.heads);
    assert_eq!(old.heads[0], [world.id("t0")].into_iter().collect());
    assert_eq!(old.heads[1], [world.id("c0")].into_iter().collect());
    assert_eq!(
        reader
            .live_cut(start.position, &groups)
            .unwrap()
            .unwrap()
            .heads,
        start.heads
    );
    let mut cursor = middle.position;
    cursor.fingerprint[0] ^= 1;
    assert_eq!(
        reader.live_cut(cursor, &groups).unwrap(),
        Err(LiveCutInvalid::PrefixMismatch)
    );
    cursor.number = tip.position.number + 1;
    assert_eq!(
        reader.live_cut(cursor, &groups).unwrap(),
        Err(LiveCutInvalid::AheadOfHead)
    );
    store = db.restart(store);
    let reader = store.reader();
    store.rebuild_derived().unwrap();
    assert_eq!(
        reader.live_cut(middle.position, &groups).unwrap(),
        Err(LiveCutInvalid::NewGeneration)
    );
}

#[test]
fn command_live_cut_abbreviated_and_evicted() {
    let world = World::build();
    let (_db, mut store) = Database::with(Options {
        delivery: DeliveryBudget {
            row_bytes: 0,
            total_bytes: 0,
            max_age_ms: None,
        },
        ..Options::default()
    });
    let reader = store.reader();
    let old = reader.live_tip(&[]).unwrap();
    let g = frame(world.get("g1"));
    let slice = store
        .deliver_product_slice(&[&g], cap(1, usize::MAX), CLOCK)
        .unwrap();
    let now = slice.commit.unwrap().position();
    assert_eq!(
        reader.live_cut(old.position, &[]).unwrap(),
        Err(LiveCutInvalid::Evicted)
    );
    assert_eq!(
        reader.live_cut(now, &[]).unwrap().unwrap(),
        reader.live_tip(&[]).unwrap()
    );
}

#[test]
fn command_explicit_post_commit_stop_reaches_writer_and_readers() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    let reader = store.reader();
    let other = store.reader();
    let position = reader.live_tip(&[]).unwrap().position;
    store.deliver(&frame(world.get("g1")), CLOCK).unwrap();
    let error = with_view_update_fault(ViewUpdatePoint::LiveCut, ViewUpdateFault::Io, || {
        reader.live_cut(position, &[]).unwrap_err()
    });
    assert!(matches!(error, StoreError::Io(_)));
    assert!(other.initialized().unwrap());
    reader.stop_after_commit_error(&error);
    assert!(matches!(other.initialized(), Err(StoreError::StoreStopped)));
    assert!(matches!(
        store.deliver(&frame(world.get("c0")), CLOCK),
        Err(StoreError::StoreStopped)
    ));
}

#[test]
fn command_read_cut_received_only_for_admitted_ops_with_a_clock() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    let [g, c, t] = ["g1", "c0", "t0"].map(|name| frame(world.get(name)));
    let reader = store.reader();
    assert_eq!(
        store.deliver(&c, CLOCK).unwrap(),
        Response::New(State::Parked)
    );
    reader
        .at_cut(|cut| {
            for id in [world.id("c0"), world.id("t0")] {
                assert!(cut.header(id)?.is_none());
                assert_eq!(cut.received(id)?, None);
            }
            Ok(())
        })
        .unwrap();
    store.deliver(&g, &|| Some(200)).unwrap();
    store.deliver(&t, &|| None).unwrap();
    reader
        .at_cut(|cut| {
            for (name, time) in [("g1", Some(200)), ("c0", Some(100)), ("t0", None)] {
                let id = world.id(name);
                assert!(cut.header(id)?.is_some());
                assert_eq!(cut.received(id)?, time);
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn command_read_cut_keeps_history_and_heads_coherent_with_appends() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    let [g, c, t, x] = ["g1", "c0", "t0", "tX"].map(|id| frame(world.get(id)));
    store.deliver_batch(&[&g, &c, &t], CLOCK).unwrap();
    let doc = node(&world, "c0");
    let target = Target::Doc(doc);
    let reader = store.reader();
    let old = reader
        .at_cut(|cut| {
            let heads = cut.heads(target, BranchId::MAIN)?;
            assert_eq!(heads, [world.id("t0")].into_iter().collect());
            store.deliver(&x, CLOCK)?;
            assert_eq!(cut.heads(target, BranchId::MAIN)?, heads);
            assert!(cut.op(world.id("tX"))?.is_none());
            let mut page = Vec::new();
            cut.visit_history(target, None, |height, id| {
                page.push((height, id));
                Ok(true)
            })?;
            assert_eq!(page.len(), 1);
            Ok(page[0])
        })
        .unwrap();
    reader
        .at_cut(|cut| {
            let mut tail = Vec::new();
            cut.visit_history(target, Some(old), |height, id| {
                tail.push((height, id));
                Ok(true)
            })?;
            assert_eq!(tail, [(old.0 + 1, world.id("tX"))]);
            assert_eq!(cut.covers_l(world.id("tX"), world.id("g1"))?, Some(true));
            Ok(())
        })
        .unwrap();
}

#[test]
fn command_open_raise_reports_admission() {
    use super::harness::{insert, text_op};
    use deve_ledger::store::Limits;
    let world = World::build();
    let (db, mut store) = Database::with(Options {
        limits: Limits::uniform(3),
        ..Options::default()
    });
    for id in ["g1", "c0"] {
        assert_eq!(
            store.deliver(&frame(world.get(id)), CLOCK).unwrap(),
            Response::New(State::Admitted)
        );
    }
    let hold = text_op(&world, "c0", insert(0, "abc"), &[], &[world.id("c0")], 2450);
    assert!(matches!(
        store.deliver(&frame(&hold), CLOCK).unwrap(),
        Response::New(State::Held(_))
    ));
    store.close().unwrap();
    let (store, commit) =
        Store::open_with_commit(&db.0, repo("R1"), Options::default(), CLOCK).unwrap();
    let commit = commit.unwrap();
    assert_eq!(
        commit.admissions.iter().map(|a| a.id).collect::<Vec<_>>(),
        [hold.id]
    );
    assert_eq!(
        store.reader().live_tip(&[]).unwrap().position,
        commit.position()
    );
}

#[test]
fn command_borrowed_tree_view_matches_nodes() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    for id in ["g1", "c0", "m1"] {
        assert_eq!(
            store.deliver(&frame(world.get(id)), CLOCK).unwrap(),
            Response::New(State::Admitted)
        );
    }
    let reader = store.reader();
    for (head, count) in [("c0", 1), ("m1", 2)] {
        let frontier = [world.id(head)].into_iter().collect();
        let (tree, _) = reader
            .tree_view(&frontier, BranchId::MAIN)
            .unwrap()
            .unwrap();
        let nodes = tree.nodes();
        assert_eq!(nodes.len(), count);
        assert!(tree.iter().eq(nodes.iter().map(|(&id, entry)| (id, entry))));
        for id in [
            NodeId::ROOT,
            NodeId::TRASH,
            node(&world, "c0"),
            node(&world, "m1"),
        ] {
            assert_eq!(tree.node(id), nodes.get(&id));
        }
    }
}

#[test]
fn command_view_differential() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    let mut oracle = ledger(&[1]);
    for id in ["g1", "g2", "c0", "t0", "k1", "tX", "m1", "tm"] {
        let frame = frame(world.get(id));
        assert_eq!(
            store.deliver(&frame, CLOCK).unwrap(),
            oracle.deliver(&frame)
        );
    }
    let doc = node(&world, "c0");
    let reader = store.reader();
    store.set_a3_counting(true);
    for heads in [&[][..], &["t0"], &["k1"], &["tX", "k1", "tm"]] {
        let frontier: Frontier = heads.iter().map(|id| world.id(id)).collect();
        let mut closure = HashSet::new();
        let mut todo: Vec<_> = frontier.iter().copied().collect();
        while let Some(id) = todo.pop() {
            if closure.insert(id) {
                let op = oracle.op(&id).unwrap();
                todo.extend(op.parents.iter().chain(op.auth_deps.iter()).copied());
            }
        }
        for branch in [BranchId::MAIN, branch("B"), branch("C")] {
            let (text, work) = reader.text_view(doc, &frontier, branch).unwrap().unwrap();
            let (tree, tree_work) = reader.tree_view(&frontier, branch).unwrap().unwrap();
            let mut ref_text = ReferenceText::default();
            let mut ref_tree = MoveTree::default();
            let mut expected = (0, 0);
            for &(target, id) in oracle.admissions() {
                let op = oracle.op(&id).unwrap();
                if !closure.contains(&id) || !oracle.is_visible(&id, branch).unwrap_or(false) {
                    continue;
                }
                match &op.payload {
                    Payload::Move(m) => {
                        ref_tree
                            .apply(&TreeEvent {
                                id,
                                author: op.author,
                                intent: op.intent,
                                parents: op.parents.clone(),
                                op: TreeOp::Move(m.clone()),
                            })
                            .unwrap();
                        expected.1 += 1;
                    }
                    Payload::Insert { pos, text } if target == Target::Doc(doc) => {
                        ref_text
                            .apply(&TextEvent {
                                id,
                                author: op.author,
                                intent: op.intent,
                                text_parents: op.parents.clone(),
                                auth_deps: op.auth_deps.clone(),
                                op: TextOp::Insert {
                                    pos: *pos,
                                    text: text.clone(),
                                },
                            })
                            .unwrap();
                        expected.0 += 1;
                    }
                    _ => {}
                }
            }
            let mut actual = Vec::new();
            for (id, offset, len) in text.visible_runs() {
                let (author, chars) = text.text_of(id, offset, len).unwrap();
                actual.extend(
                    chars
                        .enumerate()
                        .map(|(i, ch)| (id, offset + i as u32, ch, author)),
                );
            }
            assert_eq!(
                actual,
                ref_text
                    .visible()
                    .iter()
                    .map(|ch| (ch.id.op, ch.id.offset, ch.value, ch.author))
                    .collect::<Vec<_>>()
            );
            assert_eq!(tree.nodes(), ref_tree.nodes());
            assert_eq!((work.fed, tree_work.fed), expected);
            let mut counted = store.take_a3_counters();
            let read = std::mem::take(&mut counted.view_replay.read_load);
            assert_eq!(counted, Default::default());
            assert_eq!(
                read,
                deve_ledger::store::ViewBatchCounts {
                    completed: 2,
                    fed: expected.0 + expected.1,
                    ..Default::default()
                }
            );
            assert_eq!(work.scanned, if frontier.is_empty() { 0 } else { 3 });
        }
    }
}

#[test]
fn command_view_updates_use_commit_runs() {
    struct Sink(Vec<(u32, OpId, u32, u32)>);
    impl ChangeSink for Sink {
        fn insert(&mut self, pos: u32, id: OpId, offset: u32, len: u32) {
            self.0.push((pos, id, offset, len));
        }
        fn delete(&mut self, _pos: u32, _len: u32) {
            panic!("fixture inserts");
        }
    }
    let world = World::build();
    let (_db, mut store) = Database::create();
    let [g, k, c, t] = ["g1", "g2", "c0", "t0"].map(|id| frame(world.get(id)));
    store.deliver_batch(&[&g, &k, &c, &t], CLOCK).unwrap();
    let doc = node(&world, "c0");
    let reader = store.reader();
    let frontier = [world.id("t0")].into_iter().collect();
    let b = branch("B");
    let views = [BranchId::MAIN, b].map(|branch| {
        let (text, _) = reader.text_view(doc, &frontier, branch).unwrap().unwrap();
        let (tree, _) = reader.tree_view(&frontier, branch).unwrap().unwrap();
        (branch, text, tree)
    });
    let mut tree_edit = world.get("m1").op.clone();
    tree_edit.branch = b;
    let tree_edit = signed(tree_edit, "D1");
    let [proposal, main] = ["k1", "tX"].map(|id| frame(world.get(id)));
    let slice = store
        .deliver_product_slice(
            &[&proposal, &main, &frame(&tree_edit)],
            cap(4, usize::MAX),
            CLOCK,
        )
        .unwrap();
    assert_eq!(slice.consumed, 3);
    let info = slice.commit.unwrap();
    assert_eq!(
        info.admissions,
        [
            Admission {
                id: world.id("k1"),
                target: Target::Doc(doc),
                branch: b
            },
            Admission {
                id: world.id("tX"),
                target: Target::Doc(doc),
                branch: BranchId::MAIN
            },
            Admission {
                id: tree_edit.id,
                target: Target::Tree,
                branch: b
            },
        ],
        "first admissions preserve targets and branches"
    );
    store.set_a3_counting(true);
    for (branch, mut text, mut tree) in views {
        let mut sink = Sink(Vec::new());
        assert!(reader.update_text(&mut text, &info, &mut sink).unwrap());
        assert!(reader.update_tree(&mut tree, &info).unwrap());
        let work = store.take_a3_counters().view_replay;
        assert_eq!(
            work,
            deve_ledger::store::ViewReplay {
                view_update: deve_ledger::store::ViewBatchCounts {
                    completed: 2,
                    fed: if branch == BranchId::MAIN { 1 } else { 3 },
                    ..Default::default()
                },
                ..Default::default()
            }
        );
        let (cold_text, cold_tree) = reader
            .at_cut(|cut| {
                let text_heads = cut.heads(Target::Doc(doc), branch)?;
                let tree_heads = cut.heads(Target::Tree, branch)?;
                Ok((
                    cut.text_view(doc, &text_heads, branch)?.unwrap().0,
                    cut.tree_view(&tree_heads, branch)?.unwrap().0,
                ))
            })
            .unwrap();
        assert_eq!(
            text.text(),
            cold_text.text(),
            "updated text differs from cold view on {branch:?}"
        );
        assert!(text.visible_runs().eq(cold_text.visible_runs()));
        assert_eq!(
            tree.nodes(),
            cold_tree.nodes(),
            "updated tree differs from cold view on {branch:?}"
        );
        let work = store.take_a3_counters().view_replay;
        assert_eq!(work.read_load.completed, 2);
        assert_eq!(work.view_update, Default::default());
        if branch == BranchId::MAIN {
            assert_eq!(sink.0, [(0, world.id("tX"), 0, 1)]);
        } else {
            assert_eq!(
                sink.0.iter().map(|entry| entry.1).collect::<Vec<_>>(),
                [world.id("k1"), world.id("tX")]
            );
        }
    }

    let (mut text, _) = reader.text_view(doc, &frontier, b).unwrap().unwrap();
    let (mut tree, _) = reader.tree_view(&frontier, b).unwrap().unwrap();
    store.close().unwrap();
    let mut sink = Sink(Vec::new());
    assert!(matches!(
        reader.update_text(&mut text, &info, &mut sink),
        Err(StoreError::StoreStopped)
    ));
    assert!(matches!(
        reader.update_tree(&mut tree, &info),
        Err(StoreError::StoreStopped)
    ));
    assert!(sink.0.is_empty());
}

#[test]
fn view_counts_follow_the_store_across_readers_and_resets() {
    let (_a, mut a) = Database::create();
    let (_b, mut b) = Database::create();
    let (ra, rb) = (a.reader(), b.reader());
    let read = |r: &Reader| {
        r.at_cut(|cut| {
            let empty = Frontier::default();
            let bound = cut.for_frontier_l(&empty);
            assert!(bound.tree_view(&empty, BranchId::MAIN)?.is_some());
            let unknown = Frontier::from([OpId([7; 32])]);
            assert!(cut.tree_view(&unknown, BranchId::MAIN)?.is_none());
            Ok(())
        })
        .unwrap();
    };
    read(&ra);
    a.set_a3_counting(true);
    b.set_a3_counting(true);
    read(&ra);
    read(&rb);
    read(&ra);
    assert_eq!(a.take_a3_counters().view_replay.read_load.completed, 2);
    assert_eq!(b.take_a3_counters().view_replay.read_load.completed, 1);
    assert_eq!(a.take_a3_counters(), Default::default());
    a.set_a3_counting(false);
    read(&ra);
    read(&rb);
    assert_eq!(a.take_a3_counters(), Default::default());
    assert_eq!(b.take_a3_counters().view_replay.read_load.completed, 1);
}

fn recv<T>(rx: &Receiver<T>) -> T {
    rx.recv_timeout(Duration::from_secs(15)).expect("barrier")
}

fn close_race(point: &'static str, drop_store: bool) {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Reader>();
    let (db, mut store) = Database::create();
    store
        .deliver(&frame(World::build().get("g1")), CLOCK)
        .unwrap();
    let reader = store.reader();
    let later = reader.clone();
    let (inside, entered) = mpsc::channel();
    let (resume, release_read) = mpsc::channel();
    let read = thread::spawn(move || {
        with_crash_observer(
            move |e| {
                if matches!(e, CrashEvent::Barrier { site: "reader", phase, .. } if phase == point)
                {
                    inside.send(()).unwrap();
                    recv(&release_read);
                }
            },
            false,
            || reader.initialized(),
        )
    });
    recv(&entered);
    let (starting, started) = mpsc::channel();
    let (closed, gate_closed) = mpsc::channel();
    let (done, finished) = mpsc::channel();
    let close = thread::spawn(move || {
        starting.send(()).unwrap();
        with_crash_observer(
            move |e| {
                if matches!(
                    e,
                    CrashEvent::Barrier {
                        site: "reader_close",
                        phase: "closed",
                        ..
                    }
                ) {
                    closed.send(()).unwrap();
                }
            },
            false,
            || {
                if drop_store {
                    drop(store);
                } else {
                    store.close().unwrap();
                }
            },
        );
        done.send(()).unwrap();
    });
    recv(&started);
    if point == "snapshot" {
        recv(&gate_closed);
        assert!(matches!(later.initialized(), Err(StoreError::StoreStopped)));
    } else {
        assert!(gate_closed.recv_timeout(Duration::from_millis(40)).is_err());
    }
    assert!(finished.try_recv().is_err());
    resume.send(()).unwrap();
    assert!(read.join().unwrap().unwrap());
    recv(&finished);
    close.join().unwrap();
    let store = Store::open(&db.0, repo("R1"), Options::default(), CLOCK).unwrap();
    assert!(store.initialized().unwrap());
    assert!(matches!(later.initialized(), Err(StoreError::StoreStopped)));
}

#[test]
fn command_reader_close_waits_for_snapshot() {
    close_race("snapshot", false);
}

#[test]
fn command_reader_close_serializes_admission() {
    close_race("admission", false);
}

#[test]
fn command_reader_drop_drains_and_releases_lock() {
    close_race("snapshot", true);
}

#[test]
fn command_reader_corruption_stops_writer() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    for name in ["g1", "c0", "t0"] {
        store.deliver(&frame(world.get(name)), CLOCK).unwrap();
    }
    let doc = node(&world, "c0");
    store.test_remove_log(Target::Doc(doc), 0).unwrap();
    let reader = store.reader();
    let frontier = [world.id("t0")].into_iter().collect();
    assert!(matches!(
        reader.text_view(doc, &frontier, BranchId::MAIN),
        Err(StoreError::StoreCorrupt(_))
    ));
    assert!(matches!(
        reader.initialized(),
        Err(StoreError::StoreStopped)
    ));
    assert!(matches!(store.initialized(), Err(StoreError::StoreStopped)));
}
