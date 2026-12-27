//! D114(3). Deliver signed frames, reopen the ledger and check R-index
//! reads. The three chain lengths give the expected covers.

use crate::fixture::{first_doc, hot_options, make_doc, seed, start, tree, undo_for};
use crate::harness::{frame, insert, text_event, text_op};
use crate::persistent::{Directory, NO_TIME};
use crate::support::{Signed, World, repo};
use deve_crdt::text::{ReferenceText, TextReplica, replay};
use deve_crdt::tree::TreeReplica;
use deve_ledger::store::{Counters, Options, Store};
use deve_ledger::{Response, State};
use deve_model::{OpId, Payload};
use std::collections::BTreeSet;

fn check_rows(store: &Store, work: &Counters, undos: &[Signed], levels: &[[OpId; 3]], text: bool) {
    // Bound reachable nodes by the whole R forest, and nonempty roots by
    // the number of parents. Check probe reads and map preparation apart.
    let chains = store.table_rows("reach_R_chain").unwrap();
    let forest = store.table_rows("reach_R_node").unwrap().len() as u64;
    for (i, (key, _)) in chains.iter().enumerate() {
        assert_eq!(key, &(i as u64).to_be_bytes());
    }
    let h = u64::from(chains.len().next_power_of_two().ilog2());
    let mut total = 0;
    let mut reads = 0;
    for (i, undo) in undos.iter().enumerate() {
        let d = undo.op.parents.len() as u64;
        let mut asked = BTreeSet::new();
        let mut q = 0_u64;
        let mut u = 0;
        let (mut setup, mut sizes, mut build) = (0, 0, 0);
        for item in work.kernel_questions.iter().filter(|a| a.event == undo.id) {
            assert!(asked.insert(item.candidate));
            let w = item.work;
            q += 1;
            let direct = undo.op.parents.contains(&item.candidate);
            u += u64::from(!direct);
            assert!(w.primary_states >= 1 && w.op_rows >= 1);
            if direct {
                assert_eq!((w.primary_states, w.op_rows, w.node_rows), (1, 1, 0));
            }
            let candidates = w.op_rows.checked_sub(1).unwrap();
            let probes = candidates.checked_sub(w.map_op_rows).unwrap();
            assert!(probes <= d);
            let nodes = w.node_rows.checked_sub(w.size_rows).unwrap();
            let paths = nodes.checked_sub(w.map_node_rows).unwrap();
            assert!(paths <= probes * (h + 1));
            setup += w.map_op_rows;
            sizes += w.size_rows;
            build += w.map_node_rows;
            reads += w.op_rows + w.node_rows;
        }
        for candidate in levels[1..].iter().flatten() {
            assert!(asked.remove(candidate));
        }
        // The siblings tie on Lamport value. Signed IDs need not increase
        // with delivery. Text uses arrival order, the tree breaks ties by ID.
        let older = &undos[..i];
        let newest = if text {
            older.last().map(|u| u.id)
        } else {
            older.iter().map(|u| u.id).max()
        };
        assert_eq!(asked, newest.into_iter().collect());
        assert_eq!(q.checked_sub(u), Some(d));
        assert!(setup <= d && sizes <= d && build <= forest);
        total += q;
    }
    assert_eq!(work.replay_past_questions, total);
    assert_eq!(work.kernel_questions.len() as u64, total);
    assert_eq!(work.replay_past_index_reads, reads);
    assert_eq!((work.kernel_judgments, work.kernel_past_walk_steps), (0, 0));
}

fn deliver(store: &mut Store, events: &[Signed]) {
    let frames: Vec<_> = events.iter().map(frame).collect();
    let frames: Vec<_> = frames.iter().map(Vec::as_slice).collect();
    assert_eq!(
        store.deliver_batch(&frames, NO_TIME).unwrap(),
        vec![Response::New(State::Admitted); frames.len()]
    );
}

// Two layers of inserts under distinct intents. The op ID derives from
// the signed body, so equal parents and characters alone would collide.
fn add_layers(world: &World, events: &mut Vec<Signed>, a1: OpId, width: usize) -> Vec<OpId> {
    let mut sources = vec![a1];
    for _ in 0..2 {
        sources = (0..width)
            .map(|_| {
                let intent = 6000 + events.len() as u64;
                let op = text_op(world, "c0", insert(0, "l"), &sources, &[], intent);
                let id = op.id;
                events.push(op);
                id
            })
            .collect();
    }
    sources
}

