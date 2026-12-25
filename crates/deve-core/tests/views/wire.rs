//! N7: compare against logical rows, independently of fragment boundaries.
use super::*;
use deve_core::{
    AliasPosition, HistoryFilter, Node, OpPosition, ReadError, Resolution, Start, WidePart,
    WidePosition, WideScope, WirePage,
};
use deve_ledger::store::AliasChange;
use deve_model::{ActorId, AuthorEntry, NodeKind, NodeRef, ProposalScope, TreeMove};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::{borrow::Cow, fmt::Debug};

const ONE: NonZeroUsize = NonZeroUsize::MIN;
const ROOT: NodeId = NodeId::ROOT;
const UNKNOWN: NodeId = NodeId([0x77; 32]);

fn start<P>(v: &Frontier, p: Option<P>) -> Start<'_, P> {
    p.map_or(Start::At(&At::Tip), |p| Start::Continue(v, p))
}

fn borrowed<T, P>(page: &WirePage<'_, T, P>, version: &Frontier, resume: bool) {
    assert_eq!(&*page.version, version);
    if resume {
        assert!(matches!(page.version, Cow::Borrowed(f) if std::ptr::eq(f, version)));
    }
}

// A chunk is one row/fragment and the units it actually carried. Check
// every possible early stop as well as the engine's own page boundaries.
type Chunks<P, U> = (Vec<(P, Vec<U>)>, Option<P>);

