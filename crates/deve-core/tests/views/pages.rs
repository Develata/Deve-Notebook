use super::*;
use deve_core::{HistoryFilter, InclusionState, Node, ReadError, SnapshotPosition};
use deve_model::{NodeKind, NodeRef, TreeMove};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

const ONE: NonZeroUsize = NonZeroUsize::MIN;

fn create_node(mut op: Op, parent: NodeId, name: &str, kind: NodeKind) -> (Signed, Node) {
    op.payload = Payload::Move(TreeMove {
        child: NodeRef::New(kind),
        new_parent: parent,
        name: name.into(),
    });
    let op = signed(op, "D1");
    let node = Node {
        id: NodeId(op.id.0),
        parent,
        name: name.into(),
        kind,
    };
    (op, node)
}

fn tree_fixture(e: &mut Engine, w: &World) -> (Frontier, Vec<Node>) {
    admit_names(e, w, &["g1", "c0"]);
    let mut nodes = vec![Node {
        id: id(w, "c0"),
        parent: NodeId::ROOT,
        name: "notes.md".into(),
        kind: NodeKind::Doc,
    }];
    let mut heads = Vec::new();
    for (n, (name, parent)) in [
        ("notes.md", NodeId::ROOT),
        ("é", NodeId::ROOT),
        ("Z", NodeId::ROOT),
        ("gone", NodeId::TRASH),
    ]
    .into_iter()
    .enumerate()
    {
        let mut op = w.get("m1").op.clone();
        op.intent = IntentId::from_u64(2000 + n as u64);
        let (op, node) = create_node(op, parent, name, NodeKind::Doc);
        admit(e, &[&op]);
        heads.push(op.id);
        nodes.push(node);
    }
    (heads.into_iter().collect(), nodes)
}

#[test]
fn views_tree_list_name_bytes_and_id_ties() {
    let (_dir, mut e) = engine(u64::MAX);
    let w = World::build();
    let (version, mut nodes) = tree_fixture(&mut e, &w);
    nodes.retain(|n| n.parent == NodeId::ROOT);
    nodes.sort_by(|a, b| (a.name.as_bytes(), a.id).cmp(&(b.name.as_bytes(), b.id)));
    let mut cursor = None;
    for (i, node) in nodes.iter().enumerate() {
        let page = e
            .tree_list(MAIN, &At::Tip, NodeId::ROOT, cursor.as_ref(), ONE)
            .unwrap();
        assert_eq!(page.version, version);
        assert_eq!(page.items, std::slice::from_ref(node));
        cursor = page.next;
        if i + 1 < nodes.len() {
            let c = cursor.as_ref().unwrap();
            assert_eq!(c.position(), &(node.name.clone(), node.id));
            assert_eq!(c.version(), &version);
        }
        if i == 0 {
            admit_names(&mut e, &w, &["m1"]);
        }
    }
    assert!(cursor.is_none());
}

#[test]
fn views_tree_list_pages_match_sorted_children() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    let (version, nodes) = tree_fixture(&mut e, &w);
    assert_list_pages(&mut e, &version, &nodes, NodeId::ROOT);
}

fn assert_list_pages(e: &mut Engine, version: &Frontier, nodes: &[Node], parent: NodeId) {
    let mut children: Vec<_> = nodes
        .iter()
        .filter(|n| n.parent == parent)
        .cloned()
        .collect();
    children.sort_by(|a, b| (a.name.as_bytes(), a.id).cmp(&(b.name.as_bytes(), b.id)));
    for size in [1, 2, 3, children.len(), ALL.get()] {
        let limit = NonZeroUsize::new(size).unwrap();
        let mut cursor = None;
        let mut chunks = children.chunks(size).peekable();
        while let Some(expected) = chunks.next() {
            let page = e
                .tree_list(MAIN, &At::Tip, parent, cursor.as_ref(), limit)
                .unwrap();
            assert_eq!(&page.version, version);
            assert_eq!(page.items, expected);
            assert_eq!(page.next.is_some(), chunks.peek().is_some(), "limit {size}");
            if let Some(next) = &page.next {
                let last = expected.last().unwrap();
                assert_eq!(next.position(), &(last.name.clone(), last.id));
            }
            cursor = page.next;
        }
    }
}

