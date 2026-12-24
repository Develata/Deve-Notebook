use crate::fixture::{
    admit, first_doc, hot_options, ingest, make_doc, move_node, seed, start, tree, undo_for,
};
use crate::harness::{frame, insert, signed, text_op};
use crate::persistent::{Directory, NO_TIME};
use crate::support::{Signed, World, repo};
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_ledger::store::{Counters, Options, Store, StoreError};
use deve_model::{DocId, NodeId, NodeRef, OpId, Payload, Target, TextEvent, TextOp, TreeMove};
use std::time::Instant;

fn gate(c: &Counters, load_rows: u64) {
    assert_eq!(c.judgment_kernel_walk_steps, 0, "judgment past walked");
    assert_eq!(c.stage_reruns, 0);
    assert_eq!(c.walk_visits, 0);
    assert_eq!(c.kernel_replay, 0);
    assert_eq!(c.stored_row_predicates, 0);
    assert_eq!(c.kernel_judgments, 0);
    assert_eq!(c.kernel_past_walk_steps, 0);
    assert_eq!(c.trusted_replay, load_rows);
    assert_eq!(c.replica_load_frames, load_rows);
    for judgment in &c.judgments {
        assert!(judgment.dependency_frames.len() <= 1);
        assert!(
            judgment
                .dependency_frames
                .iter()
                .all(|id| Some(*id) == judgment.grant)
        );
    }
}

fn warm_group_f(n: usize) {
    crate::group_f::group_f(n, true, |_, store| {
        ["reach_L_chain", "reach_R_chain"]
            .map(|table| store.table_rows(table).unwrap().len() as u64)
    });
}

#[test]
fn hot_h2_group_f_1k() {
    warm_group_f(1_000);
}

#[test]
fn hot_h2_group_f_10k() {
    warm_group_f(10_000);
}

#[test]
#[ignore = "100,000 admitted operations and a full cache comparison"]
fn hot_h2_group_f_100k() {
    warm_group_f(100_000);
}

fn tree_revert_chain(n: usize, walking: bool) -> (Counters, OpId, OpId) {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0"]);
    let doc = first_doc(&world);
    let moved = tree(&world, &[world.id("c0")], move_node(doc, "notes.md"), 1000);
    let undo = tree(&world, &[moved.id], undo_for(&moved), 1001);
    let mut history = vec![moved, undo.clone()];
    for i in 0..n {
        history.push(tree(
            &world,
            &[history.last().unwrap().id],
            move_node(doc, "notes.md"),
            2000 + i as u64,
        ));
    }
    ingest(&mut store, &history);
    let revert = tree(
        &world,
        &[history.last().unwrap().id],
        Payload::Revert {
            targets: vec![undo.id],
        },
        1_000_000,
    );
    store.test_set_walking_judgment(walking);
    store.set_a3_counting(true);
    let start = Instant::now();
    admit(&mut store, &revert);
    let c = store.take_a3_counters();
    eprintln!(
        "A1 tree N={n} elapsed={:?} walks={} questions={} reads={}",
        start.elapsed(),
        c.judgment_kernel_walk_steps,
        c.judgment_kernel_questions,
        c.judgment_kernel_index_reads
    );
    (c, undo.id, revert.id)
}

fn check_tree_revert_chain(n: usize) {
    let (c, undo, revert) = tree_revert_chain(n, false);
    gate(&c, 0);
    assert_eq!(c.judgment_kernel_questions, 1);
    // One empty-root parent. D78 spends the original two probe reads,
    // then one member row to complete the map.
    assert_eq!(c.judgment_kernel_index_reads, 3);
    let work = c.kernel_questions[0].work;
    assert_eq!(
        (work.map_op_rows, work.map_node_rows, work.size_rows),
        (1, 0, 0)
    );
    assert_eq!(c.kernel_questions[0].candidate, undo);
    assert_eq!(c.kernel_questions[0].event, revert);
}