fn check<P: Clone + Debug + Eq, U: Debug + Eq>(
    expected: &[(P, U)],
    limit: NonZeroUsize,
    mut read: impl FnMut(Option<P>, NonZeroUsize) -> Chunks<P, U>,
) {
    let verify = |from: usize, chunks: &[(P, Vec<U>)]| {
        let mut i = from;
        for (pos, units) in chunks {
            assert_eq!(pos, &expected[i].0);
            assert!(!units.is_empty());
            for unit in units {
                assert_eq!(unit, &expected[i].1);
                i += 1;
            }
        }
        i
    };
    let (whole, end) = read(None, ALL);
    assert_eq!(verify(0, &whole), expected.len());
    assert_eq!(end, None);
    for size in [ONE, limit] {
        let mut cursor = None;
        let mut i = 0;
        let mut pages = Pages::new(MOST_PAGES);
        loop {
            let (chunks, next) = read(cursor, size);
            pages.follow(next.as_ref());
            let end = verify(i, &chunks);
            assert_eq!(end, (i + size.get()).min(expected.len()));
            assert_eq!(next.as_ref(), expected.get(end).map(|x| &x.0));
            for (pos, units) in chunks {
                let (tail, more) = read(Some(pos), ALL);
                assert_eq!(verify(i, &tail), expected.len());
                assert_eq!(more, None);
                i += units.len();
            }
            if next.is_none() {
                break;
            }
            cursor = next;
        }
        assert_eq!(i, expected.len());
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Value {
    Id(OpId),
    Scalar(char),
    Author(AuthorEntry),
    Proposal(BranchId),
    Whole,
}

// Retain the whole repeated envelope (including the payload discriminator)
// beside each element. Use the full signed row to derive canonical starts.
#[derive(Debug, Eq, PartialEq)]
struct Atom {
    key: (u64, OpId),
    fixed: Op,
    field: u8,
    value: Value,
    last: bool,
}

fn atoms(key: (u64, OpId), mut op: Op, last: bool) -> Vec<(OpPosition, Atom)> {
    let mut out = Vec::new();
    let mut add = |field, values: Vec<Value>| {
        for (offset, value) in values.into_iter().enumerate() {
            out.push((OpPosition { key, field, offset }, value));
        }
    };
    for (i, set) in [&mut op.parents, &mut op.auth_deps].into_iter().enumerate() {
        add(i as u8, set.iter().copied().map(Value::Id).collect());
        *set = Frontier::root();
    }
    match &mut op.payload {
        Payload::Insert { text, .. } => {
            add(2, text.chars().map(Value::Scalar).collect());
            text.clear();
        }
        Payload::Revert { targets } => add(2, targets.drain(..).map(Value::Id).collect()),
        Payload::Grant(g) => {
            add(2, g.authors.drain(..).map(Value::Author).collect());
            if let ProposalScope::List(list) = &mut g.proposals {
                add(3, list.drain(..).map(Value::Proposal).collect());
            }
        }
        _ => {}
    }
    if out.is_empty() {
        out.push((
            OpPosition {
                key,
                field: 0,
                offset: 0,
            },
            Value::Whole,
        ));
    }
    let n = out.len();
    out.into_iter()
        .enumerate()
        .map(|(i, (mut pos, value))| {
            let field = pos.field;
            if i == 0 {
                pos.field = 0;
            }
            (
                pos,
                Atom {
                    key,
                    fixed: op.clone(),
                    field,
                    value,
                    last: last && i + 1 == n,
                },
            )
        })
        .collect()
}

fn fragment(p: OpPosition, op: Op, last: bool) -> (OpPosition, Vec<Atom>) {
    (
        p,
        atoms(p.key, op, last).into_iter().map(|(_, a)| a).collect(),
    )
}

fn ledger_pages(e: &Engine, w: &World, extra: &[Signed], grants: &[Signed], limit: NonZeroUsize) {
    let doc = id(w, "c0");
    let b = branch("B");
    // Independent heights for the fixed DAG plus concurrent siblings of tX.
    let mut history = [
        (2, "t0"),
        (3, "tX"),
        (3, "k1"),
        (3, "uP"),
        (4, "uA"),
        (5, "v1"),
        (5, "e1b"),
    ]
    .map(|(h, n)| (h, w.get(n)))
    .to_vec();
    history.extend(extra.iter().map(|op| (3, op)));
    let mut governance = vec![
        (0, w.get("g1")),
        (0, w.get("g2")),
        (1, w.get("r1")),
        (4, w.get("g7")),
    ];
    governance.extend(grants.iter().map(|op| (0, op)));
    for (is_history, mut rows) in [(true, history), (false, governance)] {
        rows.sort_by_key(|(height, s)| (*height, s.id));
        let expected: Vec<_> = rows
            .iter()
            .flat_map(|(h, s)| atoms((*h, s.id), s.op.clone(), true))
            .collect();
        let filter = HistoryFilter::default();
        let mut local = Vec::new();
        let version = if is_history {
            let mut cursor = None;
            let mut pages = Pages::new(MOST_PAGES);
            loop {
                let page = e
                    .history_list(b, &At::Tip, doc, filter, cursor.as_ref(), limit)
                    .unwrap();
                pages.follow(page.next.as_ref());
                for row in page.items {
                    let mut op = row.op;
                    if row.position.offset > 0 {
                        op.parents = Frontier::root();
                        op.auth_deps = Frontier::root();
                    }
                    local.extend(
                        fragment(
                            OpPosition {
                                key: row.position.key,
                                field: 0,
                                offset: 0,
                            },
                            op,
                            row.last,
                        )
                        .1,
                    );
                }
                cursor = page.next;
                if cursor.is_none() {
                    break page.version;
                }
            }
        } else {
            let mut cursor = None;
            let mut i = 0;
            let mut pages = Pages::new(MOST_PAGES);
            loop {
                let (page, heads) = e
                    .identity_grants(&At::Tip, None, cursor.as_ref(), limit)
                    .unwrap();
                pages.follow(page.next.as_ref());
                assert_eq!(heads, page.version);
                for row in page.items {
                    assert_eq!(row.id, rows[i].1.id);
                    local.extend(
                        atoms((rows[i].0, row.id), row.op, true)
                            .into_iter()
                            .map(|x| x.1),
                    );
                    i += 1;
                }
                cursor = page.next;
                if cursor.is_none() {
                    break page.version;
                }
            }
        };
        assert!(local.iter().eq(expected.iter().map(|x| &x.1)));
        check(&expected, limit, |p, size| {
            let input = start(&version, p);
            if is_history {
                let page = e.history_list_page(b, input, doc, filter, size).unwrap();
                borrowed(&page, &version, p.is_some());
                (
                    page.items
                        .into_iter()
                        .map(|r| {
                            assert_eq!(r.received_ms_local, Some(100));
                            fragment(r.position, r.op, r.last)
                        })
                        .collect(),
                    page.next,
                )
            } else {
                let (page, heads) = e.identity_grants_page(input, None, size).unwrap();
                borrowed(&page, &version, p.is_some());
                assert_eq!(heads, version);
                (
                    page.items
                        .into_iter()
                        .map(|r| fragment(r.position, r.op, r.last))
                        .collect(),
                    page.next,
                )
            }
        });
    }
}

fn put(e: &mut Engine, n: u8, name: &str, branch: BranchId) {
    command_receipt(
        e.settle_command::<Plan<'_>>(request(n), repo("R1"), [n; 32], CLOCK, |_| {
            Ok(Prepared::Alias(AliasChange::Put {
                name: name.into(),
                branch,
            }))
        })
        .unwrap(),
    );
}

