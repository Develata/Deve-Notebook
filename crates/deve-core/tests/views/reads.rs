use super::*;
use deve_core::{HistoryFilter, InclusionState, ReadError};
use deve_ledger::store::codec::Section;
use deve_ledger::store::{AliasChange, CrashEvent, PageAnswer, RequestStatus, with_crash_observer};
use deve_model::request::{Command, CommandBase, EditInput};
use deve_model::{NodeKind, Target};

fn single_snapshot_page(e: &Engine, r: &Receipt, section: Section, number: u64) -> PageAnswer {
    use std::{cell::Cell, rc::Rc};

    let snapshots = Rc::new(Cell::new(0));
    let observed = snapshots.clone();
    let answer = with_crash_observer(
        move |event| {
            if let CrashEvent::Barrier {
                phase: "snapshot", ..
            } = event
            {
                observed.set(observed.get() + 1);
            }
        },
        false,
        || e.request_detail(r.key, r.digest, r.fingerprint, section, number),
    )
    .unwrap();
    assert_eq!(snapshots.get(), 1, "{section:?} page {number}");
    answer
}

#[test]
fn views_request_detail_skips_inline_ops() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    bootstrap(&mut e, &w);
    let create = frame(w.get("c0"));
    let insert = frame(w.get("t0"));
    let mut frames = vec![create.as_slice(); 2049];
    frames[1024] = &insert;
    frames[2048] = &insert;
    let digest = RequestV1::signed_entry(repo("R1"), &frames)
        .unwrap()
        .digest();
    let r = receipt(
        e.settle_entry(request(1), repo("R1"), digest, &frames, CLOCK)
            .unwrap(),
    );
    assert_eq!(r.op_count, 2049);
    assert_eq!(r.inline_ops.len(), 1024);
    let page = |number| single_snapshot_page(&e, &r, Section::Ops, number);
    assert!(matches!(page(0), PageAnswer::NoSuchPage));
    let entry = |name, new| {
        let mut bytes = w.id(name).0.to_vec();
        bytes.push(u8::from(new));
        bytes
    };
    let mut expected = entry("t0", true);
    expected.extend(entry("c0", false).repeat(1023));
    assert_eq!(page(1), PageAnswer::Page(expected));
    assert_eq!(page(2), PageAnswer::Page(entry("t0", false)));
    assert_eq!(page(3), PageAnswer::NoSuchPage);
    assert_eq!(
        e.request_detail(r.key, digest, [0; 32], Section::Ops, 0)
            .unwrap(),
        PageAnswer::ReceiptChanged
    );
}

#[test]
fn views_request_detail_inline_boundary() {
    use deve_ledger::store::codec::{Position, TreePositions, encode_detail};
    use deve_model::code::Code;

    let (_dir, mut e) = engine(0);
    let w = World::build();
    bootstrap(&mut e, &w);
    for (n, len) in (1..).zip([0usize, 65_535, 65_536, 65_537, 131_072, 131_073]) {
        let detail = if len == 0 {
            Detail::None
        } else {
            // Eight count bytes, then 70 bytes per position plus its name.
            // All but the first position take 256 bytes (186-byte name).
            let count = (len - 8).div_ceil(256);
            let first_len = len - 8 - (count - 1) * 256 - 70;
            Detail::TreePositions(
                (1..=count)
                    .map(|i| TreePositions {
                        node: NodeId::from_u64(i as u64),
                        base: Some(Position {
                            parent: NodeId::ROOT,
                            name: "x".repeat(if i == 1 { first_len } else { 186 }),
                        }),
                        current: None,
                    })
                    .collect(),
            )
        };
        let (_, expected) = encode_detail(&detail).unwrap();
        assert_eq!(expected.len(), len);
        let result = e
            .settle_command::<Plan<'_>>(request(n), repo("R1"), [n; 32], CLOCK, |_| {
                Ok(Prepared::Refused {
                    code: Code::NodeChangedName,
                    detail: detail.into(),
                })
            })
            .unwrap();
        let CommandSettlement::Settled {
            settlement: Settlement::Receipt(r),
            ..
        } = result
        else {
            panic!("expected a recorded refusal")
        };
        assert_eq!(r.detail_bytes, len as u64);
        let page = |number| single_snapshot_page(&e, &r, Section::Detail, number);
        if len <= 65_536 {
            assert_eq!(r.inline_detail.as_ref(), Some(&expected));
        } else {
            assert!(r.inline_detail.is_none());
        }
        let mut pages = expected.chunks(65_536).filter(|_| len > 65_536);
        for number in 0..=3 {
            let answer = pages
                .next()
                .map_or(PageAnswer::NoSuchPage, |p| PageAnswer::Page(p.to_vec()));
            assert_eq!(page(number), answer, "len = {len}, page = {number}");
        }
    }
}