fn directory_fixture(e: &mut Engine, seed: u64, names: &[&str]) -> (Frontier, NodeId, Vec<Node>) {
    let w = World::build();
    let (dir, node) = create_node(w.get("c0").op.clone(), NodeId::ROOT, "dir", NodeKind::Dir);
    let parent = node.id;
    let mut nodes = vec![node];
    let mut children = Vec::new();
    for (i, &name) in names.iter().enumerate() {
        let mut op = w.get("m1").op.clone();
        op.parents = [dir.id].into();
        // Node IDs hash the creating moves, so vary the intents even for equal names.
        op.intent = IntentId::from_u64(seed.wrapping_add(i as u64));
        let (child, node) = create_node(op, parent, name, NodeKind::Doc);
        nodes.push(node);
        children.push(child);
    }
    admit(e, &[w.get("g1"), &dir]);
    admit(e, &children.iter().collect::<Vec<_>>());
    (children.iter().map(|op| op.id).collect(), parent, nodes)
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 6,
        rng_seed: RngSeed::Fixed(0xd67),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]
    #[test]
    fn views_random_tree_pages_match_sorted_nodes(
        seed in any::<u64>(),
        names in prop::collection::vec(
            prop::sample::select(vec!["a", "aa", "Z", "é", "e\u{301}", "树", "🦀"]), 16..26
        ),
    ) {
        let (_dir, mut e) = engine(u64::MAX);
        let (version, parent, mut nodes) = directory_fixture(&mut e, seed, &names);
        assert_list_pages(&mut e, &version, &nodes, parent);

        nodes.sort_by_key(|n| n.id);
        for size in [2, 3] {
            let limit = NonZeroUsize::new(size).unwrap();
            let mut cursor = None;
            for (i, expected) in nodes.chunks(size).enumerate() {
                let page = e
                    .view_checkout(MAIN, &At::Tip, Scope::Tree, cursor.as_ref(), limit)
                    .unwrap();
                assert_eq!(page.version, version);
                assert_eq!(page.items, SnapshotPage::Tree(expected.to_vec()));
                assert_eq!(page.next.is_some(), i + 1 < nodes.len().div_ceil(size));
                cursor = page.next;
            }
        }
    }
}

#[test]
fn views_tree_resolve_and_list_directory_children() {
    let (_dir, mut e) = engine(0);
    let (version, parent, nodes) = directory_fixture(&mut e, 3000, &["child", "other"]);
    assert_eq!(
        e.tree_resolve(MAIN, &At::Tip, NodeId::ROOT, &["dir", "child"])
            .unwrap(),
        (version.clone(), nodes[1].id, NodeKind::Doc)
    );
    assert_list_pages(&mut e, &version, &nodes, parent);
    assert!(matches!(
        e.tree_resolve(MAIN, &At::Tip, NodeId::ROOT, &["dir", "missing"]),
        Err(ReadError::PathNotFound { version: v, parent: p, component: 1 })
            if v == version && p == parent
    ));
    assert!(matches!(
        e.tree_resolve(MAIN, &At::Tip, NodeId::ROOT, &["dir", "child", "other"]),
        Err(ReadError::PathNotADirectory { version: v, parent: p, component: 2 })
            if v == version && p == nodes[1].id
    ));
}

#[test]
fn views_tree_snapshot_and_checkout_by_id() {
    let (_dir, mut e) = engine(u64::MAX);
    let w = World::build();
    let (version, mut nodes) = tree_fixture(&mut e, &w);
    nodes.sort_by_key(|n| n.id);
    admit_names(&mut e, &w, &["m1"]);
    let at = At::Frontier(version.clone());
    e.take_view_work();
    for read in [Engine::view_get, Engine::view_checkout] {
        let mut cursor = None;
        for (i, node) in nodes.iter().enumerate() {
            let page = read(&mut e, MAIN, &at, Scope::Tree, cursor.as_ref(), ONE).unwrap();
            assert_eq!(page.version, version);
            assert_eq!(page.items, SnapshotPage::Tree(vec![node.clone()]));
            cursor = page.next;
            if i + 1 < nodes.len() {
                assert_eq!(
                    cursor.as_ref().unwrap().position(),
                    &SnapshotPosition::Node(node.id)
                );
            }
        }
        assert!(cursor.is_none());
    }
    let work = e.take_view_work();
    assert_eq!(work.loads, 1);
    assert_eq!(work.hits, 2 * nodes.len() as u64 - 1);
    assert_eq!(
        e.test_cache_state(MAIN, Scope::Tree).unwrap().1.len(),
        version.len() + 1
    );
}