fn aliases(e: &Engine, names: &[String], limit: NonZeroUsize) {
    let mut expected = vec![("main".to_owned(), MAIN)];
    expected.extend(names.iter().map(|n| (n.clone(), branch("B"))));
    expected.sort();
    let mut old = Vec::new();
    let mut cursor = None;
    let mut pages = Pages::new(MOST_PAGES);
    loop {
        let (rows, next) = e.branch_alias_list(cursor.as_ref(), limit).unwrap();
        pages.follow(next.as_ref());
        old.extend(rows);
        cursor = next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(old, expected);
    let fingerprint =
        deve_model::alias_fingerprint(expected.iter().map(|(n, b)| (n.as_str(), *b))).unwrap();
    let mut scalars = Vec::new();
    for (row, (name, b)) in expected.iter().enumerate() {
        for (offset, c) in name.chars().enumerate() {
            scalars.push((
                AliasPosition { row, offset },
                (*b, c, offset + 1 == name.chars().count()),
            ));
        }
    }
    check(&scalars, limit, |p, size| {
        let input = p.map_or(Start::At(&()), |pos| Start::Continue(&fingerprint, pos));
        let page = e.branch_alias_list_page(input, size).unwrap();
        assert_eq!(*page.version, fingerprint);
        (
            page.items
                .into_iter()
                .map(|r| {
                    let n = r.name.chars().count();
                    (
                        r.position,
                        r.name
                            .chars()
                            .enumerate()
                            .map(|(i, c)| (r.branch, c, r.last && i + 1 == n))
                            .collect(),
                    )
                })
                .collect(),
            page.next,
        )
    });
}

fn anchors(e: &Engine, rows: &[Signed], limit: NonZeroUsize) {
    let mut expected: Vec<_> = rows
        .iter()
        .map(|s| {
            let Payload::Anchor(a) = &s.op.payload else {
                unreachable!()
            };
            ((1, s.id), (s.id, a.clone()))
        })
        .collect();
    expected.sort_by_key(|x| x.0);
    let mut old = Vec::new();
    let mut cursor = None;
    let mut pages = Pages::new(MOST_PAGES);
    let version = loop {
        let page = e
            .anchor_list(MAIN, &At::Tip, None, cursor.as_ref(), limit)
            .unwrap();
        pages.follow(page.next.as_ref());
        old.extend(
            page.items
                .into_iter()
                .map(|r| (r.position, (r.id, r.anchor))),
        );
        cursor = page.next;
        if cursor.is_none() {
            break page.version;
        }
    };
    assert_eq!(old, expected);
    check(&expected, limit, |p, size| {
        let page = e
            .anchor_list_page(MAIN, start(&version, p), None, size)
            .unwrap();
        borrowed(&page, &version, p.is_some());
        (
            page.items
                .into_iter()
                .map(|r| (r.position, vec![(r.id, r.anchor)]))
                .collect(),
            page.next,
        )
    });
}

fn tree(e: &mut Engine, nodes: &[Node], limit: NonZeroUsize) {
    let mut expected: Vec<_> = nodes
        .iter()
        .filter(|n| n.parent == ROOT)
        .map(|n| ((n.name.clone(), n.id), n.clone()))
        .collect();
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    let mut old = Vec::new();
    let mut cursor = None;
    let mut pages = Pages::new(MOST_PAGES);
    let version = loop {
        let page = e
            .tree_list(MAIN, &At::Tip, ROOT, cursor.as_ref(), limit)
            .unwrap();
        pages.follow(page.next.as_ref());
        old.extend(page.items);
        cursor = page.next;
        if cursor.is_none() {
            break page.version;
        }
    };
    assert!(old.iter().eq(expected.iter().map(|x| &x.1)));
    check(&expected, limit, |p, size| {
        let resume = p.is_some();
        let page = e
            .tree_list_page(MAIN, start(&version, p), ROOT, size)
            .unwrap();
        borrowed(&page, &version, resume);
        (
            page.items
                .into_iter()
                .map(|n| ((n.name.clone(), n.id), vec![n]))
                .collect(),
            page.next,
        )
    });
    let paths = ["notes.md", "unreachable"];
    let Err(ReadError::AmbiguousPath(all)) = e.tree_resolve(MAIN, &At::Tip, ROOT, &paths) else {
        panic!()
    };
    let candidates: Vec<_> = expected
        .iter()
        .filter(|x| x.1.name == paths[0])
        .map(|x| ((0, x.1.id), (x.1.id, x.1.kind)))
        .collect();
    assert!(all.candidates.iter().eq(candidates.iter().map(|x| &x.1)));
    check(&candidates, limit, |p, size| {
        let page = e
            .tree_resolve_page(MAIN, start(&version, p), ROOT, &paths, size)
            .unwrap();
        borrowed(&page, &version, p.is_some());
        let Resolution::AmbiguousPath {
            parent,
            component,
            name,
            candidates,
        } = page.items
        else {
            panic!()
        };
        assert_eq!((parent, component, name.as_str()), (ROOT, 0, paths[0]));
        (
            candidates
                .into_iter()
                .map(|c| ((component, c.0), vec![c]))
                .collect(),
            page.next,
        )
    });
}

#[derive(Debug, Eq, PartialEq)]
enum ViewUnit {
    Node(Node),
    Empty(NodeId),
    Scalar(NodeId, char, OpId, u32, ActorId),
}

fn text_units(doc: NodeId, content: &DocumentPage) -> Vec<ViewUnit> {
    let ids: Vec<_> = content
        .runs
        .iter()
        .flat_map(|r| (r.offset..r.offset + r.len).map(|k| (r.op, k, r.author)))
        .collect();
    assert_eq!(ids.len(), content.text.chars().count());
    if ids.is_empty() {
        return vec![ViewUnit::Empty(doc)];
    }
    ids.into_iter()
        .zip(content.text.chars())
        .map(|((id, k, a), c)| ViewUnit::Scalar(doc, c, id, k, a))
        .collect()
}

fn views(e: &mut Engine, nodes: &[Node], doc: NodeId, limit: NonZeroUsize) {
    use deve_core::ViewScope;
    let selected = [doc, UNKNOWN].into();
    for scope in [
        Scope::Tree.into(),
        Scope::Document(doc).into(),
        WideScope::Docs(&selected).into(),
        ViewScope::Wide(WideScope::Repository),
    ] {
        let mut expected = Vec::new();
        if matches!(
            scope,
            ViewScope::Single(Scope::Tree) | ViewScope::Wide(WideScope::Repository)
        ) {
            expected.extend(
                nodes
                    .iter()
                    .map(|n| (WidePosition::Tree { next: n.id }, ViewUnit::Node(n.clone()))),
            );
        }
        let docs: Vec<_> = match scope {
            ViewScope::Single(Scope::Tree) => Vec::new(),
            ViewScope::Single(Scope::Document(d)) => vec![d],
            ViewScope::Wide(WideScope::Docs(d)) => d.iter().copied().collect(),
            ViewScope::Wide(WideScope::Repository) => nodes
                .iter()
                .filter(|n| n.kind == NodeKind::Doc)
                .map(|n| n.id)
                .collect(),
        };
        for d in docs {
            let content = document(e, MAIN, &At::Tip, d).1;
            expected.extend(
                text_units(d, &content)
                    .into_iter()
                    .enumerate()
                    .map(|(offset, u)| (WidePosition::Doc { doc: d, offset }, u)),
            );
        }
        let version = match scope {
            ViewScope::Single(s) => {
                let mut old = Vec::new();
                let mut cursor = None;
                let mut pages = Pages::new(MOST_PAGES);
                let v = loop {
                    let page = e
                        .view_checkout(MAIN, &At::Tip, s, cursor.as_ref(), limit)
                        .unwrap();
                    pages.follow(page.next.as_ref());
                    match page.items {
                        SnapshotPage::Tree(nodes) => {
                            old.extend(nodes.into_iter().map(ViewUnit::Node))
                        }
                        SnapshotPage::Document(content) => old.extend(text_units(doc, &content)),
                    }
                    cursor = page.next;
                    if cursor.is_none() {
                        break page.version;
                    }
                };
                assert!(old.iter().eq(expected.iter().map(|x| &x.1)));
                v
            }
            ViewScope::Wide(s) => e.scope_version(MAIN, &At::Tip, s).unwrap(),
        };
        for checkout in [false, true] {
            check(&expected, limit, |p, size| {
                let input = start(&version, p);
                let page = if checkout {
                    e.view_checkout_page(MAIN, input, scope, size)
                } else {
                    e.view_get_page(MAIN, input, scope, size)
                }
                .unwrap();
                borrowed(&page, &version, p.is_some());
                if let ViewScope::Wide(s) = scope {
                    let wide = e.view_wide_page(MAIN, &version, s, p, size).unwrap();
                    assert_eq!(wide.parts, page.items);
                    assert_eq!(wide.next, page.next);
                }
                let mut chunks = Vec::new();
                for part in page.items {
                    let position = part.position(p).unwrap();
                    match part {
                        WidePart::Tree(nodes) => {
                            assert_eq!(position, WidePosition::Tree { next: nodes[0].id });
                            chunks.extend(nodes.into_iter().map(|n| {
                                (WidePosition::Tree { next: n.id }, vec![ViewUnit::Node(n)])
                            }));
                        }
                        WidePart::Doc { doc, content } => {
                            chunks.push((position, text_units(doc, &content)))
                        }
                    }
                }
                (chunks, page.next)
            });
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 5, rng_seed: RngSeed::Fixed(0x6d17), failure_persistence: None,
        ..ProptestConfig::default()
    })]
    #[test]
    fn all_listings_and_every_returned_start(
        seed in 10000u64..50000,
        text in prop::collection::vec(prop::sample::select(vec!["界","e\u{301}","a","🦀"]), 2..5),
        size in 1usize..7,
    ) {
        generated_case(seed, &text, NonZeroUsize::new(size).unwrap());
    }
}