#[test]
fn views_command_receipt_paged_detail_at_fixed_fingerprint() {
    use deve_ledger::store::codec::{Overlap, RangeReason, encode_detail};
    let (_dir, mut e) = engine(0);
    let w = World::build();
    bootstrap(&mut e, &w);
    let detail = Detail::Overlaps(
        (0..11_000)
            .map(|i| Overlap {
                splice_index: i,
                lo: i,
                hi: i + 1,
                reason: RangeReason::RunBroken,
            })
            .collect(),
    );
    let (tag, expected) = encode_detail(&detail).unwrap();
    let ops = [w.get("c0")];
    let receipt = command_receipt(
        e.settle_command(request(1), repo("R1"), [1; 32], CLOCK, |_| {
            Ok(Prepared::Plan {
                plan: Plan {
                    ops: &ops,
                    fail_at: None,
                },
                detail: detail.into(),
            })
        })
        .unwrap(),
    );
    assert_eq!(receipt.detail_tag, tag);
    assert!(receipt.inline_detail.is_none());
    let mut contents = Vec::new();
    for number in 0..3 {
        let answer = e
            .request_detail(
                receipt.key,
                receipt.digest,
                receipt.fingerprint,
                Section::Detail,
                number,
            )
            .unwrap();
        let PageAnswer::Page(bytes) = answer else {
            panic!("expected detail page, got {answer:?}")
        };
        assert_eq!(bytes, expected.chunks(65_536).nth(number as usize).unwrap());
        contents.extend(bytes);
        if number == 0 {
            admit_names(&mut e, &w, &["t0"]);
        }
    }
    assert_eq!(contents, expected);
    assert_eq!(
        e.request_detail(
            receipt.key,
            receipt.digest,
            receipt.fingerprint,
            Section::Detail,
            3
        )
        .unwrap(),
        PageAnswer::NoSuchPage
    );
}

#[test]
fn views_next_base_after_synthetic_cross_dag_undo_and_resend() {
    let (_dir, mut e) = engine(u64::MAX);
    let w = World::build();
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["c0", "t0", "m1"]);
    let mut second = w.get("tm").op.clone();
    second.intent = w.get("t0").op.intent;
    let second = signed(second, "D1");
    admit(&mut e, &[&second]);
    let u1 = w.get("uP");
    let mut u2 = u1.op.clone();
    u2.target = second.op.target;
    u2.parents = [second.id].into();
    let u2 = signed(u2, "D1");
    let ops = [u1, &u2];
    let command = Command::UndoIntent {
        base: CommandBase {
            branch: MAIN,
            base: [w.id("t0"), second.id].into(),
            intent: u1.op.intent,
        },
        target_author: w.get("t0").op.author,
        target_intent: w.get("t0").op.intent,
    };
    let digest = RequestV1::command(repo("R1"), u1.op.author, command.clone())
        .unwrap()
        .digest();
    let outcome = e
        .settle_command(request(1), repo("R1"), digest, CLOCK, |_| {
            Ok(plan(&ops, None))
        })
        .unwrap();
    let receipt = command_receipt(outcome);
    let next = [u1.id, u2.id].into();
    assert_eq!(
        e.next_base(&command, receipt.inline_ops.iter().map(|op| op.id))
            .unwrap(),
        Some(next)
    );
    admit_names(&mut e, &w, &["tX", "m2"]);
    let RequestStatus::Receipt(recorded) = e.request_status(request(1), digest).unwrap() else {
        panic!("missing receipt")
    };
    assert_eq!(recorded, receipt);
    assert_eq!(
        e.next_base(&command, recorded.inline_ops.iter().map(|op| op.id))
            .unwrap(),
        Some([u1.id, u2.id].into())
    );
    let resend = e
        .settle_command::<Plan<'_>>(request(1), repo("R1"), digest, CLOCK, |_| {
            panic!("resend prepared again")
        })
        .unwrap();
    let resend = command_receipt(resend);
    assert_eq!(resend, receipt);
    let next = e
        .next_base(&command, resend.inline_ops.iter().map(|op| op.id))
        .unwrap()
        .unwrap();
    assert_eq!(next, [u1.id, u2.id].into());
    for op in [u1, &u2] {
        assert_eq!(
            e.project_base(&next, MAIN, op.op.target).unwrap().parents,
            [op.id].into()
        );
    }
    assert!(
        document(&mut e, MAIN, &At::Frontier(next.clone()), id(&w, "c0"))
            .1
            .text
            .is_empty()
    );
    assert!(
        document(&mut e, MAIN, &At::Frontier(next), id(&w, "m1"))
            .1
            .text
            .is_empty()
    );
}

#[test]
fn views_closure_crosses_invisible_dependencies() {
    for bytes in [0, 256, usize::MAX] {
        check_closure_crosses_invisible_dependencies(bytes);
    }
}
fn check_closure_crosses_invisible_dependencies(bytes: usize) {
    let (_dir, mut e) = engine(0);
    e.test_set_frontier_budget(bytes);
    let w = World::build();
    let mut through = main_after_hidden(&w).op;
    through.parents = Frontier::root();
    through.payload = Payload::Insert {
        pos: 0,
        text: "M".into(),
    };
    let through = signed(through, "D1");
    admit_names(&mut e, &w, &["g1", "g2", "c0", "t0", "k1"]);
    admit(&mut e, &[&through]);
    let doc = id(&w, "c0");
    let base = [through.id].into();
    let projected = e.project_base(&base, MAIN, Target::Doc(doc)).unwrap();
    assert_eq!(projected.parents, [through.id, w.id("t0")].into());
    assert_eq!(projected.base, [through.id].into());
    let at = At::Frontier(base);
    let (_, data) = document(&mut e, MAIN, &at, doc);
    assert_eq!(data.text.chars().count(), 3);
    assert!(char_ids(&data).contains(&(w.id("t0"), 0)));
    assert!(!char_ids(&data).iter().any(|&(id, _)| id == w.id("k1")));
    assert_eq!(
        e.tree_list(MAIN, &at, NodeId::ROOT, None, ALL)
            .unwrap()
            .items[0]
            .id,
        doc
    );
}