fn signed_chains(text: bool, k: usize, width: usize) {
    assert!(text || width == 0);
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0"]);
    let mut events = Vec::new();
    let mut base = world.id("c0");
    if text {
        for (intent, s) in [(1001, "z"), (1002, "c")] {
            events.push(text_op(&world, "c0", insert(0, s), &[], &[base], intent));
        }
        base = events[1].id;
    }
    let n = 4 * k;
    let mut levels = vec![[base; 3]];
    for j in 1..=n {
        let next = std::array::from_fn(|lane| {
            let parent = levels[j - 1][lane];
            let parents = if j == 2 && lane == 0 && width > 0 {
                add_layers(&world, &mut events, parent, width)
            } else {
                vec![parent]
            };
            let event = if text {
                let s = ["a", "b", "h"][lane];
                text_op(&world, "c0", insert(0, s), &parents, &[], 1000)
            } else {
                tree(&world, &parents, make_doc(&format!("{lane}-{j}.md")), 1000)
            };
            let id = event.id;
            events.push(event);
            id
        });
        levels.push(next);
    }
    let target = undo_for(events.last().unwrap());
    let at = events.len();
    for i in 1..=k {
        let parents = [levels[n - i][0], levels[i][1], levels[n][2]];
        let intent = 2000 + i as u64;
        events.push(if text {
            text_op(&world, "c0", target.clone(), &parents, &[], intent)
        } else {
            tree(&world, &parents, target.clone(), intent)
        });
    }
    deliver(&mut store, &events);
    store.close().unwrap();
    let options = Options {
        a3_counting: true,
        ..hot_options(u64::MAX)
    };
    let mut store = Store::open(&dir.0, repo("R1"), options, NO_TIME).unwrap();
    let controls = if text {
        store.take_a3_counters();
        store.test_load_text(first_doc(&world)).unwrap().control()
    } else {
        store.test_tree().control()
    };
    let work = store.take_a3_counters();
    let undos = &events[at..];
    check_rows(&store, &work, undos, &levels, text);
    let extra = if width > 0 {
        width * (width + 2) - 1
    } else {
        0
    };
    let per_cover = if k > 8 { 2 * n + extra } else { 0 };
    if text {
        let steps = per_cover * (k - 1);
        assert_eq!(work.kernel_stored_cover_steps, steps as u64);
    } else {
        assert_eq!(work.kernel_stored_cover_steps, (2 * n * k) as u64);
    }
    assert_eq!(controls.len(), k);
    for (i, undo) in (1..=k).zip(undos) {
        let mut expected: Vec<OpId> = (1..=n - i)
            .map(|j| levels[j][0])
            .chain((1..=i).map(|j| levels[j][1]))
            .chain((1..=n).map(|j| levels[j][2]))
            .collect();
        expected.sort_unstable();
        let actual = controls.iter().find(|a| a.id == undo.id).unwrap();
        assert_eq!(actual.effective_on, expected);
    }
    if !text {
        return;
    }

    // Keep the first batch. Extend it, close and load the complete
    // history from disk, without relying on the in-memory replica.
    let cut = events.len();
    extend_text(&world, &levels, &mut events, k);
    // One-byte inserts. Two events depend on the document creation.
    // The grant and creation frames themselves are outside this count.
    let bytes: usize = events.iter().map(|event| frame(event).len()).sum();
    assert_eq!(bytes, 5564 * k + 628 + 564 * width + 32 * extra);
    deliver(&mut store, &events[cut..]);
    store.close().unwrap();
    let store = Store::open(&dir.0, repo("R1"), options, NO_TIME).unwrap();
    store.take_a3_counters();
    let doc = store.test_load_text(first_doc(&world)).unwrap();
    let work = store.take_a3_counters();
    let ops: Vec<_> = events.iter().map(text_event).collect();
    let reference = replay::<ReferenceText>(&ops).unwrap();
    assert_eq!(doc.visible(), reference.visible());
    assert_eq!(doc.control(), reference.control());
    assert_eq!(doc.undone(), reference.undone());
    assert_eq!(work.trusted_replay, (17 * k + 2 + 2 * width) as u64);
    assert_eq!((work.kernel_judgments, work.kernel_past_walk_steps), (0, 0));
    assert_eq!(work.replay_past_questions, (3 * n * k + 3 * k - 2) as u64);
    let s = k + k * (k + 1) / 2;
    let reads = (k + 2) * s + 2 * k * k + k * (2 * k + 1 + k % 2) * s;
    let steps = per_cover * reads;
    assert_eq!(work.kernel_stored_cover_steps, steps as u64);
}

/// Each new revert lists its undo and the preceding revert. Alternate
/// inserts on this branch and z. Then join every head and fork at c0.
fn extend_text(world: &World, levels: &[[OpId; 3]], events: &mut Vec<Signed>, k: usize) {
    let at = events.len() - k;
    let [a, b, _] = levels[4 * k];
    for i in 0..k {
        let mut targets = vec![events[at + i].id];
        if i > 0 {
            targets.push(events.last().unwrap().id);
            targets.sort_unstable();
        }
        let op = Payload::Revert {
            targets: targets.clone(),
        };
        events.push(text_op(world, "c0", op, &targets, &[], 3000 + i as u64));
    }
    let mut tips = [events[0].id, events.last().unwrap().id];
    let mut add = |parents: &[OpId], s| {
        let op = text_op(
            world,
            "c0",
            insert(0, s),
            parents,
            &[],
            4000 + events.len() as u64,
        );
        let id = op.id;
        events.push(op);
        id
    };
    for i in 0..k {
        tips[i % 2] = add(&[tips[i % 2]], "x");
    }
    let mut heads = vec![tips[0], tips[1], a, b];
    for _ in 0..k {
        heads = vec![add(&heads, "m"), add(&[levels[0][0]], "y")];
    }
}

#[test]
fn hot_signed_incomparable_covers() {
    for k in [2, 9] {
        signed_chains(false, k, 0);
        signed_chains(true, k, 0);
    }
    signed_chains(true, 9, 9);
}