/// Many undos of one intent (D114). An `Undo` asks about the one before it,
/// not about what that one covers, and neither a judgment nor a load walks a
/// past to validate. A late move makes the covers incomplete; from then on a
/// `Revert` and a load find them again by a pass, in a counter of its own.
#[test]
fn hot_a1_repeated_undos_of_one_intent() {
    const MOVES: usize = 40;
    const UNDOS: usize = 30;
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0"]);
    let doc = first_doc(&world);
    let mut last = world.id("c0");
    let mut moves = Vec::new();
    for _ in 0..MOVES {
        moves.push(tree(&world, &[last], move_node(doc, "notes.md"), 1000));
        last = moves.last().unwrap().id;
    }
    ingest(&mut store, &moves);
    store.set_a3_counting(true);
    let mut undos = Vec::new();
    for i in 0..UNDOS {
        let undo = tree(&world, &[last], undo_for(&moves[0]), 2000 + i as u64);
        admit(&mut store, &undo);
        let c = store.take_a3_counters();
        gate(&c, 0);
        // The first asks about every move. Each later one has the one
        // before it as its parent.
        assert_eq!(
            c.judgment_kernel_questions,
            if i == 0 { MOVES as u64 } else { 0 }
        );
        assert_eq!(c.judgment_kernel_stored_cover_steps, 0);
        last = undo.id;
        undos.push(undo);
    }
    let revert =
        |targets, parent, intent| tree(&world, &[parent], Payload::Revert { targets }, intent);
    let first = revert(vec![undos[0].id], last, 3000);
    admit(&mut store, &first);
    let c = store.take_a3_counters();
    gate(&c, 0);
    assert_eq!(c.judgment_kernel_stored_cover_steps, 0);

    // Of the same intent, beside the second move.
    let late = tree(&world, &[moves[0].id], move_node(doc, "late.md"), 1000);
    admit(&mut store, &late);
    let c = store.take_a3_counters();
    gate(&c, 0);
    assert_eq!(c.judgment_kernel_stored_cover_steps, 0);
    let second = revert(vec![undos[1].id], first.id, 3001);
    admit(&mut store, &second);
    let c = store.take_a3_counters();
    gate(&c, 0);
    assert_eq!(c.judgment_kernel_questions, 1);
    // The past of the second undo down to the first move: the first undo
    // and the moves.
    assert_eq!(c.judgment_kernel_stored_cover_steps, MOVES as u64 + 1);

    // The load at open passes once for each undo that is in effect.
    store.close().unwrap();
    let options = Options {
        a3_counting: true,
        ..hot_options(u64::MAX)
    };
    let store = Store::open(&dir.0, repo("R1"), options, NO_TIME).unwrap();
    let c = store.take_a3_counters();
    assert_eq!((c.kernel_judgments, c.kernel_past_walk_steps), (0, 0));
    assert_eq!(c.replay_past_questions, MOVES as u64 + 2);
    let passes: usize = (2..UNDOS).map(|before| MOVES + before).sum();
    assert_eq!(c.kernel_stored_cover_steps, passes as u64);
}

/// A load that ends in an error still reports the passes it made. The error
/// is that of one wrong row of the index: `V` takes over what `U` covers on
/// another branch, and a late move then shows that the length is wrong (the
/// Codex review of 2026-12-25, B2).
#[test]
fn hot_a1_a_failed_load_reports_its_passes() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0"]);
    let doc = first_doc(&world);
    let mut history: Vec<Signed> = Vec::new();
    let mut line = |intents: &[u64], first: OpId| {
        let mut last = first;
        for &intent in intents {
            history.push(tree(&world, &[last], move_node(doc, "notes.md"), intent));
            last = history.last().unwrap().id;
        }
        history.len() - 1
    };
    let one = line(&[1000; 9], world.id("c0"));
    let two = line(
        &[2001, 2002, 2003, 2004, 2005, 2006, 2007, 2008, 2009, 1000],
        world.id("c0"),
    );
    let ninth = history[two - 1].id;
    let target = history[0].clone();
    let u = tree(&world, &[history[one].id], undo_for(&target), 3000);
    let cancel = tree(
        &world,
        &[u.id],
        Payload::Revert {
            targets: vec![u.id],
        },
        3001,
    );
    let v = tree(&world, &[history[two].id], undo_for(&target), 3002);
    let late = tree(&world, &[world.id("c0")], move_node(doc, "late.md"), 1000);
    let u_id = u.id;
    history.extend([u, cancel, v, late]);
    ingest(&mut store, &history);
    store.set_a3_counting(true);
    store.test_load_tree().unwrap();
    // `V` covers one move, in a list, and `U` is not in force.
    assert_eq!(store.take_a3_counters().kernel_stored_cover_steps, 0);

    store.test_swap_replay_row(u_id, ninth).unwrap();
    let error = store.test_load_tree().unwrap_err();
    assert!(matches!(error, StoreError::StoreCorrupt("tree replay")));
    // The ten moves of `V`'s branch.
    let c = store.take_a3_counters();
    assert_eq!((c.kernel_judgments, c.kernel_past_walk_steps), (0, 0));
    assert_eq!(c.kernel_stored_cover_steps, 10);
}

