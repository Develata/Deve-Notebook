//! What a base with many heads costs the writer, in ancestry probes.
use super::*;

const N: usize = 60;

fn peer(e: &mut Engine, n: usize, target: Target, below: [Frontier; 2], payload: Payload) -> OpId {
    let mut op = world().get("m1").op.clone();
    op.intent = IntentId::from_u64(70_000 + n as u64);
    op.target = target;
    [op.parents, op.auth_deps] = below;
    op.payload = payload;
    admit(e, &signed(&op, "D1"))
}

/// `N` documents created side by side, with one text op in each: the creations
/// and the text ops.
fn documents(e: &mut Engine) -> (Vec<OpId>, Vec<OpId>) {
    let head = world().id("m1");
    let (mut made, mut texts) = (Vec::new(), Vec::new());
    for i in 0..N {
        let new = Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: NodeId::ROOT,
            name: format!("d{i}"),
        });
        let made_at = [[head].into(), Frontier::root()];
        let doc = peer(e, 2 * i, Target::Tree, made_at, new);
        let text = Payload::Insert {
            pos: 0,
            text: "x".into(),
        };
        let target = Target::Doc(NodeId(doc.0));
        let below = [Frontier::root(), [doc].into()];
        texts.push(peer(e, 2 * i + 1, target, below, text));
        made.push(doc);
    }
    (made, texts)
}

/// Whether the base's tree is the current one is asked once, however many
/// times the base's positions are needed: here by the judgment and by the
/// refusal's detail.
#[test]
fn concurrent_tree_heads_are_compared_once() {
    let db = Db::host();
    let mut e = db.engine();
    let (made, texts) = documents(&mut e);
    let cmd = Command::TreeRestore {
        node: NodeId(made[0].0),
        base: CommandBase {
            base: texts.into_iter().collect(),
            ..base(5)
        },
        dst: NodeId::ROOT,
    };
    let cmd = request(cmd);
    for (n, budget) in [(1, 0), (2, 2048), (3, 32 << 20), (4, usize::MAX)] {
        e.test_set_frontier_budget(budget);
        let before = e.test_command_reads().membership;
        let got = receipt(run(&mut e, req("K", n), &cmd));
        let probes = (e.test_command_reads().membership - before) as usize;
        let want = Code::NotTrashedInBase.name();
        assert!(matches!(got.state, ReceiptState::Rejected { ref code, .. } if code == want));
        // Only its own text covers a creation. So one comparison of the N tree heads
        // with the N text heads takes 1 + 2 + .. + N probes, in whatever order.
        println!("budget={budget} logical memberships={probes}");
        let once = N * (N + 1) / 2;
        if budget <= 2048 {
            assert!((once..once + 2 * N).contains(&probes), "{probes}");
        } else {
            // 119 head probes through the switch, then one logical
            // membership per remaining creation (56 completed-map hits).
            assert_eq!(probes, 119 + 56);
        }
    }
}

