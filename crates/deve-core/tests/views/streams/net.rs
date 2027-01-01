//! D133. A commit as an event, a stream step and two independent snapshots.
use super::*;
use deve_core::{Point, with_point_observer};
use deve_model::{NodeKind, NodeRef, Target, TreeMove};
use std::cell::Cell;
use std::rc::Rc;

#[path = "../../../../deve-ledger/tests/common/allocations.rs"]
mod allocations;

fn movement(w: &World, n: u64, parent: OpId, child: NodeRef, name: String) -> Signed {
    move_to(w, n, parent, child, NodeId::ROOT, name)
}

fn move_to(
    w: &World,
    n: u64,
    parent: OpId,
    child: NodeRef,
    destination: NodeId,
    name: String,
) -> Signed {
    let mut op = w.get("c0").op.clone();
    op.intent = IntentId::from_u64(1000 + n);
    op.parents = [parent].into();
    op.payload = Payload::Move(TreeMove {
        child,
        new_parent: destination,
        name,
    });
    signed(op, "D1")
}

// Rebuild from the signed log at the branch heads. In particular, get the
// kind from the creation, not from the event or the stream under test.
fn snapshot(e: &Engine, branch: BranchId) -> BTreeMap<NodeId, Node> {
    e.test_reader()
        .at_cut(|cut| {
            let heads = cut.heads(Target::Tree, branch)?;
            let (tree, _) = cut.tree_view(&heads, branch)?.unwrap();
            let mut nodes = BTreeMap::new();
            for (id, entry) in tree.nodes() {
                let kind = cut.header(OpId(id.0))?.unwrap().creates.unwrap();
                nodes.insert(
                    id,
                    Node {
                        id,
                        kind,
                        parent: entry.parent,
                        name: entry.name,
                    },
                );
            }
            Ok(nodes)
        })
        .unwrap()
}

#[test]
fn signed_batches_match_cold_tree_differences_on_each_branch() {
    let w = World::build();
    let x = id(&w, "m3");
    let created = movement(&w, 1, w.id("m3"), NodeRef::New(NodeKind::Dir), "y".into());
    let y = NodeId(created.id.0);
    let place = |n, parent, child, destination, name: &str| {
        move_to(
            &w,
            n,
            parent,
            NodeRef::Existing(child),
            destination,
            name.into(),
        )
    };
    // Schedule the lower timestamp second, independent of the signed IDs.
    let mut opposing = [
        place(1100, created.id, x, y, "x"),
        place(1101, created.id, y, x, "y"),
    ];
    opposing.sort_by_key(|op| op.id);
    let [low, high] = opposing;
    let mut op = low.op.clone();
    op.parents = [low.id, high.id].into();
    op.payload = Payload::Undo {
        target: IntentKey {
            author: op.author,
            intent: op.intent,
        },
    };
    op.intent = IntentId::from_u64(1102);
    let undo = signed(op.clone(), "D1");
    op.parents = [undo.id].into();
    op.payload = Payload::Revert {
        targets: vec![undo.id],
    };
    op.intent = IntentId::from_u64(1103);
    let revert = signed(op, "D1");
    let doc = id(&w, "c0");
    let trash = place(1104, revert.id, doc, NodeId::TRASH, "gone");
    let restored = place(1105, trash.id, doc, NodeId::ROOT, "notes.md");
    let mut proposed = place(1106, restored.id, doc, y, "proposal").op;
    proposed.branch = branch("B");
    let proposed = signed(proposed, "D1");
    let batches: &[(&[&Signed], usize)] = &[
        (
            &[w.get("c0"), w.get("m1"), w.get("m2"), w.get("m3"), &created],
            4,
        ),
        (&[&high], 1),
        (&[&low], 2),
        (&[&undo], 2),
        (&[&revert], 2),
        (&[&trash, &restored], 0),
        (&[&proposed], 1),
    ];
    let branches = [MAIN, branch("B"), branch("C")];
    for budget in [0, u64::MAX] {
        let mut run = Follow::new(&w, budget, &[budget == 0], 1);
        for &(batch, count) in batches {
            let before = branches.map(|b| snapshot(&run.engine, b));
            let position = run.engine.delivery_position().number;
            run.deliver(batch);
            let event = &run.events[&(position + 1)];
            assert_eq!(event.admissions.len(), batch.len());
            for (branch, old) in branches.into_iter().zip(before) {
                let new = snapshot(&run.engine, branch);
                let union: BTreeSet<_> = old.keys().chain(new.keys()).copied().collect();
                let expected: Vec<_> = union
                    .into_iter()
                    .filter(|id| old.get(id) != new.get(id))
                    .map(|id| TreeChange {
                        id,
                        before: old.get(&id).cloned(),
                        after: new.get(&id).cloned(),
                    })
                    .collect();
                let visible = deve_ledger::visible(&batch[0].op, branch);
                assert_eq!(expected.len(), if visible { count } else { 0 });
                let view = event
                    .views
                    .iter()
                    .find(|v| v.branch == branch && v.scope == Scope::Tree)
                    .unwrap();
                assert_eq!(view.delta, ViewDelta::Tree(expected));
            }
            // One change a page, applied to the prior state and compared
            // with the snapshot and event. Exercise kept and rebuilt steps.
            run.drain();
        }
        let pos = run.engine.delivery_position();
        run.deliver(&[&low, &undo]);
        assert_eq!(run.engine.delivery_position(), pos);
        assert_eq!(run.engine.test_recorded_served() > 0, budget != 0);
        run.resume_everywhere();
    }
}