#[test]
fn views_closure_first_and_branch_theorem() {
    for budget in [0, 5_000, u64::MAX] {
        let (_dir, mut e) = engine(budget);
        let w = World::build();
        let m = main_after_hidden(&w);
        admit_names(&mut e, &w, &["g1", "g2", "c0", "t0", "k1"]);
        admit(&mut e, &[&m]);
        let at = At::Frontier([m.id].into());
        for (branch, text, expected) in [
            (
                MAIN,
                "abM",
                vec![(w.id("t0"), 0), (w.id("t0"), 1), (m.id, 0)],
            ),
            (
                branch("B"),
                "zabM",
                vec![(w.id("k1"), 0), (w.id("t0"), 0), (w.id("t0"), 1), (m.id, 0)],
            ),
            (
                branch("C"),
                "abM",
                vec![(w.id("t0"), 0), (w.id("t0"), 1), (m.id, 0)],
            ),
        ] {
            let doc = id(&w, "c0");
            let (_, page) = document(&mut e, branch, &at, doc);
            assert_eq!(page.text, text);
            assert_eq!(char_ids(&page), expected);
            let projection = e
                .project_base(&[m.id].into(), branch, Target::Doc(doc))
                .unwrap();
            assert_eq!(
                projection.parents,
                if branch == support::branch("B") {
                    [m.id, w.id("k1")].into()
                } else {
                    [m.id].into()
                }
            );
            let tree = e
                .project_base(&[m.id].into(), branch, Target::Tree)
                .unwrap();
            assert_eq!(tree.parents, f(&w, ["c0"]));
            assert_eq!(
                e.tree_list(branch, &at, NodeId::ROOT, None, ALL)
                    .unwrap()
                    .items[0]
                    .id,
                doc
            );
            assert_eq!(document(&mut e, branch, &At::Tip, doc).1, page);
        }
        admit_names(&mut e, &w, &["tX"]);
        let before = document(&mut e, MAIN, &at, id(&w, "c0"));
        assert_eq!(before.1.text, "abM");
        assert_eq!(
            char_ids(&before.1),
            [(w.id("t0"), 0), (w.id("t0"), 1), (m.id, 0)]
        );
        e.rebuild_derived().unwrap();
        assert_eq!(document(&mut e, MAIN, &at, id(&w, "c0")), before);
    }
}

#[test]
fn views_governance_anchor_versions_and_inclusion() {
    for bytes in [0, 256, usize::MAX] {
        check_governance_anchor_versions_and_inclusion(bytes);
    }
}
fn check_governance_anchor_versions_and_inclusion(bytes: usize) {
    let (dir, mut e) = engine(0);
    e.test_set_frontier_budget(bytes);
    let w = World::build();
    let before = e.repo_status().unwrap();
    assert_eq!(before.directory, dir.path().canonicalize().unwrap());
    assert_eq!(before.repo, repo("R1"));
    assert_eq!(before.readable_versions, [1]);
    assert!(!before.initialized);
    let init = bootstrap(&mut e, &w);
    assert!(
        matches!(e.request_status(init.key, init.digest).unwrap(), RequestStatus::Receipt(r) if r == init)
    );
    assert!(e.repo_status().unwrap().initialized);
    admit_names(&mut e, &w, &["AN3", "c0", "t0", "g2", "k1", "AN2"]);
    let empty = At::Anchor(w.id("AN3"));
    let (r, items) = e
        .view_inclusion(MAIN, &empty, &[w.id("tX"), w.id("k1")])
        .unwrap();
    assert!(r.is_empty());
    assert_eq!(items[0].state, InclusionState::Unknown);
    assert_eq!(items[1].state, InclusionState::CommittedAfter);
    assert!(!items[1].visible);
    let empty_doc = e
        .view_get(
            MAIN,
            &empty,
            Scope::Document(id(&w, "c0")),
            None,
            NonZeroUsize::MIN,
        )
        .unwrap();
    assert!(empty_doc.version.is_empty() && empty_doc.next.is_none());
    assert_eq!(
        empty_doc.items,
        SnapshotPage::Document(DocumentPage {
            text: String::new(),
            runs: Vec::new(),
        })
    );
    let empty_anchors = e.anchor_list(MAIN, &empty, None, None, ALL).unwrap();
    assert!(
        empty_anchors.version.is_empty()
            && empty_anchors.items.is_empty()
            && empty_anchors.next.is_none()
    );
    let (grants, heads) = e.identity_grants(&empty, None, None, ALL).unwrap();
    assert!(
        grants.version.is_empty()
            && grants.items.is_empty()
            && grants.next.is_none()
            && heads.is_empty()
    );
    let other = At::Anchor(w.id("AN2"));
    let anchors = e.anchor_list(MAIN, &other, None, None, ALL).unwrap();
    assert_eq!(anchors.version, f(&w, ["k1"]));
    assert!(anchors.items.is_empty());
    assert!(matches!(
        e.view_get(MAIN, &other, Scope::Tree, None, ALL),
        Err(ReadError::AnchorBranchMismatch(branch)) if branch != MAIN
    ));
    assert!(matches!(
        e.view_get(MAIN, &At::Anchor(w.id("t0")), Scope::Tree, None, ALL),
        Err(ReadError::UnknownAnchor)
    ));
    assert!(matches!(
        e.view_get(MAIN, &At::Frontier(f(&w, ["k1"])), Scope::Tree, None, ALL),
        Err(ReadError::UnknownBase)
    ));
    assert!(matches!(
        e.view_get(MAIN, &At::Frontier(f(&w, ["tX"])), Scope::Tree, None, ALL),
        Err(ReadError::UnknownBase)
    ));
    admit_names(&mut e, &w, &["tX", "g7"]);
    let (r2, items) = e
        .view_inclusion(MAIN, &At::Frontier(r.clone()), &[w.id("tX")])
        .unwrap();
    assert_eq!(r, r2);
    assert_eq!(items[0].state, InclusionState::CommittedAfter);
    let a = anchor(&w, 1001, MAIN, f(&w, ["g7"]), Frontier::root());
    admit(&mut e, &[&a]);
    let at = At::Anchor(a.id);
    let (r, text) = document(&mut e, MAIN, &at, id(&w, "c0"));
    assert_eq!(r, f(&w, ["tX"]));
    assert_eq!(text.text, "Xab");
    assert_eq!(
        document(&mut e, MAIN, &At::Frontier(r.clone()), id(&w, "c0")),
        (r.clone(), text)
    );
    assert!(
        e.anchor_list(MAIN, &At::Frontier(r), None, None, ALL)
            .unwrap()
            .items
            .is_empty()
    );
    let (page, heads) = e.identity_grants(&at, None, None, ALL).unwrap();
    assert_eq!(page.version, f(&w, ["g7"]));
    assert_eq!(heads, f(&w, ["g7"]));
    assert_eq!(
        page.items.iter().map(|item| item.id).collect::<Vec<_>>(),
        [w.id("g1"), w.id("g7")]
    );
    let grant_version = page.version;
    let (page, heads) = e
        .identity_grants(&At::Frontier([a.id].into()), Some(key("D4")), None, ALL)
        .unwrap();
    assert_eq!(page.version, [a.id].into());
    assert_eq!(heads, f(&w, ["g7"]));
    assert_eq!(page.items[0].id, w.id("g7"));
    assert_eq!(page.items.len(), 1);
    assert!(matches!(
        e.view_get(MAIN, &At::Frontier(grant_version), Scope::Tree, None, ALL),
        Err(ReadError::UnknownBase)
    ));
    let (r, items) = e
        .view_inclusion(MAIN, &at, &[w.id("tX"), w.id("g7")])
        .unwrap();
    assert_eq!(r, f(&w, ["tX"]));
    assert_eq!(
        e.project_base(&f(&w, ["g7"]), MAIN, Target::Doc(id(&w, "c0")))
            .unwrap()
            .parents,
        f(&w, ["tX"])
    );
    assert_eq!(items[0].state, InclusionState::Included);
    assert_eq!(items[1].state, InclusionState::CommittedAfter);
    assert!(!items[1].visible);
}