fn generated_case(seed: u64, text: &[&str], limit: NonZeroUsize) {
    let (_dir, mut e) = engine(u64::MAX);
    let w = World::build();
    bootstrap(&mut e, &w);
    admit_names(
        &mut e,
        &w,
        &[
            "g2", "c0", "t0", "tX", "k1", "uP", "uA", "v1", "r1", "g7", "e1b",
        ],
    );
    let mut edits = Vec::new();
    let mut grants = Vec::new();
    let mut anchors_in = Vec::new();
    let mut names = Vec::new();
    let mut nodes = vec![Node {
        id: id(&w, "c0"),
        parent: ROOT,
        name: "notes.md".into(),
        kind: NodeKind::Doc,
    }];
    for (i, s) in text.iter().enumerate() {
        let n = seed + i as u64;
        let mut op = w.get("tX").op.clone();
        op.intent = IntentId::from_u64(n);
        op.payload = Payload::Insert {
            pos: 0,
            text: s.repeat(2),
        };
        edits.push(signed(op, "D1"));
        let mut op = w.get("g1").op.clone();
        op.intent = IntentId::from_u64(n);
        let Payload::Grant(g) = &mut op.payload else {
            unreachable!()
        };
        g.proposals = ProposalScope::List(vec![branch("B"), branch("C")]);
        grants.push(signed(op, "R"));
        anchors_in.push(anchor(
            &w,
            n + 100,
            MAIN,
            Frontier::root(),
            Frontier::root(),
        ));
        let name = format!("{s}{i}");
        put(&mut e, i as u8 + 1, &name, branch("B"));
        names.push(name);
        let mut op = w.get("m1").op.clone();
        op.intent = IntentId::from_u64(n + 200);
        let name = if i < 2 { "notes.md" } else { s };
        op.payload = Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: ROOT,
            name: name.into(),
        });
        let creation = signed(op, "D1");
        nodes.push(Node {
            id: NodeId(creation.id.0),
            parent: ROOT,
            name: name.into(),
            kind: NodeKind::Doc,
        });
        admit(&mut e, &[&creation]);
    }
    nodes.sort_by_key(|n| n.id);
    admit(
        &mut e,
        &edits
            .iter()
            .chain(&grants)
            .chain(&anchors_in)
            .collect::<Vec<_>>(),
    );
    ledger_pages(&e, &w, &edits, &grants, limit);
    aliases(&e, &names, limit);
    anchors(&e, &anchors_in, limit);
    tree(&mut e, &nodes, limit);
    views(&mut e, &nodes, id(&w, "c0"), limit);
}