#[test]
fn a_late_move_still_checks_the_other_child_without_a_listener() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    admit_names(&mut e, &w, &["g1", "c0", "m1", "m2", "m3"]);
    let x = id(&w, "m3");
    let dir = NodeRef::New(NodeKind::Dir);
    let y = movement(&w, 1, OpId(x.0), dir, "y".into());
    let z = move_to(&w, 2, y.id, dir, x, "z".into());
    let other = movement(&w, 3, z.id, dir, "other".into());
    let high = move_to(
        &w,
        4,
        other.id,
        NodeRef::Existing(x),
        NodeId(y.id.0),
        "x".into(),
    );
    let late = move_to(
        &w,
        5,
        z.id,
        NodeRef::Existing(NodeId(y.id.0)),
        NodeId(z.id.0),
        "y".into(),
    );
    admit(&mut e, &[&y, &z, &other, &high]);
    // y under z under x makes the higher move of x under y skip. The
    // incoming op mentions only y and z. Only the net diff needs x's kind.
    let before = e.delivery_position();
    // The test-only admission oracle walks *all* dependencies. Use the
    // product's indexed membership so the corruption reaches publication.
    e.test_store().set_shadow_oracle(false);
    e.test_store().test_edit_raw_row("ops", &x.0, None).unwrap();
    let seen = Rc::new(Cell::new(false));
    let hit = seen.clone();
    let result = with_point_observer(
        move |point, _| {
            if point == Point::EventsBegin {
                hit.set(true)
            }
        },
        || e.deliver_product_slice(&[&frame(&late)], DeliverySliceLimits::default(), CLOCK),
    );
    assert!(seen.get(), "{result:?}");
    assert!(
        matches!(
            result,
            Err(StoreError::StoreCorrupt("missing admitted header"))
        ),
        "{result:?}"
    );
    assert_eq!(e.delivery_position(), before);
    assert!(matches!(
        e.test_reader().initialized(),
        Err(StoreError::StoreStopped)
    ));
}

// The phase includes the update, kind reads and publication. No listener or
// stream mark should be needed to take this path on the resident MAIN tree.
fn event_cost(e: &mut Engine, op: &Signed) -> (usize, usize) {
    let cost = Rc::new(Cell::new(None));
    let seen = cost.clone();
    let start = Cell::new(None);
    with_point_observer(
        move |point, _| match point {
            Point::EventsBegin => start.set(Some((
                allocations::start_peak(),
                allocations::snapshot().allocations,
            ))),
            Point::EventsEnd => {
                let (live, count) = start.take().unwrap();
                let end = allocations::snapshot();
                seen.set(Some((end.peak - live, end.allocations - count)));
            }
            _ => {}
        },
        || admit(e, &[op]),
    );
    cost.get().unwrap()
}

#[test]
fn a_rename_copies_no_unrelated_names_in_an_event_or_stream() {
    use std::alloc::Layout;
    let w = World::build();
    // Both trees have spare log slots. Distinctive lengths count the
    // untouched names separately from the whole phase's peak.
    let layouts = [173, 179].map(|n| Layout::array::<u8>(n).unwrap());
    let mut copies = Vec::new();
    for n in [256, 1024] {
        let (_dir, mut e) = engine(u64::MAX);
        e.test_set_mark_commits(0);
        admit_names(&mut e, &w, &["g1", "c0"]);
        let mut head = w.id("c0");
        let mut ops = Vec::new();
        for i in 0..n {
            let name = format!("{i:0>width$}", width = layouts[i % 2].size());
            let op = movement(&w, i as u64, head, NodeRef::New(NodeKind::Dir), name);
            head = op.id;
            ops.push(op);
        }
        admit(&mut e, &ops.iter().collect::<Vec<_>>());
        let (tree, _) = e
            .test_reader()
            .tree_view(&[head].into(), MAIN)
            .unwrap()
            .unwrap();
        let (_, control) = allocations::with_layouts(layouts, || {
            let maps = (tree.nodes(), tree.nodes());
            assert_eq!(maps.0.len(), n + 1);
            assert_eq!(maps.0, maps.1);
        });
        assert_eq!((control.allocations, control.frees), (2 * n, 2 * n));
        let mut client = Client::open(&mut e, MAIN, Scope::Tree);
        let child = NodeRef::Existing(id(&w, "c0"));
        let first = movement(&w, 2000, head, child, "first".into());
        let second = movement(&w, 2001, first.id, child, "second".into());
        let (peak, _) = event_cost(&mut e, &first);
        let ((_, event), _) = allocations::with_layouts(layouts, || event_cost(&mut e, &second));
        // Read the first step cold and advance its replica by the second.
        assert_eq!(client.commit(&mut e, 8, &mut |_| {}).unwrap().tree.len(), 1);
        let loads = e.view_loads();
        let (read, stream) =
            allocations::with_layouts(layouts, || client.commit(&mut e, 8, &mut |_| {}).unwrap());
        assert_eq!(loads, e.view_loads());
        assert_eq!(read.tree.len(), 1);
        assert_eq!(read.tree[0].before.as_ref().unwrap().name, "first");
        assert_eq!(read.tree[0].after.as_ref().unwrap().name, "second");
        eprintln!(
            "nodes={} peak={peak} control={} control_peak={} event={event} stream={}",
            n + 1,
            control.allocations,
            control.peak,
            stream.allocations
        );
        copies.push((event, stream.allocations, peak < control.peak));
    }
    assert_eq!(copies, [(0, 0, true); 2]);
}