#[test]
fn views_cursor_query_and_missing_frontier() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "c0", "t0"]);
    let doc = Scope::Document(id(&w, "c0"));
    let page = e.view_get(MAIN, &At::Tip, doc, None, ONE).unwrap();
    let c = Some(page.next.as_ref().unwrap());
    assert!(matches!(
        e.view_get(MAIN, &At::Tip, Scope::Tree, c, ONE),
        Err(ReadError::PageCursorInvalid)
    ));
    let (_other, mut older) = engine(0);
    admit_names(&mut older, &w, &["g1", "c0"]);
    assert!(matches!(
        older.view_get(MAIN, &At::Tip, doc, c, ONE),
        Err(ReadError::FrontierUnknown)
    ));
}

#[test]
fn views_tree_resolve_errors_and_trash() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    let (version, nodes) = tree_fixture(&mut e, &w);
    let unknown = At::Anchor(w.id("AN3"));
    for bad in ["", ".", "..", "x/y", "x\0y", &"é".repeat(128)] {
        assert!(matches!(
            e.tree_resolve(MAIN, &unknown, NodeId::ROOT, &["missing", bad, ".."]),
            Err(ReadError::InvalidPath { component: 1 })
        ));
    }
    assert!(matches!(
        e.tree_resolve(MAIN, &At::Tip, nodes[0].id, &[]),
        Err(ReadError::InvalidPath { component: 0 })
    ));
    assert!(matches!(
        e.tree_resolve(MAIN, &At::Tip, NodeId::ROOT, &["gone"]),
        Err(ReadError::PathNotFound { version: v, parent: NodeId::ROOT, component: 0 })
            if v == version
    ));
    assert!(matches!(
        e.tree_resolve(MAIN, &At::Tip, NodeId::ROOT, &["Z", "child"]),
        Err(ReadError::PathNotADirectory { version: v, parent, component: 1 })
            if v == version && parent == nodes[3].id
    ));
    assert_eq!(
        e.tree_resolve(MAIN, &At::Tip, NodeId::TRASH, &["gone"])
            .unwrap(),
        (version, nodes.last().unwrap().id, NodeKind::Doc)
    );
}

#[test]
fn views_inclusion_tip_early_concurrent_and_rebuild() {
    use InclusionState::*;
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "c0", "t0", "g2", "k1", "m1", "tm"]);
    // t0 was committed first, but tm reaches c0 through m1 and never t0.
    let ids = ["c0", "t0", "k1", "tm", "tX"].map(|n| w.id(n));
    let (tip, items) = e.view_inclusion(MAIN, &At::Tip, &ids).unwrap();
    assert_eq!(tip, f(&w, ["t0", "tm"]));
    assert_eq!(
        items.iter().map(|i| i.state).collect::<Vec<_>>(),
        [Included, Included, CommittedAfter, Included, Unknown]
    );
    let at = At::Frontier(f(&w, ["tm"]));
    let (r, items) = e.view_inclusion(MAIN, &at, &ids).unwrap();
    assert_eq!(r, f(&w, ["tm"]));
    assert_eq!(
        items
            .iter()
            .map(|i| (i.state, i.visible))
            .collect::<Vec<_>>(),
        [
            (Included, true),
            (CommittedAfter, true),
            (CommittedAfter, false),
            (Included, true),
            (Unknown, false),
        ]
    );
    e.rebuild_derived().unwrap();
    assert_eq!(
        e.view_inclusion(MAIN, &At::Frontier(r.clone()), &ids)
            .unwrap(),
        (r, items)
    );
}