#[test]
fn views_next_base_projections_and_scope_reuse() {
    for bytes in [0, 256, usize::MAX] {
        check_next_base_projections_and_scope_reuse(bytes);
    }
}
fn check_next_base_projections_and_scope_reuse(bytes: usize) {
    let (_dir, mut e) = engine(0);
    e.test_set_frontier_budget(bytes);
    let w = World::build();
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["c0", "t0", "m1", "tm"]);
    let at = At::Frontier(f(&w, ["t0", "tm"]));
    let doc = id(&w, "c0");
    let (r, text) = document(&mut e, MAIN, &at, doc);
    assert_eq!(r, f(&w, ["t0", "m1"]));
    assert_eq!(text.text, "ab");
    let fixed = At::Frontier(r);
    assert_eq!(document(&mut e, MAIN, &fixed, doc).1, text);
    assert_eq!(document(&mut e, MAIN, &at, id(&w, "m1")).1.text, "z");
    assert!(
        document(&mut e, MAIN, &fixed, id(&w, "m1"))
            .1
            .text
            .is_empty()
    );
    admit_names(&mut e, &w, &["tX", "g7"]);
    let ops = [w.get("e1")];
    let outcome = e
        .settle_command(request(1), repo("R1"), [1; 32], CLOCK, |_| {
            Ok(plan(&ops, None))
        })
        .unwrap();
    let receipt = command_receipt(outcome);
    let base = CommandBase {
        branch: MAIN,
        base: f(&w, ["t0"]),
        intent: IntentId::from_u64(3),
    };
    let edit = Command::DocEdit {
        doc,
        base: base.clone(),
        merge: false,
        input: EditInput::Splices(Vec::new()),
    };
    let next = e
        .next_base(&edit, receipt.inline_ops.iter().map(|op| op.id))
        .unwrap()
        .unwrap();
    assert_eq!(next, f(&w, ["e1"]));
    let (r, text) = document(&mut e, MAIN, &At::Frontier(next.clone()), doc);
    assert_eq!(r, next);
    assert_eq!(text.text, "Xa");
    assert_eq!(char_ids(&text), [(w.id("tX"), 0), (w.id("t0"), 0)]);
    assert_eq!(
        e.project_base(&next, MAIN, Target::Doc(doc))
            .unwrap()
            .parents,
        f(&w, ["e1", "tX"])
    );
    assert_eq!(
        e.project_base(&next, MAIN, Target::Tree).unwrap().parents,
        f(&w, ["c0"])
    );
    assert_eq!(e.next_base(&edit, []).unwrap(), Some(base.base.clone()));
    let create = Command::AnchorCreate {
        base: base.clone(),
        name: "a",
        message: "",
    };
    assert_eq!(
        e.next_base(&create, [w.id("AN3")]).unwrap(),
        Some(base.base)
    );
    let alias = Command::BranchAliasPut {
        name: "other",
        expected: None,
        to: branch("B"),
        intent: IntentId::from_u64(4),
    };
    assert_eq!(e.next_base(&alias, []).unwrap(), None);
    let remove = Command::BranchAliasRemove {
        name: "other",
        expected: branch("B"),
        intent: IntentId::from_u64(5),
    };
    assert_eq!(e.next_base(&remove, []).unwrap(), None);
    // The independent receipt ops stand for two target DAGs.
    let multi = e.next_base(&edit, [w.id("e1"), w.id("tm")]).unwrap();
    assert_eq!(multi, Some(f(&w, ["e1", "tm"])));
    let resend = e
        .settle_command::<Plan<'_>>(request(1), repo("R1"), [1; 32], CLOCK, |_| {
            panic!("already recorded")
        })
        .unwrap();
    assert_eq!(command_receipt(resend), receipt);
}