#[test]
fn an_unobserved_resident_document_still_checks_its_version() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    admit_names(&mut e, &w, &["g1", "c0", "m1", "m2", "m3"]);
    document(&mut e, MAIN, &At::Tip, id(&w, "c0"));
    assert_eq!(e.test_marks(), 0);
    let before = e.delivery_position();
    // The text does not depend on m3. Forming the document version
    // must still compare the tree head with the new text head.
    e.test_store().set_shadow_oracle(false);
    e.test_store()
        .test_edit_raw_row("reach_L_op", &w.id("m3").0, None)
        .unwrap();
    let entered = Rc::new(Cell::new(false));
    let hit = entered.clone();
    let result = with_point_observer(
        move |point, _| {
            if point == Point::EventsBegin {
                hit.set(true);
            }
        },
        || {
            e.deliver_product_slice(
                &[&frame(w.get("t0"))],
                DeliverySliceLimits::default(),
                CLOCK,
            )
        },
    );
    assert!(entered.get(), "{result:?}");
    assert!(
        matches!(result, Err(StoreError::StoreCorrupt("reach_L_op"))),
        "{result:?}"
    );
    assert_eq!(e.delivery_position(), before);
    assert!(matches!(
        e.test_reader().initialized(),
        Err(StoreError::StoreStopped)
    ));
}

#[test]
fn a_rename_only_copies_changed_names_for_consumers_of_the_placements() {
    use std::alloc::Layout;
    let w = World::build();
    let doc = id(&w, "c0");
    let child = NodeRef::Existing(doc);
    let first = movement(&w, 1, w.id("c0"), child, "x".repeat(173));
    let second = movement(&w, 2, first.id, child, "y".repeat(179));
    let layouts = [173, 179].map(|n| Layout::array::<u8>(n).unwrap());
    let measure = |listen: bool, mark: bool, folder: bool| {
        let (_dir, mut e) = engine(u64::MAX);
        admit_names(&mut e, &w, &["g1", "c0"]);
        admit(&mut e, &[&first]);
        let mut client = Client::open(&mut e, MAIN, Scope::Tree);
        client.tree = snapshot(&e, MAIN);
        if mark {
            assert!(client.commit(&mut e, 8, &mut |_| {}).is_none());
        }
        // Even a document listener receives changes to the resident
        // tree. A connected folder needs only the changed IDs.
        let listener = listen.then(|| e.subscribe(MAIN, Scope::Document(doc)).unwrap());
        let _folder = folder.then(|| e.connect_folder(|_| false).unwrap());
        let ((_, copies), _) = allocations::with_layouts(layouts, || event_cost(&mut e, &second));
        let step = client.commit(&mut e, 8, &mut |_| {}).unwrap();
        assert_eq!(e.test_recorded_served(), u64::from(mark));
        assert_eq!(step.tree.len(), 1);
        assert_eq!(step.tree[0].id, doc);
        assert_eq!(step.tree[0].before.as_ref().unwrap().name, "x".repeat(173));
        assert_eq!(step.tree[0].after.as_ref().unwrap().name, "y".repeat(179));
        if let Some(listener) = listener {
            let event = listener.try_recv().unwrap();
            assert_eq!(event.position, client.position);
            let [tree, text] = &*event.views else {
                panic!("expected both scopes")
            };
            assert_eq!(tree.scope, Scope::Tree);
            assert_eq!(tree.version, client.version);
            assert_eq!(tree.delta, ViewDelta::Tree(step.tree.clone()));
            assert_eq!(text.scope, Scope::Document(doc));
            assert_eq!(text.delta, ViewDelta::Text(Vec::new()));
        }
        client.apply(&step);
        assert_eq!(client.tree, snapshot(&e, MAIN));
        client.check_state(&mut e);
        copies
    };
    let counts = [(false, false), (true, false), (false, true), (true, true)]
        .map(|(listen, mark)| [false, true].map(|folder| measure(listen, mark, folder)));
    eprintln!("copies by (listener, stream) without and with a folder: {counts:?}");
    // The log and placement update have a fixed cost. One consumer
    // needs the new name. Two also need a copy of both placements.
    let base = counts[0][0];
    assert_eq!(
        counts,
        [[base; 2], [base + 1; 2], [base + 1; 2], [base + 3; 2]]
    );
}