fn invalid<T: Debug>(answer: Result<T, ReadError>) {
    assert!(
        matches!(answer, Err(ReadError::PageCursorInvalid)),
        "{answer:?}"
    );
}

fn op_pos(h: u64, id: OpId, field: u8, offset: usize) -> OpPosition {
    OpPosition {
        key: (h, id),
        field,
        offset,
    }
}

#[test]
fn exact_history_key_visibility_and_canonical_fields() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(
        &mut e,
        &w,
        &[
            "g1", "g2", "c0", "t0", "tX", "m1", "tm", "k1", "uP", "uA", "v1",
        ],
    );
    let hidden = main_after_hidden(&w);
    admit(&mut e, &[&hidden]);
    assert_eq!(
        deliver(&mut e, &[w.get("e1")]).responses,
        [Response::New(State::Parked)]
    );
    let doc = id(&w, "c0");
    let visible: Frontier = [hidden.id, w.id("tm"), w.id("tX"), w.id("uP")].into();
    let filter = HistoryFilter::default();
    let read = |v, p, filter| e.history_list_page(MAIN, Start::Continue(v, p), doc, filter, ONE);
    let t0 = w.id("t0");
    for p in [
        op_pos(1, t0, 0, 0),
        op_pos(3, t0, 0, 0),
        op_pos(3, w.id("tm"), 0, 0),
        op_pos(3, w.id("k1"), 0, 0), // in closure but visible only on B
        op_pos(5, w.id("e1"), 0, 0),
        op_pos(0, OpId([0; 32]), 0, 0),
        op_pos(u64::MAX, OpId([255; 32]), 0, 0),
        op_pos(2, t0, 1, 0), // empty parents: same place as row start
        op_pos(2, t0, 1, 1), // auth_deps exhausted, text follows
        op_pos(2, t0, 2, 2), // text exhausted, another row follows
        op_pos(2, t0, 2, usize::MAX),
        op_pos(2, t0, 3, 0),
        op_pos(2, t0, 4, 0),
        op_pos(2, t0, 255, usize::MAX),
        op_pos(3, w.id("uP"), 2, 1),
        op_pos(3, w.id("tX"), 1, 0), // empty middle field
        op_pos(3, w.id("tX"), 0, 1),
    ] {
        invalid(read(&visible, p, filter));
    }
    let early = Frontier::from([t0]);
    invalid(read(&early, op_pos(3, w.id("tX"), 0, 0), filter));
    invalid(read(
        &visible,
        op_pos(2, t0, 0, 0),
        HistoryFilter {
            intent: Some(w.get("tX").op.intent),
            author: None,
        },
    ));
    invalid(read(
        &visible,
        op_pos(2, t0, 0, 0),
        HistoryFilter {
            intent: None,
            author: Some(ActorId::ROOT),
        },
    ));
    let first = read(&visible, op_pos(2, t0, 0, 0), filter).unwrap();
    assert_eq!(first.next, Some(op_pos(2, t0, 2, 0)));
    assert_eq!(first.items[0].op.auth_deps, f(&w, ["c0"]));
    let last = read(&visible, op_pos(2, t0, 2, 1), filter).unwrap();
    assert_eq!(last.next, Some(op_pos(3, w.id("uP").min(w.id("tX")), 0, 0)));
    let skip = read(&visible, op_pos(3, w.id("tX"), 0, 0), filter).unwrap();
    assert_eq!(skip.next, Some(op_pos(3, w.id("tX"), 2, 0)));
    for offset in [2, 3, usize::MAX] {
        invalid(e.history_list_page(
            branch("B"),
            Start::Continue(&f(&w, ["v1"]), op_pos(5, w.id("v1"), 2, offset)),
            doc,
            filter,
            ONE,
        ));
    }
}

