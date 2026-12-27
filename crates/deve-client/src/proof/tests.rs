use super::*;
use crate::{backup::example, identity::Ticket};
use deve_editor::Revision;
use deve_model::{
    Frontier,
    request::{CommandBase, RequestV1, Splice},
};
use deve_protocol::parts::UploadPlan;
use std::sync::Arc;

fn base() -> CommandBase {
    CommandBase {
        branch: example().address.branch,
        base: Frontier::root(),
        intent: IntentId([7; 16]),
    }
}

fn material(cmd: Command<'_>) -> Material {
    let b = example();
    let r = RequestV1::command(b.repo, ActorId([6; 32]), cmd).unwrap();
    Material {
        ticket: Arc::new(Ticket {
            id: [3; 16],
            sent: Default::default(),
        }),
        edit: EditId(4),
        step: StepId(5),
        frozen: crate::submission::Frozen {
            plan: Arc::new(UploadPlan::write(b.key, [3; 16], &r).unwrap()),
            wide: false,
        },
    }
}

fn cuts() -> Material {
    material(Command::DocEdit {
        base: base(),
        doc: example().address.doc,
        merge: true,
        input: EditInput::Splices(vec![
            Splice {
                pos: 0,
                len: 1,
                text: "abc",
            },
            Splice {
                pos: 4,
                len: 0,
                text: "字🦀",
            },
        ]),
    })
}
fn op(n: u64) -> OpId {
    OpId::from_u64(n)
}

fn ops(start: u64, len: u64) -> Vec<OpEntry> {
    (start..start + len)
        .map(|n| OpEntry {
            op: op(n),
            new: n % 2 == 0,
        })
        .collect()
}

fn receipt(count: u64) -> Receipt {
    let b = example();
    Receipt {
        repo: b.repo,
        creating_key: b.key,
        request_id: [3; 16],
        digest: [7; 32],
        state: ReceiptState::Committed,
        op_count: count,
        detail_tag: 0,
        detail_bytes: 0,
        fingerprint: [8; 32],
        ops: ops(0, count.min(1024)),
        detail: Some(Bytes(vec![])),
    }
}

fn proof(n: u64) -> Proof {
    Pages::new(receipt(n)).unwrap().finish(&cuts()).unwrap()
}

fn point(n: u8) -> Point {
    Point {
        revision: Revision(n.into()),
        heads: vec![op(0)],
        fingerprint: [n; 32],
        cursor: Bytes(vec![7]),
        len: 9,
    }
}

fn at(p: &Point) -> Version {
    Version {
        count: 1,
        heads: Some(p.heads.clone()),
        frontier_ref: [1; 16],
        fingerprint: p.fingerprint,
    }
}

fn inclusion(p: &Point, n: usize) -> ViewInclusionResult {
    ViewInclusionResult {
        version: at(p),
        answers: vec![
            Inclusion {
                state: InclusionState::Included,
                visible: false
            };
            n
        ],
    }
}

#[test]
fn the_last_ops_page_has_a_fixed_remaining_size_and_identity() {
    assert!(Pages::new(receipt(10_001)).is_err());
    assert!(Pages::new(receipt(10_000)).is_ok());
    let begin = || Pages::new(receipt(2050)).unwrap();
    assert!(begin().finish(&cuts()).is_err());
    let mut pages = begin();
    assert_eq!(pages.ids.capacity(), 2050);
    assert!(pages.add(vec![]).is_err());
    assert!(pages.add(ops(1024, 1)).is_err());
    for (i, count) in [(1, 1024), (2, 2)] {
        let Some(Call::RequestDetail(q)) = pages.call() else {
            panic!()
        };
        assert_eq!(
            q,
            RequestDetail {
                request_id: [3; 16],
                digest: [7; 32],
                fingerprint: [8; 32],
                section: 1,
                page: i
            }
        );
        pages.add(ops(1024 * i, count)).unwrap();
    }
    assert!(pages.call().is_none());
    assert!(pages.ids.iter().copied().eq((0..2050).map(op)));
    assert!(pages.add(ops(2050, 1)).is_err());
    assert!(Pages::new(receipt(2)).unwrap().finish(&cuts()).is_err());
}

#[test]
fn all_ids_even_duplicates_must_be_in_the_queued_version() {
    let mut proof = proof(3);
    assert!(proof.pending());
    let a = point(1);
    let b = point(2);
    assert!(proof.inclusion(&a, inclusion(&b, 3)).is_err());
    assert!(proof.inclusion(&a, inclusion(&a, 2)).is_err());
    let check = |proof: &Proof, p: &Point| {
        let Some(Call::ViewInclusion(q)) =
            proof.call(example().address, p, At::FrontierRef([4; 16]))
        else {
            panic!()
        };
        assert_eq!(q.ops, vec![op(0), op(1), op(2)]);
        assert_eq!(q.at, At::FrontierRef([4; 16]));
    };
    check(&proof, &a);
    let mut inc = inclusion(&a, 3);
    inc.answers[1].state = InclusionState::CommittedAfter;
    proof.inclusion(&a, inc).unwrap();
    assert!(proof.answer(&a, None).is_none());
    assert!(proof.call(example().address, &a, At::Tip).is_none());
    check(&proof, &b);
    proof.inclusion(&b, inclusion(&b, 3)).unwrap();
    assert!(proof.answer(&a, None).is_none());
    let a = proof.answer(&b, Some(Pos(4))).unwrap();
    assert_eq!(a.place, None);
    assert_eq!(
        a.names,
        vec![
            NameRun::new(name(op(2), 0), 3).unwrap(),
            NameRun::new(name(op(0), 0), 2).unwrap()
        ]
    );
    assert!(!proof.pending());
    assert!(proof.answer(&b, None).is_none());
    proof.restart(false);
    assert!(proof.call(example().address, &b, At::Tip).is_none());
    proof.restart(true);
    assert!(proof.answer(&b, None).is_none());
    check(&proof, &b);
    proof.inclusion(&b, inclusion(&b, 3)).unwrap();
    assert_eq!(proof.answer(&b, None), Some(a));
}