#[test]
fn hot_a1_tree_revert_chain() {
    for n in [1_000, 10_000] {
        check_tree_revert_chain(n);
    }
}

#[test]
#[ignore = "100,000 admitted tree operations"]
fn hot_a1_tree_revert_chain_100k() {
    check_tree_revert_chain(100_000);
}

#[test]
fn hot_a1_walking_tree_revert_chain() {
    let [short, long] = [1_000, 10_000].map(|n| {
        let (c, _, _) = tree_revert_chain(n, true);
        c.judgment_kernel_walk_steps
    });
    assert!(
        short > 0 && long > short,
        "walking tree steps: {short}, {long}"
    );
}

#[test]
fn hot_a1_text_cover_and_tree_v4() {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    let first = world.get("t0");
    let mut twin = text_op(&world, "c0", insert(0, "x"), &[], &[world.id("c0")], 1100).op;
    twin.intent = first.op.intent;
    let twin = signed(twin, "D1");
    admit(&mut store, &twin);
    let undo = text_op(&world, "c0", undo_for(first), &[first.id], &[], 1101);
    store.set_a3_counting(true);
    admit(&mut store, &undo);
    let c = store.take_a3_counters();
    gate(&c, 0);
    assert_eq!(c.hot_hits, 1);
    assert_eq!(c.judgment_kernel_questions, 2);
    assert!(c.kernel_questions.iter().any(|q| q.candidate == first.id));
    assert!(c.kernel_questions.iter().any(|q| q.candidate == twin.id));
    eprintln!(
        "A1 text cover questions={} reads={}",
        c.judgment_kernel_questions, c.judgment_kernel_index_reads
    );

    let left = tree(&world, &[world.id("c0")], make_doc("left.md"), 2000);
    let right = tree(&world, &[world.id("c0")], make_doc("right.md"), 2001);
    admit(&mut store, &left);
    admit(&mut store, &right);
    let merged = tree(
        &world,
        &[left.id, right.id],
        Payload::Move(TreeMove {
            child: NodeRef::Existing(NodeId(left.id.0)),
            new_parent: NodeId::ROOT,
            name: "left.md".into(),
        }),
        2002,
    );
    let after = tree(
        &world,
        &[merged.id],
        move_node(NodeId(left.id.0), "left2.md"),
        2003,
    );
    admit(&mut store, &merged);
    store.take_a3_counters();
    admit(&mut store, &after);
    let c = store.take_a3_counters();
    gate(&c, 0);
    assert_eq!(c.judgment_kernel_questions, 1);
    assert_eq!(c.kernel_questions[0].candidate, left.id);
    eprintln!(
        "A1 V4 questions={} reads={}",
        c.judgment_kernel_questions, c.judgment_kernel_index_reads
    );
    store.test_check_hot().unwrap();
}

fn oracle_fixture() -> (Directory, Store, DocId, Signed) {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0", "t0", "tX"]);
    // The sole parent is an earlier insert rather than the current
    // frontier, so the append reaches the critical-prefix check.
    let next = text_op(&world, "c0", insert(0, "Y"), &[world.id("t0")], &[], 1200);
    (dir, store, first_doc(&world), next)
}

#[test]
fn hot_a1_debug_oracle_append() {
    let (_dir, mut store, _doc, next) = oracle_fixture();
    #[cfg(debug_assertions)]
    {
        let mut reference = store.test_load_text(_doc).unwrap();
        let before = reference.replay_counters().past_walk_steps.oracle;
        reference.apply(&text_event(&next)).unwrap();
        assert!(reference.replay_counters().past_walk_steps.oracle > before);
    }
    store.set_a3_counting(true);
    admit(&mut store, &next);
    let c = store.take_a3_counters();
    gate(&c, 0);
    assert_eq!(c.hot_hits, 1);
}
#[cfg(debug_assertions)]
#[test]
fn hot_a1_walking_debug_oracle_append() {
    let (_dir, mut store, _doc, next) = oracle_fixture();
    store.test_set_walking_judgment(true);
    store.set_a3_counting(true);
    admit(&mut store, &next);
    let c = store.take_a3_counters();
    eprintln!(
        "A1 walking text: walks={} oracle={}",
        c.judgment_kernel_walk_steps, c.judgment_kernel_oracle_steps
    );
    assert!(c.judgment_kernel_walk_steps > 0);
    assert!(c.judgment_kernel_oracle_steps > 0);
    assert_eq!(c.hot_hits, 1);
}