#[test]
fn repository_positions_and_governance_projection() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "g2", "r1", "AN3"]);
    let v = f(&w, ["AN3", "r1"]);
    let explicit = At::Frontier(v.clone());
    let At::Frontier(ref supplied) = explicit else {
        unreachable!()
    };
    let anchors = e
        .anchor_list_page(MAIN, Start::At(&explicit), None, ONE)
        .unwrap();
    let (grants, _) = e
        .identity_grants_page(Start::At(&explicit), None, ONE)
        .unwrap();
    for version in [anchors.version, grants.version] {
        assert!(matches!(version, Cow::Borrowed(f) if std::ptr::eq(f, supplied)));
    }
    let a = e
        .anchor_list_page(MAIN, Start::At(&At::Tip), None, ALL)
        .unwrap();
    let key_a = a.items[0].position;
    assert_eq!(key_a.1, w.id("AN3"));
    for k in [(key_a.0 + 1, key_a.1), (0, w.id("g1")), (0, OpId([0; 32]))] {
        invalid(e.anchor_list_page(MAIN, Start::Continue(&v, k), None, ALL));
    }
    invalid(e.anchor_list_page(MAIN, Start::Continue(&v, key_a), Some("other"), ALL));
    invalid(e.anchor_list_page(branch("B"), Start::Continue(&v, key_a), None, ALL));
    invalid(e.anchor_list_page(MAIN, Start::Continue(&f(&w, ["g1"]), key_a), None, ALL));
    let g1 = w.id("g1");
    let g2 = w.id("g2");
    let r = w.id("r1");
    for p in [
        op_pos(1, g1, 0, 0),
        op_pos(0, g1, 2, 0),
        op_pos(0, g1, 2, 2),
        op_pos(0, g1, 3, 1),
        op_pos(0, g2, 3, 1),
        op_pos(0, g2, 4, 0),
        op_pos(1, r, 2, 1),
        op_pos(1, key_a.1, 0, 0),
        op_pos(0, OpId([99; 32]), 0, 0),
    ] {
        invalid(e.identity_grants_page(Start::Continue(&v, p), None, ONE));
    }
    for p in [op_pos(0, g2, 0, 0), op_pos(1, r, 0, 0)] {
        invalid(e.identity_grants_page(Start::Continue(&v, p), Some(key("D1")), ONE));
        invalid(e.identity_grants_page(Start::Continue(&[g1].into(), p), None, ONE));
    }
    let (page, heads) = e
        .identity_grants_page(
            Start::Continue(&v, op_pos(0, g2, 0, 0)),
            Some(key("K")),
            ONE,
        )
        .unwrap();
    assert_eq!(heads, f(&w, ["g1", "r1"]));
    assert_eq!(page.next, Some(op_pos(0, g2, 3, 0)));
    let (page, _) = e
        .identity_grants_page(Start::Continue(&v, page.next.unwrap()), Some(key("K")), ONE)
        .unwrap();
    assert_eq!(page.next, Some(op_pos(1, r, 0, 0)));
}

#[test]
fn path_candidates_must_belong_to_the_first_ambiguity() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    let mut op = w.get("c0").op.clone();
    op.payload = Payload::Move(TreeMove {
        child: NodeRef::New(NodeKind::Dir),
        new_parent: ROOT,
        name: "dir".into(),
    });
    let dir = signed(op, "D1");
    let parent = NodeId(dir.id.0);
    admit(&mut e, &[w.get("g1"), &dir]);
    let mut children = Vec::new();
    for i in 0..3 {
        let mut op = w.get("m1").op.clone();
        op.intent = IntentId::from_u64(302 + i);
        op.parents = [dir.id].into();
        let name = if i == 2 { "other" } else { "a" };
        op.payload = Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: parent,
            name: name.into(),
        });
        let child = signed(op, "D1");
        admit(&mut e, &[&child]);
        children.push(NodeId(child.id.0));
    }
    let path = ["dir", "a", "leaf"];
    let page = e
        .tree_resolve_page(MAIN, Start::At(&At::Tip), ROOT, &path, ONE)
        .unwrap();
    let v = page.version.as_ref();
    let last = children[0].max(children[1]);
    assert_eq!(page.next, Some((1, last)));
    let end = e
        .tree_resolve_page(MAIN, Start::Continue(v, (1, last)), ROOT, &path, ONE)
        .unwrap();
    assert_eq!(end.next, None);
    assert!(
        matches!(end.items,Resolution::AmbiguousPath {component:1,candidates,..} if candidates==[(last,NodeKind::Doc)])
    );
    for bad in [
        (0, last),
        (2, last),
        (1, parent),
        (1, children[2]),
        (1, UNKNOWN),
        (usize::MAX, last),
    ] {
        invalid(e.tree_resolve_page(MAIN, Start::Continue(v, bad), ROOT, &path, ALL));
    }
    for names in [
        &["dir"][..],
        &["missing"],
        &["dir", "other"],
        &["dir", "other", "x"],
    ] {
        invalid(e.tree_resolve_page(MAIN, Start::Continue(v, (1, last)), ROOT, names, ALL));
    }
    for (name, node, parent) in [
        ("wrong", last, parent),
        ("a", last, ROOT),
        ("a", UNKNOWN, parent),
    ] {
        invalid(e.tree_list_page(MAIN, Start::Continue(v, (name.into(), node)), parent, ONE));
    }
}

