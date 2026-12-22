use super::*;
use deve_core::{Node, ReadError, WidePart, WidePosition, WideScope};
use deve_model::{ActorId, NodeKind, Target};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::collections::BTreeSet;

const ONE: NonZeroUsize = NonZeroUsize::MIN;
const MISSING: NodeId = NodeId([0x5a; 32]);

// Follow both kinds of edge backwards in the generated topological order.
// This oracle uses neither the ledger's reachability index nor maximal_l.
fn maximal(history: &[Signed], ids: impl IntoIterator<Item = OpId>) -> Frontier {
    let mut heads: BTreeSet<_> = ids.into_iter().collect();
    let mut past = BTreeSet::new();
    for row in history.iter().rev() {
        if past.contains(&row.id) {
            heads.remove(&row.id);
        } else if !heads.contains(&row.id) {
            continue;
        }
        past.extend(
            row.op
                .parents
                .iter()
                .chain(row.op.auth_deps.iter())
                .copied(),
        );
    }
    heads.into_iter().collect()
}

fn history(w: &World, edits: &[(bool, bool, &str)]) -> Vec<Signed> {
    let mut rows: Vec<_> = ["c0", "t0", "m1", "tm", "m2", "m3"]
        .map(|name| w.get(name).clone())
        .into();
    // A proposal-only document with no text, concurrent with MAIN's moves.
    let mut create = w.get("m1").op.clone();
    create.branch = branch("B");
    rows.push(signed(create, "D1"));
    for (i, &(proposal, second, text)) in edits.iter().enumerate() {
        let mut op = w.get("tX").op.clone();
        op.branch = if proposal { branch("B") } else { MAIN };
        if second {
            op.target = Target::Doc(id(w, "m1"));
            op.parents = f(w, ["tm"]);
        }
        // Add L-only coverage across targets. A union of R heads alone
        // would incorrectly retain the other document or tree head.
        op.auth_deps = if i % 2 == 0 {
            f(w, [if second { "t0" } else { "tm" }])
        } else {
            f(w, ["m3"])
        };
        op.intent = IntentId::from_u64(5000 + i as u64);
        op.payload = Payload::Insert {
            pos: 0,
            text: text.into(),
        };
        rows.push(signed(op, "D1"));
    }
    rows
}

// Normalize only the page boundaries, preserving every scalar's identity,
// author and document, and charging one unit for each empty part.
#[derive(Debug, Eq, PartialEq)]
enum Unit {
    EmptyTree,
    Node(Node),
    EmptyDoc(NodeId),
    Scalar(NodeId, char, OpId, u32, ActorId),
}

fn units(parts: &[WidePart]) -> Vec<Unit> {
    let mut result = Vec::new();
    for part in parts {
        match part {
            WidePart::Tree(nodes) if nodes.is_empty() => result.push(Unit::EmptyTree),
            WidePart::Tree(nodes) => result.extend(nodes.iter().cloned().map(Unit::Node)),
            WidePart::Doc { doc, content } => {
                if content.text.is_empty() {
                    assert!(content.runs.is_empty());
                    result.push(Unit::EmptyDoc(*doc));
                }
                let mut chars = content.text.chars();
                for run in &content.runs {
                    assert!(run.len > 0);
                    for offset in run.offset..run.offset + run.len {
                        result.push(Unit::Scalar(
                            *doc,
                            chars.next().unwrap(),
                            run.op,
                            offset,
                            run.author,
                        ));
                    }
                }
                assert_eq!(chars.next(), None);
            }
        }
    }
    result
}