fn text_event(s: &Signed) -> TextEvent {
    let op = match &s.op.payload {
        Payload::Insert { pos, text } => TextOp::Insert {
            pos: *pos,
            text: text.clone(),
        },
        Payload::Undo { target } => TextOp::Undo { target: *target },
        _ => panic!("H3 fixture payload"),
    };
    TextEvent {
        id: s.id,
        author: s.op.author,
        intent: s.op.intent,
        op,
        text_parents: s.op.parents.clone(),
        auth_deps: s.op.auth_deps.clone(),
    }
}

fn compare_text(store: &Store, world: &World, reference: &EgWalkerText) {
    let cold = store.test_load_text(first_doc(world)).unwrap();
    assert_eq!(cold.visible(), reference.visible());
    assert_eq!(cold.undone(), reference.undone());
    assert_eq!(cold.control(), reference.control());
    assert_eq!(cold.applied_frontier(), reference.applied_frontier());
    store.test_check_hot().unwrap();
}

#[test]
fn hot_h3_load_and_continue_at_scale() {
    for n in [1_000, 10_000] {
        load_and_continue(n);
    }
}

#[test]
#[ignore = "100,000 admitted text operations"]
fn hot_h3_load_and_continue_100k() {
    load_and_continue(100_000);
}

fn load_and_continue(n: usize) {
    let dir = Directory::new();
    let world = World::build();
    let mut store = start(&dir, hot_options(u64::MAX));
    seed(&mut store, &world, &["g1", "c0", "t0"]);
    let first = world.get("t0");
    let fork = text_op(&world, "c0", insert(0, "β"), &[], &[world.id("c0")], 1500);
    let undo = text_op(&world, "c0", undo_for(first), &[first.id], &[], 1501);
    let mut prev: Vec<OpId> = vec![fork.id, undo.id];
    let mut history = vec![fork, undo];
    for i in 3..n {
        let next = text_op(&world, "c0", insert(0, "x"), &prev, &[], 2_000 + i as u64);
        prev = vec![next.id];
        history.push(next);
    }
    ingest(&mut store, &history);
    let mut reference = EgWalkerText::default();
    reference.apply(&text_event(first)).unwrap();
    for op in &history {
        reference.apply(&text_event(op)).unwrap();
    }
    compare_text(&store, &world, &reference);
    let doc = first_doc(&world);
    let load = store.test_profile_load(Target::Doc(doc), true).unwrap();
    let old = store.test_profile_load(Target::Doc(doc), false).unwrap();
    let hot = text_op(&world, "c0", insert(0, "!"), &prev, &[], 1_000_000);
    store.set_a3_counting(true);
    store.take_a3_counters();
    let start = Instant::now();
    admit(&mut store, &hot);
    let hot_time = start.elapsed();
    gate(&store.take_a3_counters(), 0);
    reference.apply(&text_event(&hot)).unwrap();
    compare_text(&store, &world, &reference);
    store.close().unwrap();
    let mut store = crate::fixture::open(&dir, hot_options(u64::MAX));
    store.set_a3_counting(true);
    let next = text_op(&world, "c0", insert(0, "?"), &[hot.id], &[], 1_000_001);
    let start = Instant::now();
    let response = store.deliver(&frame(&next), NO_TIME).unwrap();
    let cold_time = start.elapsed();
    assert_eq!(
        response,
        deve_ledger::Response::New(deve_ledger::State::Admitted)
    );
    gate(&store.take_a3_counters(), n as u64 + 1);
    reference.apply(&text_event(&next)).unwrap();
    compare_text(&store, &world, &reference);
    eprintln!("H3 N={n} hot={hot_time:?} cold={cold_time:?} trusted={load:?} walking={old:?}");
}