#[test]
fn views_anchor_tip_ledger_maximality_and_fixed_pages() {
    for bytes in [0, 256, usize::MAX] {
        check_anchor_tip_ledger_maximality_and_fixed_pages(bytes);
    }
}
fn check_anchor_tip_ledger_maximality_and_fixed_pages(bytes: usize) {
    let (_dir, mut e) = engine(0);
    e.test_set_frontier_budget(bytes);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "AN3"]);
    let first = e.anchor_list(MAIN, &At::Tip, None, None, ALL).unwrap();
    assert_eq!(first.version, f(&w, ["AN3"]));
    let a2 = anchor(&w, 1002, MAIN, Frontier::root(), f(&w, ["AN3"]));
    let others: Vec<_> = (1010..1040)
        .map(|n| anchor(&w, n, MAIN, Frontier::root(), Frontier::root()))
        .collect();
    admit(&mut e, &[&a2]);
    admit(&mut e, &others.iter().collect::<Vec<_>>());
    let first = e
        .anchor_list(MAIN, &At::Tip, None, None, NonZeroUsize::MIN)
        .unwrap();
    let expected: Frontier = std::iter::once(a2.id)
        .chain(others.iter().map(|op| op.id))
        .collect();
    assert_eq!(first.version, expected);
    let late = anchor(&w, 1040, MAIN, Frontier::root(), [a2.id].into());
    // Grant is inherited from a2, as with AN3.
    let mut op = late.op;
    op.auth_deps = Frontier::root();
    let late = signed(op, "D1");
    admit(&mut e, &[&late]);
    e.rebuild_derived().unwrap();
    let second = e
        .anchor_list(MAIN, &At::Tip, None, first.next.as_ref(), ALL)
        .unwrap();
    assert_eq!(second.version, expected);
    assert!(second.next.is_none());
    let reuse = At::Frontier(expected.clone());
    let replay = e
        .anchor_list(MAIN, &reuse, None, None, NonZeroUsize::MIN)
        .unwrap();
    assert_eq!(first, replay);
    assert_eq!(
        second,
        e.anchor_list(MAIN, &reuse, None, replay.next.as_ref(), ALL)
            .unwrap()
    );
    let actual: Vec<_> = first.items.into_iter().chain(second.items).collect();
    assert_eq!(actual.len(), 32);
    assert_eq!(
        actual.iter().map(|row| row.id).collect::<Frontier>(),
        expected.iter().copied().chain([w.id("AN3")]).collect()
    );
    assert!(actual.iter().any(|row| row.id == w.id("AN3")));
    assert!(!actual.iter().any(|row| row.id == late.id));
    assert_eq!(
        e.anchor_list(MAIN, &At::Frontier(expected), None, None, ALL)
            .unwrap()
            .items,
        actual
    );
}

/// P4b's vector V2 width: `A_tip` with 32,763 concurrent maximal anchors, listed across pages.
#[test]
#[ignore = "heavy: V2 width, run in release"]
fn views_anchor_tip_v2_width() {
    const WIDTH: usize = 32_763;
    const PAGE: usize = 1000;
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "g2"]);
    let anchors: Vec<_> = (0..WIDTH as u64)
        .map(|n| anchor(&w, 100_000 + n, MAIN, Frontier::root(), Frontier::root()))
        .collect();
    for chunk in anchors.chunks(1024) {
        admit(&mut e, &chunk.iter().collect::<Vec<_>>());
    }
    // Two more maximal Repository ops that the MAIN listing must filter out:
    // a grant and an anchor of another branch.
    let other = anchor(&w, 99_998, branch("B"), Frontier::root(), Frontier::root());
    admit(&mut e, &[&other]);
    let listed_expected: Frontier = anchors.iter().map(|op| op.id).collect();
    let version: Frontier = listed_expected
        .iter()
        .copied()
        .chain([w.id("g2"), other.id])
        .collect();
    let payloads: std::collections::BTreeMap<OpId, deve_model::Anchor> = anchors
        .iter()
        .map(|op| {
            let Payload::Anchor(a) = &op.op.payload else {
                unreachable!()
            };
            (op.id, a.clone())
        })
        .collect();
    let page = NonZeroUsize::new(PAGE).unwrap();

    // Pages the whole listing, checking every page's version, size and payloads.
    let list_all = |e: &mut Engine, at: &At, late: Option<&Signed>| {
        let mut pages = Vec::new();
        let mut cursor = None;
        loop {
            let p = e
                .anchor_list(MAIN, at, None, cursor.as_ref(), page)
                .unwrap();
            assert_eq!(p.version, version);
            assert!((1..=PAGE).contains(&p.items.len()));
            for row in &p.items {
                assert_eq!(Some(&row.anchor), payloads.get(&row.id));
            }
            cursor = p.next.clone();
            pages.push(p);
            assert!(pages.len() <= WIDTH.div_ceil(PAGE), "no progress");
            if cursor.is_none() {
                return pages;
            }
            if let (1, Some(late)) = (pages.len(), late) {
                // An anchor admitted between pages joins neither the version nor the listing.
                admit(e, &[late]);
            }
        }
    };
    let late = anchor(&w, 99_999, MAIN, Frontier::root(), Frontier::root());
    let pages = list_all(&mut e, &At::Tip, Some(&late));
    assert_eq!(pages.len(), WIDTH.div_ceil(PAGE));
    let listed: Vec<OpId> = pages
        .iter()
        .flat_map(|p| p.items.iter().map(|row| row.id))
        .collect();
    assert_eq!(listed.len(), WIDTH);
    assert_eq!(
        listed.iter().copied().collect::<Frontier>(),
        listed_expected
    );
    // The returned version, reused, gives the same pages, page by page.
    let reuse = list_all(&mut e, &At::Frontier(version.clone()), None);
    assert_eq!(
        reuse.iter().map(|p| &p.items).collect::<Vec<_>>(),
        pages.iter().map(|p| &p.items).collect::<Vec<_>>()
    );
}