#[test]
fn views_grants_rejects_unadmitted_frontier_head() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1"]);
    assert_eq!(
        deliver(&mut e, &[w.get("t0")]).responses,
        [Response::New(State::Parked)]
    );
    let at = At::Frontier(f(&w, ["t0"]));
    assert!(matches!(
        e.identity_grants(&at, None, None, ALL),
        Err(ReadError::UnknownBase)
    ));
    admit_names(&mut e, &w, &["c0"]);
    let (page, _) = e.identity_grants(&at, None, None, ALL).unwrap();
    assert_eq!(page.version, f(&w, ["t0"]));
}

#[test]
fn views_grants_tip_pages_keep_governance_heads() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "g2", "r1", "c0", "t0", "tX"]);
    let tip = f(&w, ["g1", "r1"]);
    let mut expected = [w.id("g1"), w.id("g2"), w.id("r1")];
    expected[..2].sort();
    let mut cursor = None;
    for (i, id) in expected.into_iter().enumerate() {
        let (page, heads) = e
            .identity_grants(&At::Tip, None, cursor.as_ref(), ONE)
            .unwrap();
        assert_eq!(page.version, tip);
        assert_eq!(heads, tip);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, id);
        cursor = page.next;
        if i == 0 {
            assert!(matches!(
                e.identity_grants(&At::Tip, Some(key("K")), cursor.as_ref(), ONE),
                Err(ReadError::PageCursorInvalid)
            ));
            admit_names(&mut e, &w, &["g7"]);
            e.rebuild_derived().unwrap();
        }
    }
    assert!(cursor.is_none());
    let version = f(&w, ["k1", "r1"]);
    admit_names(&mut e, &w, &["k1"]);
    let mut cursor = None;
    for name in ["g2", "r1"] {
        let (page, heads) = e
            .identity_grants(
                &At::Frontier(version.clone()),
                Some(key("K")),
                cursor.as_ref(),
                ONE,
            )
            .unwrap();
        assert_eq!(page.version, version);
        assert_eq!(heads, tip);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].op, w.get(name).op);
        cursor = page.next;
    }
    assert!(cursor.is_none());
}

#[test]
fn views_history_intent_undo_delete_and_split_revert() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(
        &mut e,
        &w,
        &[
            "g1", "g2", "c0", "t0", "k1", "uP", "uA", "v1", "tX", "g7", "e1",
        ],
    );
    let b = branch("B");
    let doc = id(&w, "c0");
    let history = e
        .history_list(b, &At::Tip, doc, HistoryFilter::default(), None, ALL)
        .unwrap();
    for name in ["uP", "uA", "e1", "v1"] {
        let row = history
            .items
            .iter()
            .find(|r| r.position.key.1 == w.id(name))
            .unwrap();
        assert!(row.last);
        assert_eq!(row.op, w.get(name).op);
    }
    let filter = HistoryFilter {
        intent: Some(w.get("v1").op.intent),
        author: None,
    };
    let Payload::Revert { targets } = &w.get("v1").op.payload else {
        unreachable!()
    };
    assert_eq!(targets.len(), 2);
    let mut cursor = None;
    for (i, &target) in targets.iter().enumerate() {
        let page = e
            .history_list(b, &At::Tip, doc, filter, cursor.as_ref(), ONE)
            .unwrap();
        assert_eq!(page.version, history.version);
        assert_eq!(page.items.len(), 1);
        let row = &page.items[0];
        assert_eq!(row.position.key.1, w.id("v1"));
        assert_eq!(row.position.offset, i);
        assert_eq!(row.last, i == 1);
        assert_eq!(
            row.op.payload,
            Payload::Revert {
                targets: vec![target]
            }
        );
        cursor = page.next;
    }
    assert!(cursor.is_none());
}