fn check_pages(
    e: &mut Engine,
    b: BranchId,
    version: &Frontier,
    scope: WideScope<'_>,
    limit: NonZeroUsize,
    late: &[&Signed],
) {
    let at = At::Frontier(version.clone());
    let tree = e.view_get(b, &at, Scope::Tree, None, ALL).unwrap();
    let SnapshotPage::Tree(nodes) = tree.items else {
        panic!("tree")
    };
    // These generated histories have no undone creations.
    let docs: Vec<_> = match scope {
        WideScope::Repository => nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Doc)
            .map(|n| n.id)
            .collect(),
        WideScope::Docs(set) => set.iter().copied().collect(),
    };
    let mut expected = match scope {
        WideScope::Repository => vec![WidePart::Tree(nodes)],
        WideScope::Docs(_) => Vec::new(),
    };
    expected.extend(docs.into_iter().map(|doc| WidePart::Doc {
        doc,
        content: document(e, b, &at, doc).1,
    }));
    let whole = e.view_wide_page(b, version, scope, None, ALL).unwrap();
    assert_eq!(whole.version, version);
    assert_eq!(whole.parts, expected);
    assert_eq!(whole.next, None);
    let expected = units(&whole.parts);
    for size in [ONE, limit] {
        let mut position = None;
        let mut consumed = 0;
        let mut pages = Pages::new(MOST_PAGES);
        loop {
            let page = e.view_wide_page(b, version, scope, position, size).unwrap();
            pages.follow(page.next.as_ref());
            assert_eq!(page.version, version);
            let got = units(&page.parts);
            assert!(got.len() <= size.get());
            // Only an empty set of documents answers with no part at all.
            assert!(!got.is_empty() || expected.is_empty());
            assert_eq!(got, expected[consumed..consumed + got.len()]);
            consumed += got.len();
            assert_eq!(page.next.is_some(), consumed < expected.len());
            if consumed == 1 && size == ONE && !late.is_empty() {
                assert!(page.next.is_some());
                admit(e, late);
            }
            position = page.next;
            if position.is_none() {
                break;
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 16,
        rng_seed: RngSeed::Fixed(0x6d06),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]
    #[test]
    fn wide_versions_pages_and_positions(
        edits in prop::collection::vec(
            (any::<bool>(), any::<bool>(), prop::sample::select(vec!["X", "树🦀", "e\u{301}", "abc"])), 1..7),
        prefix in any::<prop::sample::Index>(),
        mask in 0u8..8,
        size in 2usize..16,
        cached in any::<bool>(),
    ) {
        let (_dir, mut e) = engine(if cached { u64::MAX } else { 0 });
        let w = World::build();
        let rows = history(&w, &edits);
        let proposal_doc = NodeId(rows[6].id.0);
        admit_names(&mut e, &w, &["g1"]);
        admit(&mut e, &rows.iter().collect::<Vec<_>>());
        let limit = NonZeroUsize::new(size).unwrap();
        let ids = [id(&w, "c0"), id(&w, "m1"), proposal_doc];
        let selected: BTreeSet<_> = ids.iter().enumerate()
            .filter_map(|(i, &d)| (mask & (1 << i) != 0).then_some(d))
            .collect();
        let mut extended = selected.clone();
        extended.extend([MISSING, id(&w, "m3")]);
        for b in [MAIN, branch("B")] {
            let visible = |n: usize| maximal(&rows, rows[..n].iter()
                .filter(|r| r.op.branch == MAIN || r.op.branch == b).map(|r| r.id));
            let early = visible(prefix.index(rows.len() + 1));
            let a = anchor(&w, 6000, b, visible(rows.len() - 1), Frontier::root());
            admit(&mut e, &[&a]);
            for at in [At::Tip, At::Frontier(early), At::Anchor(a.id)] {
                let tree = e.view_get(b, &at, Scope::Tree, None, ALL).unwrap().version;
                prop_assert_eq!(e.scope_version(b, &at, WideScope::Docs(&BTreeSet::new())).unwrap(), tree.clone());
                let mut union: Vec<_> = tree.iter().copied().collect();
                let mut all = union.clone();
                for d in ids {
                    let single = document(&mut e, b, &at, d).0;
                    prop_assert_eq!(e.scope_version(b, &at, WideScope::Docs(&[d].into())).unwrap(), single.clone());
                    all.extend(single.iter().copied());
                    if selected.contains(&d) {
                        union.extend(single.iter().copied());
                    }
                }
                let v = e.scope_version(b, &at, WideScope::Docs(&selected)).unwrap();
                prop_assert_eq!(&v, &maximal(&rows, union));
                let scope = WideScope::Docs(&extended);
                prop_assert_eq!(e.scope_version(b, &at, scope).unwrap(), v.clone());
                check_pages(&mut e, b, &v, scope, limit, &[]);
                let repo = e.scope_version(b, &at, WideScope::Repository).unwrap();
                prop_assert_eq!(&repo, &maximal(&rows, all));
                prop_assert_eq!(&repo, &e.view_inclusion(b, &at, &[]).unwrap().0);
                prop_assert_eq!(&repo, &e.scope_version(b, &at, WideScope::Docs(&ids.into())).unwrap());
                check_pages(&mut e, b, &repo, WideScope::Repository, limit, &[]);
                let doc = ids[0];
                let len = document(&mut e, b, &At::Frontier(repo.clone()), doc).1.text.chars().count();
                let beyond = Some(WidePosition::Doc { doc, offset: len + 1 });
                prop_assert!(matches!(
                    e.view_wide_page(b, &repo, WideScope::Repository, beyond, ONE),
                    Err(ReadError::PageCursorInvalid)
                ));
                for bad in [
                    WidePosition::Tree { next: MISSING },
                    WidePosition::Doc { doc: MISSING, offset: 1 },
                    WidePosition::Doc { doc: id(&w, "t0"), offset: 0 },
                ] {
                    prop_assert!(matches!(
                        e.view_wide_page(b, &v, scope, Some(bad), ONE),
                        Err(ReadError::PageCursorInvalid)
                    ));
                }
            }
        }
        let b = branch("B");
        let v = e.scope_version(b, &At::Tip, WideScope::Repository).unwrap();
        let mut create = w.get("m1").op.clone();
        create.intent = IntentId::from_u64(7000);
        let late = signed(create, "D1");
        check_pages(&mut e, b, &v, WideScope::Repository, limit, &[&late, w.get("tX")]);
        prop_assert_ne!(v, e.scope_version(b, &At::Tip, WideScope::Repository).unwrap());
    }
}

#[test]
fn wide_empty_parts_and_position_boundaries() {
    let (_dir, mut e) = engine(u64::MAX);
    let w = World::build();
    let doc = id(&w, "c0");
    let other = id(&w, "m1");
    let set = BTreeSet::from([doc]);
    let scope = WideScope::Docs(&set);
    let _watch = e.subscribe(MAIN, Scope::Document(doc)).unwrap();
    admit_names(&mut e, &w, &["g1", "c0", "t0", "m1", "tm"]);
    let root = Frontier::root();
    for empty in [
        WideScope::Repository,
        WideScope::Docs(&BTreeSet::new()),
        scope,
    ] {
        check_pages(&mut e, MAIN, &root, empty, ALL, &[]);
    }
    let v = e.scope_version(MAIN, &At::Tip, scope).unwrap();
    let pos = |doc, offset| Some(WidePosition::Doc { doc, offset });
    assert!(matches!(
        e.view_wide_page(MAIN, &v, scope, pos(doc, 2), ALL),
        Err(ReadError::PageCursorInvalid)
    ));
    assert!(e.test_cache_state(MAIN, Scope::Document(doc)).unwrap().2);
    for (version, scope, position) in [
        (&v, scope, pos(doc, 3)),
        (&v, scope, pos(doc, usize::MAX)),
        (&v, scope, pos(other, 0)),
        (&v, WideScope::Repository, pos(MISSING, 0)),
        (&root, WideScope::Repository, pos(doc, 0)),
        (&root, scope, pos(doc, 1)),
        (&root, scope, Some(WidePosition::Tree { next: doc })),
        (&v, scope, Some(WidePosition::Tree { next: NodeId::ROOT })),
        // A chosen set has no tree part, so no position in one.
        (&v, scope, Some(WidePosition::Tree { next: doc })),
    ] {
        assert!(matches!(
            e.view_wide_page(MAIN, version, scope, position, ONE),
            Err(ReadError::PageCursorInvalid)
        ));
    }
    // The set starts at its document; only the repository starts at the tree.
    let chosen = e.view_wide_page(MAIN, &v, scope, None, ALL).unwrap();
    let content = document(&mut e, MAIN, &At::Tip, doc).1;
    assert_eq!(chosen.parts, [WidePart::Doc { doc, content }]);
    assert_eq!(chosen.next, None);
    let scope = WideScope::Repository;
    let v = e.scope_version(MAIN, &At::Tip, scope).unwrap();
    let last = Some(WidePosition::Tree {
        next: doc.max(other),
    });
    let tree = e.view_wide_page(MAIN, &v, scope, last, ONE).unwrap();
    assert!(
        matches!(&tree.parts[..], [WidePart::Tree(nodes)] if nodes.len() == 1 && nodes[0].id == doc.max(other))
    );
    assert_eq!(tree.next, pos(doc.min(other), 0));
    let page = e.view_wide_page(MAIN, &v, scope, tree.next, ALL).unwrap();
    let want = [doc.min(other), doc.max(other)].map(|doc| WidePart::Doc {
        doc,
        content: document(&mut e, MAIN, &At::Tip, doc).1,
    });
    assert_eq!(page.parts, want);
}

#[test]
fn wide_repository_orders_more_creations_than_fit_on_one_page() {
    let (_dir, mut e) = engine(u64::MAX);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "c0", "t0"]);
    let mut parent = w.id("c0");
    let mut rows = Vec::new();
    for n in 0..12 {
        let mut op = w.get("m1").op.clone();
        op.parents = [parent].into();
        op.intent = IntentId::from_u64(8000 + n);
        let row = signed(op, "D1");
        parent = row.id;
        rows.push(row);
    }
    admit(&mut e, &rows.iter().collect::<Vec<_>>());
    let version = [parent, w.id("t0")].into();
    check_pages(
        &mut e,
        MAIN,
        &version,
        WideScope::Repository,
        NonZeroUsize::new(5).unwrap(),
        &[],
    );
}