#[test]
fn views_d36_anchor_first_error_order() {
    use deve_ledger::{AnchorFault, Rejection};
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "g2", "c0", "t0", "k1", "tX"]);
    let mut triple = w.get("AN6").op.clone();
    let Payload::Anchor(payload) = &mut triple.payload else {
        unreachable!()
    };
    payload.frontier = f(&w, ["k1", "t0", "tX"]);
    let triple = signed(triple, "D1");
    let result = deliver(&mut e, &[&triple, w.get("AN6"), w.get("AN1")]);
    assert_eq!(
        result.responses,
        [
            AnchorFault::NotInPast,
            AnchorFault::NotAntichain,
            AnchorFault::NotVisible
        ]
        .map(|fault| Response::New(State::Rejected(Rejection::InvalidAnchor(fault))))
    );
}

#[test]
fn views_tree_resolution_ambiguity_and_checkout() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "c0", "m1", "t0"]);
    assert_eq!(
        e.tree_resolve(MAIN, &At::Tip, NodeId::ROOT, &["notes.md"])
            .unwrap(),
        (f(&w, ["m1"]), id(&w, "c0"), NodeKind::Doc)
    );
    let doc = Scope::Document(id(&w, "c0"));
    let prefix = e
        .view_checkout(MAIN, &At::Tip, doc, None, NonZeroUsize::MIN)
        .unwrap();
    admit_names(&mut e, &w, &["tX"]);
    let suffix = e
        .view_checkout(MAIN, &At::Tip, doc, prefix.next.as_ref(), ALL)
        .unwrap();
    assert_eq!(suffix.version, prefix.version);
    let (SnapshotPage::Document(prefix), SnapshotPage::Document(suffix)) =
        (prefix.items, suffix.items)
    else {
        panic!("expected text pages");
    };
    assert_eq!((prefix.text.as_str(), suffix.text.as_str()), ("a", "b"));
    let mut dup = w.get("m1").op.clone();
    dup.intent = IntentId::from_u64(1003);
    let Payload::Move(mv) = &mut dup.payload else {
        unreachable!()
    };
    mv.name = "notes.md".into();
    let dup = signed(dup, "D1");
    admit(&mut e, &[&dup]);
    let Err(ReadError::AmbiguousPath(error)) =
        e.tree_resolve(MAIN, &At::Tip, NodeId::ROOT, &["notes.md", "missing"])
    else {
        panic!("expected ambiguity at the first component");
    };
    let mut expected = [
        (id(&w, "c0"), NodeKind::Doc),
        (NodeId(dup.id.0), NodeKind::Doc),
    ];
    expected.sort_by_key(|(id, _)| *id);
    assert_eq!(error.candidates, expected);
    assert_eq!(error.component, 0);
    assert_eq!(error.parent, NodeId::ROOT);
    assert_eq!(error.version, [w.id("m1"), dup.id].into());
}

#[test]
fn views_history_received_ms_local_across_fragments_and_clockless_admission() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "c0", "t0"]);
    let slice = e
        .deliver_product_slice(
            &[&frame(w.get("tX"))],
            DeliverySliceLimits::default(),
            &|| None,
        )
        .unwrap();
    assert_eq!(slice.responses, [Response::New(State::Admitted)]);

    let mut cursor = None;
    for (name, offset, time) in [("t0", 0, Some(100)), ("t0", 1, Some(100)), ("tX", 0, None)] {
        let page = e
            .history_list(
                MAIN,
                &At::Tip,
                id(&w, "c0"),
                HistoryFilter::default(),
                cursor.as_ref(),
                NonZeroUsize::MIN,
            )
            .unwrap();
        assert_eq!(page.items.len(), 1);
        let row = &page.items[0];
        assert_eq!(row.position.key.1, w.id(name));
        assert_eq!(row.position.offset, offset);
        assert_eq!(row.received_ms_local, time);
        cursor = page.next;
    }
    assert!(cursor.is_none());
}