#[test]
fn views_history_tip_append_and_rebuild_to_end() {
    let w = World::build();
    let doc = id(&w, "c0");
    let (_dir, mut e) = engine(0);
    let mut long = w.get("tX").op.clone();
    long.payload = Payload::Insert {
        pos: 1,
        text: "界".repeat(64),
    };
    let long = signed(long, "D1");
    admit_names(&mut e, &w, &["g1", "c0", "t0", "tX", "uP", "g7", "e1"]);
    admit(&mut e, &[&long]);
    let filter = HistoryFilter::default();
    let version: Frontier = [long.id, w.id("uP"), w.id("e1")].into();
    let mut expected = vec![
        (2, w.id("t0")),
        (3, w.id("tX")),
        (3, long.id),
        (3, w.id("uP")),
        (5, w.id("e1")),
    ];
    expected.sort_unstable();
    // Record uninterrupted pages before advancing the tip.
    let sizes = [1, 2, 3, 50].map(|size| NonZeroUsize::new(size).unwrap());
    let baseline = sizes.map(|size| {
        let mut cursor = None;
        let mut pages = Vec::new();
        let mut guard = Pages::new(MOST_PAGES);
        loop {
            let page = e
                .history_list(MAIN, &At::Tip, doc, filter, cursor.as_ref(), size)
                .unwrap();
            guard.follow(page.next.as_ref());
            assert_eq!(page.version, version);
            cursor = page.next.clone();
            pages.push(page);
            if cursor.is_none() {
                break;
            }
        }
        assert!(pages.len() > 1);
        let keys: Vec<_> = pages
            .iter()
            .flat_map(|p| &p.items)
            .filter(|r| r.last)
            .map(|r| r.position.key)
            .collect();
        assert_eq!(keys, expected);
        let text: String = pages
            .iter()
            .flat_map(|p| &p.items)
            .filter_map(|r| {
                if let Payload::Insert { text, .. } = &r.op.payload
                    && r.position.key.1 == long.id
                {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(text, "界".repeat(64));
        pages
    });
    let mut cursors = sizes.map(|size| {
        e.history_list(MAIN, &At::Tip, doc, filter, None, size)
            .unwrap()
            .next
    });
    admit_names(&mut e, &w, &["e1b"]);
    e.rebuild_derived().unwrap();
    assert_ne!(
        e.history_list(MAIN, &At::Tip, doc, filter, None, ALL)
            .unwrap()
            .version,
        version
    );
    for ((size, pages), cursor) in sizes.into_iter().zip(baseline).zip(&mut cursors) {
        assert_eq!(*cursor, pages[0].next);
        for expected in &pages[1..] {
            let page = e
                .history_list(MAIN, &At::Tip, doc, filter, cursor.as_ref(), size)
                .unwrap();
            assert_eq!(&page, expected);
            for (a, b) in page.items.iter().zip(&expected.items) {
                assert_eq!(encode(&a.op), encode(&b.op));
            }
            *cursor = page.next;
        }
        assert!(cursor.is_none());
    }
}

#[test]
fn views_rope_checkout_partial_runs_and_utf8() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    let doc = id(&w, "c0");
    let scope = Scope::Document(doc);
    admit_names(&mut e, &w, &["g1", "c0", "t0"]);
    let _stream = e.subscribe(MAIN, scope).unwrap();
    document(&mut e, MAIN, &At::Tip, doc);
    let mut op = w.get("tX").op.clone();
    op.payload = Payload::Insert {
        pos: 1,
        text: "🦀中e\u{301}\r\n".into(),
    };
    let op = signed(op, "D1");
    admit(&mut e, &[&op]);
    let mut cursor = None;
    let mut bytes = Vec::new();
    let mut ids = Vec::new();
    for _ in 0..4 {
        assert!(e.test_cache_state(MAIN, scope).unwrap().2);
        let page = e
            .view_checkout(
                MAIN,
                &At::Tip,
                scope,
                cursor.as_ref(),
                NonZeroUsize::new(2).unwrap(),
            )
            .unwrap();
        assert_eq!(page.version, [op.id].into());
        let SnapshotPage::Document(content) = page.items else {
            panic!("document");
        };
        bytes.extend_from_slice(content.text.as_bytes());
        ids.extend(char_ids(&content));
        cursor = page.next;
    }
    assert!(cursor.is_none());
    assert_eq!(bytes, "a🦀中e\u{301}\r\nb".as_bytes());
    let mut expected = vec![(w.id("t0"), 0)];
    expected.extend((0..6).map(|i| (op.id, i)));
    expected.push((w.id("t0"), 1));
    assert_eq!(ids, expected);
}