#[test]
fn unplaced_nodes_scope_and_empty_document() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    let create = &w.get("c0").op;
    let mut op = w.get("m1").op.clone();
    op.payload = Payload::Undo {
        target: deve_model::IntentKey {
            author: create.author,
            intent: create.intent,
        },
    };
    let undo = signed(op, "D1");
    admit(&mut e, &[w.get("g1"), w.get("c0"), w.get("t0"), &undo]);
    let doc = id(&w, "c0");
    let v: Frontier = [w.id("t0"), undo.id].into();
    let tree = WidePosition::Tree { next: doc };
    invalid(e.tree_list_page(
        MAIN,
        Start::Continue(&v, ("notes.md".into(), doc)),
        ROOT,
        ONE,
    ));
    invalid(e.view_get_page(MAIN, Start::Continue(&v, tree), Scope::Tree, ONE));
    invalid(e.view_checkout_page(MAIN, Start::Continue(&v, tree), WideScope::Repository, ONE));
    let pos = |doc, offset| WidePosition::Doc { doc, offset };
    for p in [
        tree,
        pos(UNKNOWN, 0),
        pos(doc, 2),
        pos(doc, 3),
        pos(doc, usize::MAX),
    ] {
        invalid(e.view_get_page(MAIN, Start::Continue(&v, p), Scope::Document(doc), ONE));
        invalid(e.view_checkout_page(MAIN, Start::Continue(&v, p), WideScope::Repository, ONE));
    }
    invalid(e.view_get_page(MAIN, Start::Continue(&v, pos(doc, 0)), Scope::Tree, ONE));
    let empty = e
        .view_get_page(
            MAIN,
            Start::Continue(&v, pos(UNKNOWN, 0)),
            Scope::Document(UNKNOWN),
            ONE,
        )
        .unwrap();
    assert!(matches!(&empty.items[..],[WidePart::Doc {content,..}] if content.text.is_empty()));
    assert_eq!(empty.next, None);
    invalid(e.view_get_page(
        MAIN,
        Start::Continue(&v, pos(UNKNOWN, 1)),
        Scope::Document(UNKNOWN),
        ONE,
    ));
}

#[test]
fn aliases_check_fingerprint_before_row_and_scalar() {
    let (_dir, mut e) = engine(0);
    bootstrap(&mut e, &World::build());
    put(&mut e, 1, "a🦀", branch("B"));
    let page = e.branch_alias_list_page(Start::At(&()), ONE).unwrap();
    let fp = *page.version;
    let pos = |row, offset| Start::Continue(&fp, AliasPosition { row, offset });
    for bad in [
        pos(0, 2),
        pos(1, 4),
        // The listing ends with `next: None` and never names an end position.
        pos(2, 0),
        pos(2, 1),
        pos(3, 0),
        pos(usize::MAX, usize::MAX),
    ] {
        invalid(e.branch_alias_list_page(bad, ALL));
    }
    put(&mut e, 2, "a🦀", branch("C"));
    assert!(matches!(
        e.branch_alias_list_page(pos(3, 8), ALL),
        Err(ReadError::AliasesChanged)
    ));
    put(&mut e, 3, "a🦀", branch("B"));
    assert_eq!(
        e.branch_alias_list_page(pos(0, 1), ONE).unwrap().items[0].name,
        "🦀"
    );
}