#[test]
fn recorded_join_and_lazy_threshold() {
    let db = Db::host();
    let mut e = db.engine();
    let creation = |kind, name| {
        Payload::Move(TreeMove {
            child: NodeRef::New(kind),
            new_parent: NodeId::ROOT,
            name,
        })
    };
    let docs: Vec<_> = (0..N)
        .map(|i| {
            peer(
                &mut e,
                2 * i,
                Target::Tree,
                [[world().id("m1")].into(), Frontier::root()],
                creation(NodeKind::Doc, format!("d{i}")),
            )
        })
        .collect();
    let join = peer(
        &mut e,
        2 * N,
        Target::Tree,
        [docs.iter().copied().collect(), Frontier::root()],
        creation(NodeKind::Dir, "all".into()),
    );
    let mut heads = vec![world().id("t0")];
    let mut edits = Vec::new();
    for (i, &doc) in docs.iter().enumerate() {
        let target = Target::Doc(NodeId(doc.0));
        let text = || Payload::Insert {
            pos: 0,
            text: "x".into(),
        };
        let start = peer(
            &mut e,
            2 * i + 1,
            target,
            [Frontier::root(), [join].into()],
            text(),
        );
        let edit = peer(
            &mut e,
            2 * N + 1 + i,
            target,
            [[start].into(), Frontier::root()],
            text(),
        );
        edits.push(edit);
        heads.push(if i % 2 == 0 { start } else { edit });
    }
    let base: Frontier = heads.into_iter().collect();
    let edited: Frontier = edits.iter().copied().collect();
    e.test_store().test_pre_d78(true);
    e.test_reader()
        .at_cut(|cut| {
            use deve_ledger::store::with_hook_counts;
            let single = [edits[0]].into();
            let (small, c) = with_hook_counts(|| cut.text_view(NodeId(docs[0].0), &single, MAIN));
            assert_eq!(small?.unwrap().0.text(), "xx");
            assert_eq!(c.reach_rows + c.reach_nodes, 4);
            let (wide, c) = with_hook_counts(|| {
                for &doc in &docs {
                    assert_eq!(
                        cut.text_view(NodeId(doc.0), &edited, MAIN)?
                            .unwrap()
                            .0
                            .text(),
                        "xx"
                    );
                }
                Ok::<_, deve_ledger::store::StoreError>(())
            });
            wide?;
            println!(
                "pre-D78 wide reads {} nodes {}",
                c.reach_rows, c.reach_nodes
            );
            assert_eq!(c.reach_rows + c.reach_nodes, 11268);
            Ok(())
        })
        .unwrap();
    e.test_store().test_pre_d78(false);
    e.test_reader()
        .at_cut(|cut| {
            let work = cut.test_frontier(&base, false)?.work();
            assert_eq!((work.map_op_rows, work.map_node_rows), (61, 418));
            let single = [edits[0]].into();
            use deve_ledger::store::with_hook_counts;
            for budget in [0, usize::MAX] {
                cut.test_set_frontier_budget(budget);
                let (small, counts) =
                    with_hook_counts(|| cut.text_view(NodeId(docs[0].0), &single, MAIN));
                assert_eq!(small?.unwrap().0.text(), "xx");
                assert_eq!(
                    counts.reach_rows + counts.reach_nodes,
                    4 + u64::from(budget != 0)
                );
                assert_eq!(counts.frontier_builds, 0);
                println!(
                    "single budget {budget} reads {} nodes {} builds {}",
                    counts.reach_rows, counts.reach_nodes, counts.frontier_builds
                );
                for shared in [false, true] {
                    let selection = cut.for_frontier_l(&edited);
                    let load = |doc| {
                        if shared {
                            selection.text_view(doc, &edited, MAIN)
                        } else {
                            cut.text_view(doc, &edited, MAIN)
                        }
                    };
                    let (result, counts) = with_hook_counts(|| {
                        for &doc in &docs {
                            let (text, _) = load(NodeId(doc.0))?.unwrap();
                            assert_eq!(text.text(), "xx");
                        }
                        Ok::<_, deve_ledger::store::StoreError>(())
                    });
                    result?;
                    let expected = match (budget, shared) {
                        (0, _) => (7728, 0),
                        (_, false) => (9558, 0),
                        (_, true) => (7861, 1),
                    };
                    assert_eq!(
                        (
                            counts.reach_rows + counts.reach_nodes,
                            counts.frontier_builds
                        ),
                        expected
                    );
                    println!(
                        "shared {shared} budget {budget} reads {} nodes {} builds {}",
                        counts.reach_rows, counts.reach_nodes, counts.frontier_builds
                    );
                }
            }
            let mut q = cut.frontier_l(&single);
            for &d in &docs[..3] {
                assert_eq!(q.contains(d)?, Some(true));
            }
            let w = q.work();
            assert_eq!(
                (w.map_op_rows, w.map_node_rows, w.size_rows, w.probes),
                (0, 0, 1, 3)
            );
            let mut q = cut.frontier_l(&edited);
            let limit = (N * 122) as u64;
            loop {
                let before = q.work();
                assert!(
                    before.op_rows + before.node_rows - before.size_rows - before.map_op_rows
                        <= limit
                );
                assert_eq!(q.contains(world().id("t0"))?, Some(false));
                let w = q.work();
                if w.map_node_rows != 0 {
                    let spent =
                        w.op_rows + w.node_rows - w.size_rows - w.map_op_rows - w.map_node_rows;
                    assert!(spent == limit);
                    assert_eq!((w.map_op_rows, w.map_node_rows, w.size_rows), (60, 416, 60));
                    for &d in &docs {
                        assert_eq!(q.contains(d)?, Some(true));
                    }
                    assert_eq!(q.work().op_rows - w.op_rows, 60);
                    assert_eq!(q.work().node_rows, w.node_rows);
                    println!("wide join {work:?}, switch {w:?}");
                    break;
                }
            }
            Ok(())
        })
        .unwrap();
}