fn history(
    p: &Point,
    parts: &[(u64, &'static str)],
    more: Option<u8>,
) -> HistoryListResult<'static> {
    HistoryListResult {
        version: at(p),
        next: more.map(|v| Bytes(vec![v])),
        rows: parts
            .iter()
            .map(|&(n, text)| HistoryRow {
                op_id: op(n),
                branch: base().branch,
                author: ActorId([6; 32]),
                signer: example().key,
                grant: op(22),
                intent: base().intent,
                received_ms_local: None,
                parents: Frontier::root(),
                auth_deps: Frontier::root(),
                payload: HistoryPayload::Insert(InsertPayload {
                    pos: 1,
                    text: text.into(),
                }),
                more: more.is_some(),
            })
            .collect(),
    }
}

#[test]
fn split_splices_count_scalar_fragments_even_when_deleted_before_the_snapshot() {
    let mut proof = proof(5);
    let p = point(4);
    proof.inclusion(&p, inclusion(&p, 5)).unwrap();
    assert!(proof.answer(&p, None).is_none());
    let ask = |a: &Proof, page: Option<u8>| {
        let Some(Call::HistoryList(q)) = a.call(example().address, &p, At::FrontierRef([9; 16]))
        else {
            panic!()
        };
        assert_eq!(
            q.filter,
            Some(HistoryFilter {
                author: Some(ActorId([6; 32])),
                intent: Some(base().intent)
            })
        );
        assert_eq!(q.page, page.map(|n| Bytes(vec![n])));
        assert_eq!(q.at, At::FrontierRef([9; 16]));
    };
    ask(&proof, None);
    assert!(
        proof
            .history(&p, history(&point(8), &[(4, "b")], Some(81)))
            .is_err()
    );
    proof
        .history(&p, history(&p, &[(4, "b")], Some(1)))
        .unwrap();
    ask(&proof, Some(1));
    assert!(
        proof
            .history(&p, history(&p, &[(4, "c")], Some(1)))
            .is_err()
    );
    proof.restart(false);
    proof.inclusion(&p, inclusion(&p, 5)).unwrap();
    ask(&proof, None);
    proof
        .history(&p, history(&p, &[(7, "other edit"), (4, "b")], Some(2)))
        .unwrap();
    proof
        .history(
            &p,
            history(&p, &[(4, "c"), (3, "a"), (1, "🦀"), (0, "字")], None),
        )
        .unwrap();
    let runs = proof.answer(&p, None).unwrap().names;
    assert_eq!(
        runs.iter()
            .map(|r| (r.first(), r.len()))
            .collect::<Vec<_>>(),
        [
            (name(op(3), 0), 1),
            (name(op(4), 0), 2),
            (name(op(0), 0), 1),
            (name(op(1), 0), 1)
        ]
    );
}

#[test]
fn neither_a_guessed_split_nor_an_endless_search_can_answer() {
    let p = point(1);
    for parts in [
        vec![(1, "🦀")],
        vec![(0, "two")],
        vec![(0, "too"), (2, "a"), (3, "bc")],
        vec![(0, "字🦀"), (1, "wrong"), (2, "a"), (3, "bc")],
        vec![(0, "字🦀"), (2, "abc")],
    ] {
        let mut proof = proof(4);
        proof.inclusion(&p, inclusion(&p, 4)).unwrap();
        assert!(proof.history(&p, history(&p, &parts, None)).is_err());
        assert!(proof.answer(&p, None).is_none());
    }
    let mut proof = proof(5);
    let Kind::Edit(Edit::Split(s)) = &mut proof.kind else {
        panic!()
    };
    s.left = 0;
    assert!(
        proof
            .history(&p, history(&p, &[(3, "a")], Some(4)))
            .is_err()
    );
}

#[test]
fn only_the_undo_receipt_names_a_redo_and_its_commit_places_the_caret() {
    let undo = material(Command::UndoIntent {
        base: base(),
        target_author: ActorId([4; 32]),
        target_intent: IntentId([9; 16]),
    });
    assert!(Pages::new(receipt(2)).unwrap().finish(&undo).is_err());
    let mut proof = Pages::new(receipt(1)).unwrap().finish(&undo).unwrap();
    let mut p = point(2);
    assert_eq!(proof.undo(), Some((StepId(5), op(0))));
    proof.inclusion(&p, inclusion(&p, 1)).unwrap();
    assert_eq!(proof.answer(&p, Some(Pos(4))).unwrap().place, Some(Pos(4)));
    let redo = material(Command::RedoOps {
        base: base(),
        targets: [op(0)].into(),
    });
    let mut proof = Pages::new(receipt(1)).unwrap().finish(&redo).unwrap();
    assert_eq!(proof.undo(), None);
    p.heads = vec![op(5)];
    proof.inclusion(&p, inclusion(&p, 1)).unwrap();
    assert_eq!(proof.answer(&p, Some(Pos(4))).unwrap().place, None);
    let noop = material(Command::DocEdit {
        base: base(),
        doc: example().address.doc,
        merge: true,
        input: EditInput::Splices(vec![]),
    });
    let mut proof = Pages::new(receipt(0)).unwrap().finish(&noop).unwrap();
    assert!(proof.call(example().address, &p, At::Tip).is_none());
    assert_eq!(
        proof.answer(&p, None),
        Some(Answer {
            edit: EditId(4),
            names: vec![],
            place: None
        })
    );
}