#[test]
fn views_history_positions_heights_and_rebuild() {
    for bytes in [0, 256, usize::MAX] {
        check_history_positions_heights_and_rebuild(bytes);
    }
}
fn check_history_positions_heights_and_rebuild(bytes: usize) {
    let (_dir, mut e) = engine(0);
    e.test_set_frontier_budget(bytes);
    let w = World::build();
    let names = ["g1", "c0", "t0", "tX", "g7", "e1"];
    admit_names(&mut e, &w, &names);
    let doc = id(&w, "c0");
    let read = |e: &Engine, at: &At, size: usize| {
        let limit = NonZeroUsize::new(size).unwrap();
        let mut cursor = None;
        let mut pages = Vec::new();
        let mut guard = Pages::new(MOST_PAGES);
        loop {
            let page = e
                .history_list(
                    MAIN,
                    at,
                    doc,
                    HistoryFilter::default(),
                    cursor.as_ref(),
                    limit,
                )
                .unwrap();
            guard.follow(page.next.as_ref());
            assert_eq!(page.version, f(&w, ["e1"]));
            cursor = page.next.clone();
            pages.push(page);
            if cursor.is_none() {
                break;
            }
        }
        pages
    };
    let fixed = At::Frontier(f(&w, ["e1"]));
    let expected = [(2, w.id("t0")), (3, w.id("tX")), (5, w.id("e1"))];
    let sizes = [1, 2, 3, 50];
    let before = sizes.map(|size| read(&e, &fixed, size));
    for pages in &before {
        let keys: Vec<_> = pages
            .iter()
            .flat_map(|page| &page.items)
            .filter(|fragment| fragment.last)
            .map(|fragment| fragment.position.key)
            .collect();
        assert_eq!(keys, expected);
    }
    assert_eq!(before[0][1].items[0].position.offset, 1);
    let first = e
        .history_list(
            MAIN,
            &At::Tip,
            doc,
            HistoryFilter::default(),
            None,
            NonZeroUsize::MIN,
        )
        .unwrap();
    e.test_reader()
        .at_cut(|cut| {
            let target = Target::Doc(doc);
            let before = cut.heads(target, MAIN)?;
            admit_names(&mut e, &w, &["e1b"]);
            assert!(
                e.test_reader()
                    .at_cut(|current| current.header(w.id("e1b")))?
                    .is_some()
            );
            assert_eq!(cut.heads(target, MAIN)?, before);
            assert!(cut.header(w.id("e1b"))?.is_none());
            Ok(())
        })
        .unwrap();
    e.rebuild_derived().unwrap();
    let second = e
        .history_list(
            MAIN,
            &At::Tip,
            doc,
            HistoryFilter::default(),
            first.next.as_ref(),
            NonZeroUsize::MIN,
        )
        .unwrap();
    assert_eq!(second, before[0][1]);
    let after = sizes.map(|size| read(&e, &fixed, size));
    assert_eq!(before, after);
    let encodings = |pages: &[deve_core::Page<
        Vec<deve_core::HistoryFragment>,
        deve_core::HistoryPosition,
    >]| {
        pages
            .iter()
            .map(|page| {
                page.items
                    .iter()
                    .map(|fragment| encode(&fragment.op))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    for (before, after) in before.iter().zip(&after) {
        assert_eq!(encodings(before), encodings(after));
    }
    let filtered = e
        .history_list(
            MAIN,
            &fixed,
            doc,
            HistoryFilter {
                author: Some(support::actor("U1")),
                intent: None,
            },
            None,
            ALL,
        )
        .unwrap();
    assert_eq!(filtered.items[0].position.key, expected[2]);
    assert_eq!(filtered.items.len(), 1);
}

#[test]
fn views_alias_cursor_checks_rebindings_before_the_page_position() {
    let (_dir, mut e) = engine(0);
    bootstrap(&mut e, &World::build());
    let put = |e: &mut Engine, n, branch| {
        command_receipt(
            e.settle_command::<Plan<'_>>(request(n), repo("R1"), [n; 32], CLOCK, |_| {
                Ok(Prepared::Alias(AliasChange::Put {
                    name: "draft".to_owned(),
                    branch,
                }))
            })
            .unwrap(),
        )
    };
    put(&mut e, 1, branch("B"));
    let (rows, next) = e.branch_alias_list(None, NonZeroUsize::MIN).unwrap();
    assert_eq!(rows, [("draft".to_owned(), branch("B"))]);
    let cursor = next.unwrap();
    put(&mut e, 2, branch("C"));
    assert!(matches!(
        e.branch_alias_list(Some(&cursor), ALL),
        Err(ReadError::AliasesChanged)
    ));
    put(&mut e, 3, branch("B"));
    assert_eq!(
        e.branch_alias_list(Some(&cursor), ALL).unwrap(),
        (vec![("main".to_owned(), MAIN)], None)
    );
}

#[test]
fn views_alias_cursor_and_receipt_pages() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    bootstrap(&mut e, &w);
    assert_eq!(
        e.branch_alias_list(None, ALL).unwrap().0,
        [("main".to_owned(), MAIN)]
    );
    let mut put = |n, name: &str| {
        command_receipt(
            e.settle_command::<Plan<'_>>(request(n), repo("R1"), [n; 32], CLOCK, |_| {
                Ok(Prepared::Alias(AliasChange::Put {
                    name: name.to_owned(),
                    branch: branch("B"),
                }))
            })
            .unwrap(),
        )
    };
    put(1, "alpha");
    let receipt = put(2, "beta");
    let before = e.branch_alias_list(None, ALL).unwrap();
    assert_eq!(
        before.0,
        [
            ("alpha".into(), branch("B")),
            ("beta".into(), branch("B")),
            ("main".into(), MAIN),
        ]
    );
    let (rows, next) = e.branch_alias_list(None, NonZeroUsize::MIN).unwrap();
    assert_eq!(rows, [("alpha".to_owned(), branch("B"))]);
    assert_eq!(e.branch_alias_resolve("main").unwrap(), Some(MAIN));
    assert_eq!(e.branch_alias_resolve("beta").unwrap(), Some(branch("B")));
    assert_eq!(e.branch_alias_resolve("absent").unwrap(), None);
    assert_eq!(
        e.request_detail(receipt.key, receipt.digest, [0; 32], Section::Detail, 0)
            .unwrap(),
        PageAnswer::ReceiptChanged
    );
    e.rebuild_derived().unwrap();
    assert_eq!(e.branch_alias_list(None, ALL).unwrap(), before);
    assert_eq!(e.branch_alias_resolve("beta").unwrap(), Some(branch("B")));
    assert_eq!(
        e.branch_alias_list(next.as_ref(), ALL).unwrap().0,
        [("beta".to_owned(), branch("B")), ("main".to_owned(), MAIN)]
    );
    e.settle_command::<Plan<'_>>(request(3), repo("R1"), [3; 32], CLOCK, |_| {
        Ok(Prepared::Alias(AliasChange::Remove("beta".to_owned())))
    })
    .unwrap();
    assert!(matches!(
        e.branch_alias_list(next.as_ref(), ALL),
        Err(ReadError::AliasesChanged)
    ));
}

