//! Pinned-v1 observations. No changes to the product or the approval model.
use crate::fixture::*;
use deve_core::{At, Engine, Scope, SnapshotPage};
use deve_model::{
    DocId, Frontier, IntentId, NodeId, NodeKind, NodeRef, Op, OpId, Payload, TreeMove,
    request::Command,
};
use std::num::NonZeroUsize;

pub(super) fn read(e: &Engine, id: OpId) -> Op {
    e.test_reader().at_cut(|c| c.op(id)).unwrap().unwrap()
}

pub(super) fn page(e: &mut Engine, d: DocId, at: At, expected: &str, source: OpId) {
    let result = e
        .view_get(MAIN, &at, Scope::Document(d), None, NonZeroUsize::MAX)
        .unwrap();
    assert!(result.next.is_none());
    let SnapshotPage::Document(doc) = result.items else {
        panic!()
    };
    assert_eq!(doc.text, expected);
    assert_eq!(doc.runs.is_empty(), expected.is_empty());
    assert!(doc.runs.iter().all(|r| r.op == source));
}

#[test]
fn a_common_narrow_undo_separates_two_full_tip_histories() {
    use deve_model::IntentKey;
    let mut common = None;
    for (pos, survivor) in [(0, "乙"), (1, "仍")] {
        for early in [false, true] {
            let name = format!("narrow-{pos}-{early}");
            let mut e = open(&name, true);
            let d = new_document(&mut e);
            let i = edit(&mut e, 2, d, base(101, [OpId(d.0)]), "仍乙");
            let seed = read(&e, i);
            let delete = |pos, len| {
                original(&Op {
                    intent: IntentId::from_u64(102),
                    parents: [i].into(),
                    payload: Payload::Delete { pos, len },
                    ..seed.clone()
                })
            };
            let wide = delete(0, 2);
            let narrow = delete(pos, 1);
            let a = id(&wide);
            let b = id(&narrow);
            let u = original(&Op {
                intent: IntentId::from_u64(103),
                parents: [a].into(),
                payload: Payload::Undo {
                    target: IntentKey {
                        author: seed.author,
                        intent: IntentId::from_u64(102),
                    },
                },
                ..seed
            });
            assert_eq!(common.get_or_insert_with(|| u.clone()), &u);
            receive(&mut e, &[wide], 1, false);
            if early {
                receive(&mut e, std::slice::from_ref(&u), 1, false);
                page(&mut e, d, At::Tip, "仍乙", i);
                receive(&mut e, &[narrow], 1, false);
            } else {
                receive(&mut e, &[narrow], 1, false);
                page(&mut e, d, At::Tip, "", i);
                let all = submit(&mut e, 3, undo(base(104, [a, b]), 102)).inline_ops[0].id;
                page(&mut e, d, At::Tip, "仍乙", i);
                submit(&mut e, 4, redo(base(105, [all]), &[all]));
                page(&mut e, d, At::Tip, "", i);
                receive(&mut e, std::slice::from_ref(&u), 1, false);
            }
            let mut e = reopen(e, &name);
            receive(&mut e, std::slice::from_ref(&u), 1, true);
            page(&mut e, d, At::Tip, survivor, i);
            page(&mut e, d, At::Frontier([id(&u)].into()), "仍乙", i);
            page(&mut e, d, At::Frontier([a, b].into()), "", i);
            page(&mut e, d, At::Frontier([b, id(&u)].into()), survivor, i);
            e.close().unwrap();
        }
    }
}

pub(super) fn parents(e: &mut Engine, at: At, a: NodeId, b: NodeId, flip: bool) {
    let tree = e
        .view_get(MAIN, &at, Scope::Tree, None, NonZeroUsize::MAX)
        .unwrap();
    assert!(tree.next.is_none());
    let SnapshotPage::Tree(nodes) = tree.items else {
        panic!()
    };
    let parent = |x| nodes.iter().find(|n| n.id == x).unwrap().parent;
    let want = if flip {
        (NodeId::ROOT, a)
    } else {
        (b, NodeId::ROOT)
    };
    assert_eq!((parent(a), parent(b)), want);
}

pub(super) fn pair(name: &str) -> (Engine, [NodeId; 4], [OpId; 3]) {
    let mut e = open(name, true);
    let (d, p) = create(&mut e, 101);
    let second = Command::DocCreate {
        base: base(110, [OpId(d.0)]),
        parent: NodeId::ROOT,
        name: "second",
    };
    let new = submit(&mut e, 3, second).inline_ops[0].id;
    let other = NodeId(new.0);
    let q = edit(&mut e, 4, other, base(101, [new]), "乙");
    let seed = read(&e, new);
    let movement = |n, child, new_parent, label: &str, parent: OpId| {
        original(&Op {
            intent: IntentId::from_u64(n),
            parents: [parent].into(),
            auth_deps: Frontier::root(),
            payload: Payload::Move(TreeMove {
                child,
                new_parent,
                name: label.into(),
            }),
            ..seed.clone()
        })
    };
    let left = movement(111, NodeRef::New(NodeKind::Dir), NodeId::ROOT, "a", new);
    let right = movement(
        112,
        NodeRef::New(NodeKind::Dir),
        NodeId::ROOT,
        "b",
        id(&left),
    );
    let a = NodeId(id(&left).0);
    let b = NodeId(id(&right).0);
    let first = movement(101, NodeRef::Existing(a), b, "a", id(&right));
    let second = movement(113, NodeRef::Existing(b), a, "b", id(&first));
    let last = id(&second);
    receive(&mut e, &[left, right, first, second], 4, false);
    parents(&mut e, At::Tip, a, b, false);
    (e, [d, other, a, b], [p, q, last])
}

#[test]
fn two_documents_and_a_previously_skipped_move_need_one_cut() {
    use deve_model::Target;
    let name = "two-documents";
    let (mut e, [d, other, a, b], [p, q, last]) = pair(name);
    let u = submit(&mut e, 5, undo(base(114, [p, q, last]), 101));
    assert_eq!(u.op_count, 3);
    let slot = |target| {
        u.inline_ops
            .iter()
            .map(|s| s.id)
            .find(|&x| read(&e, x).target == target)
            .unwrap()
    };
    let ids = [
        slot(Target::Doc(d)),
        slot(Target::Doc(other)),
        slot(Target::Tree),
    ];
    let mut e = reopen(e, name);
    for subset in 0..8 {
        let mut cut = [p, q, last];
        for j in 0..3 {
            if subset & (1 << j) != 0 {
                cut[j] = ids[j];
            }
        }
        let at = || At::Frontier(cut.into());
        page(&mut e, d, at(), if subset & 1 == 0 { "仍" } else { "" }, p);
        page(
            &mut e,
            other,
            at(),
            if subset & 2 == 0 { "乙" } else { "" },
            q,
        );
        parents(&mut e, at(), a, b, subset & 4 != 0);
    }
    let r = submit(&mut e, 6, redo(base(115, ids), &ids));
    assert_eq!(r.op_count, 3);
    let mut e = reopen(e, name);
    page(&mut e, d, At::Tip, "仍", p);
    page(&mut e, other, At::Tip, "乙", q);
    parents(&mut e, At::Tip, a, b, false);
    e.close().unwrap();
}