#[test]
fn heads_before_position_on_every_versioned_door() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "g2", "c0", "t0", "k1"]);
    let unknown = f(&w, ["tX"]);
    let invisible = f(&w, ["k1"]);
    let good = Frontier::root();
    let p = op_pos(7, w.id("e1"), 4, usize::MAX);
    let tree = WidePosition::Tree { next: UNKNOWN };
    for v in [&unknown, &invisible, &good] {
        let check = |err| {
            assert!(matches!(
                (v == &good, err),
                (true, ReadError::PageCursorInvalid) | (false, ReadError::FrontierUnknown)
            ))
        };
        check(
            e.tree_list_page(MAIN, Start::Continue(v, ("x".into(), UNKNOWN)), ROOT, ONE)
                .unwrap_err(),
        );
        check(
            e.tree_resolve_page(MAIN, Start::Continue(v, (0, UNKNOWN)), ROOT, &["x"], ONE)
                .unwrap_err(),
        );
        check(
            e.view_get_page(MAIN, Start::Continue(v, tree), Scope::Tree, ONE)
                .unwrap_err(),
        );
        check(
            e.view_checkout_page(
                MAIN,
                Start::Continue(v, tree),
                Scope::Document(UNKNOWN),
                ONE,
            )
            .unwrap_err(),
        );
        check(
            e.view_get_page(MAIN, Start::Continue(v, tree), WideScope::Repository, ONE)
                .unwrap_err(),
        );
        check(
            e.history_list_page(
                MAIN,
                Start::Continue(v, p),
                UNKNOWN,
                HistoryFilter::default(),
                ONE,
            )
            .unwrap_err(),
        );
        if v != &invisible {
            check(
                e.anchor_list_page(MAIN, Start::Continue(v, p.key), None, ONE)
                    .unwrap_err(),
            );
            check(
                e.identity_grants_page(Start::Continue(v, p), None, ONE)
                    .unwrap_err(),
            );
        }
    }
    // The host judges a position that does not even parse by the same heads.
    for (v, on_branch, on_governance) in [(&unknown, false, false), (&invisible, false, true)] {
        let answer = |branch| e.require_heads(branch, v);
        assert_eq!(answer(Some(MAIN)).is_ok(), on_branch);
        assert_eq!(answer(None).is_ok(), on_governance);
        if !on_branch {
            assert!(matches!(
                answer(Some(MAIN)),
                Err(ReadError::FrontierUnknown)
            ));
        }
    }
    assert!(e.require_heads(Some(MAIN), &good).is_ok());
    assert!(matches!(
        e.tree_resolve_page(
            MAIN,
            Start::Continue(&unknown, (0, UNKNOWN)),
            ROOT,
            &["x", ".."],
            ONE
        ),
        Err(ReadError::InvalidPath { component: 1 })
    ));
    let a = e
        .tree_list_page(MAIN, Start::At(&At::Tip), UNKNOWN, ONE)
        .unwrap();
    assert!(a.items.is_empty() && a.next.is_none());
    let h = e
        .history_list_page(
            MAIN,
            Start::At(&At::Tip),
            UNKNOWN,
            HistoryFilter::default(),
            ONE,
        )
        .unwrap();
    assert!(h.items.is_empty() && h.next.is_none());
}

#[test]
fn wire_anchor_cap_and_empty_repository_pages() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    let (empty, _) = e
        .identity_grants_page(Start::At(&At::Tip), None, ONE)
        .unwrap();
    assert!(empty.items.is_empty() && empty.next.is_none());
    let empty = e
        .anchor_list_page(MAIN, Start::At(&At::Tip), None, ONE)
        .unwrap();
    assert!(empty.items.is_empty() && empty.next.is_none());
    admit_names(&mut e, &w, &["g1"]);
    let many: Vec<_> = (1000..1065)
        .map(|n| anchor(&w, n, MAIN, Frontier::root(), Frontier::root()))
        .collect();
    admit(&mut e, &many.iter().collect::<Vec<_>>());
    let local = e.anchor_list(MAIN, &At::Tip, None, None, ALL).unwrap();
    assert_eq!(local.items.len(), 65);
    let page = e
        .anchor_list_page(MAIN, Start::At(&At::Tip), None, ALL)
        .unwrap();
    assert_eq!(page.items, local.items[..64]);
    assert_eq!(page.next, Some(local.items[64].position));
    let tail = e
        .anchor_list_page(
            MAIN,
            Start::Continue(&page.version, page.next.unwrap()),
            None,
            ALL,
        )
        .unwrap();
    assert_eq!(tail.items, local.items[64..]);
    assert!(tail.next.is_none());
}

/// A page of a tree starts at its position: it reads its own nodes and the
/// one after them, not those before.
#[test]
fn a_tree_page_reads_no_node_before_its_position() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["c0", "m1", "m2", "m3", "m4", "m5", "m7"]);
    let mut version = None;
    e.test_take_tree_entries();
    let (mut at, mut pages) = (None, 0);
    loop {
        let start = match (&version, at) {
            (Some(v), Some(p)) => Start::Continue(v, p),
            _ => Start::At(&At::Tip),
        };
        let page = e
            .view_get_page(MAIN, start, Scope::Tree, NonZeroUsize::MIN)
            .unwrap();
        pages += 1;
        assert!(e.test_take_tree_entries() <= 2, "page {pages}");
        at = page.next;
        let seen = page.version.into_owned();
        if at.is_none() {
            break;
        }
        version = Some(seen);
        assert!(pages < 100);
    }
    assert!(pages > 3, "{pages}");
}