#[test]
fn views_request_status_in_creating_key_namespace() {
    let (dir, mut e) = engine(0);
    let w = World::build();
    let init = bootstrap(&mut e, &w);
    let frame = frame(w.get("t0"));
    let inputs = [frame.as_slice()];
    let digest = RequestV1::signed_entry(repo("R1"), &inputs)
        .unwrap()
        .digest();
    assert!(matches!(
        e.settle_entry(request(1), repo("R1"), digest, &inputs, CLOCK)
            .unwrap(),
        Settlement::Waiting { .. }
    ));
    e.close().unwrap();
    let store = Store::open(dir.path(), repo("R1"), Options::default(), CLOCK).unwrap();
    let e = view_engine(store, dir.path(), 0).unwrap();
    assert_eq!(
        e.request_status(init.key, init.digest).unwrap(),
        RequestStatus::Receipt(init)
    );
    assert_eq!(
        e.request_status(request(1), digest).unwrap(),
        RequestStatus::Waiting
    );
    assert_eq!(
        e.request_status(request(0), digest).unwrap(),
        RequestStatus::RequestConflict
    );
    assert_eq!(
        e.request_status(request(2), digest).unwrap(),
        RequestStatus::Unknown
    );
    for n in [0, 1] {
        let other = RequestKey {
            creating_key: key("D2"),
            ..request(n)
        };
        assert_eq!(
            e.request_status(other, digest).unwrap(),
            RequestStatus::Unknown
        );
    }
}

#[test]
fn views_anchor_list_filters_foreign_cut_and_branch_version() {
    let (_dir, mut e) = engine(0);
    let w = World::build();
    admit_names(&mut e, &w, &["g1", "g2", "c0", "t0", "k1", "AN3", "AN2"]);
    let other = anchor(
        &w,
        3000,
        branch("B"),
        f(&w, ["AN3", "AN2"]),
        Frontier::root(),
    );
    admit(&mut e, &[&other]);
    let mut op = w.get("tX").op.clone();
    op.auth_deps = f(&w, ["AN3"]);
    let text = signed(op, "D1");
    admit(&mut e, &[&text]);
    let outside = anchor(&w, 3001, MAIN, Frontier::root(), Frontier::root());
    admit(&mut e, &[&outside]);
    let (version, _) = document(&mut e, MAIN, &At::Tip, id(&w, "c0"));
    assert_eq!(version, [text.id].into());
    for (at, expected) in [
        (At::Anchor(other.id), f(&w, ["AN3", "AN2"])),
        (At::Frontier(version.clone()), version),
    ] {
        let page = e.anchor_list(MAIN, &at, None, None, ALL).unwrap();
        assert_eq!(page.version, expected);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, w.id("AN3"));
        assert!(page.next.is_none());
    }
}

#[test]
fn repository_page_at_anchor_missing_member_is_corrupt() {
    let w = World::build();
    for budget in [0, 256, usize::MAX] {
        for isolate_direct in [false, true] {
            let (_dir, mut e) = engine(0);
            admit_names(&mut e, &w, &["g1", "g2", "c0", "t0", "k1", "AN3", "AN2"]);
            let other = anchor(
                &w,
                3000,
                branch("B"),
                f(&w, ["AN3", "AN2"]),
                Frontier::root(),
            );
            admit(&mut e, &[&other]);
            e.test_set_frontier_budget(budget);
            if isolate_direct {
                // The unmodified history can discover a missing head when
                // probing an earlier grant. Isolate the direct-member lookup
                // as well, with AN3 the only remaining repository history key.
                for id in [w.id("g1"), w.id("g2"), w.id("AN2"), other.id] {
                    e.test_delete_history(id).unwrap();
                }
            }
            let at = At::Anchor(other.id);
            let page = e.anchor_list(MAIN, &at, None, None, ALL).unwrap();
            assert_eq!(
                page.items.iter().map(|item| item.id).collect::<Vec<_>>(),
                [w.id("AN3")]
            );
            e.test_store()
                .test_edit_raw_row("ops", &w.id("AN3").0, None)
                .unwrap();
            let answer = e.anchor_list(MAIN, &at, None, None, ALL);
            assert!(
                matches!(
                    answer,
                    Err(ReadError::Store(
                        deve_ledger::store::StoreError::StoreCorrupt(_)
                    ))
                ),
                "{answer:?}"
            );
        }
    }
}