#[test]
fn wide_checks_heads_before_positions_and_filters() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "g2", "c0", "t0", "k1", "AN3"]);
    let empty = BTreeSet::new();
    for scope in [WideScope::Docs(&empty), WideScope::Repository] {
        for v in [f(&w, ["t0", "k1"]), f(&w, ["t0", "tX"])] {
            assert!(matches!(
                e.scope_version(MAIN, &At::Frontier(v.clone()), scope),
                Err(ReadError::UnknownBase)
            ));
            let bad = Some(WidePosition::Tree { next: MISSING });
            assert!(matches!(
                e.view_wide_page(MAIN, &v, scope, bad, ONE),
                Err(ReadError::UnknownBase)
            ));
        }
        assert!(matches!(
            e.scope_version(MAIN, &At::Anchor(w.id("c0")), scope),
            Err(ReadError::UnknownAnchor)
        ));
        assert!(matches!(
            e.scope_version(branch("B"), &At::Anchor(w.id("AN3")), scope),
            Err(ReadError::AnchorBranchMismatch(anchored)) if anchored == MAIN
        ));
    }
}

#[test]
fn wide_repository_includes_unplaced_creations_and_loads_only_on_demand() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    let create = &w.get("c0").op;
    let mut undo = w.get("m1").op.clone();
    undo.payload = Payload::Undo {
        target: deve_model::IntentKey {
            author: create.author,
            intent: create.intent,
        },
    };
    let undo = signed(undo, "D1");
    admit(&mut e, &[w.get("g1"), w.get("c0"), w.get("t0"), &undo]);
    let doc = id(&w, "c0");
    let scope = WideScope::Repository;
    let v = e.scope_version(MAIN, &At::Tip, scope).unwrap();
    assert_eq!(v, [w.id("t0"), undo.id].into());
    e.take_view_work();
    let first = e.view_wide_page(MAIN, &v, scope, None, ONE).unwrap();
    assert_eq!(first.parts, [WidePart::Tree(vec![])]);
    assert_eq!(first.next, Some(WidePosition::Doc { doc, offset: 0 }));
    assert_eq!(e.take_view_work().loads, 0);
    let second = e.view_wide_page(MAIN, &v, scope, first.next, ALL).unwrap();
    assert_eq!(e.take_view_work().loads, 1);
    assert_eq!(
        second.parts,
        [WidePart::Doc {
            doc,
            content: document(&mut e, MAIN, &At::Tip, doc).1
        }]
    );
    assert!(second.next.is_none());
}
