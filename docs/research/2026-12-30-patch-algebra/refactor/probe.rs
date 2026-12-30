//! Standalone v1 observations. No new operation type, storage format or mock admission.
#[path = "../../../../crates/deve-ledger/tests/common/allocations.rs"]
mod allocations;
mod command;
mod cost;
mod fixture;
mod projection;
mod screen;
mod space;
mod transfer;

use deve_core::{At, DeviceSigner, Scope, SnapshotPage};
use deve_ledger::{encode_frame, op_id, sign_op};
use deve_model::{
    ActorId, Frontier, IntentId, OpId,
    request::{Command, CommandBase, EditInput, Splice},
};
use fixture::*;
use std::{fs, num::NonZeroUsize};

fn grant_agent(e: &mut deve_core::Engine) -> ActorId {
    use deve_model::{ActorKind, AuthorEntry, Payload};
    let agent = ActorId([b'A'; 32]);
    let mut grant = deve_ledger::decode_body(&fs::read("gH.body").unwrap())
        .unwrap()
        .op;
    grant.intent = IntentId::from_u64(400);
    let Payload::Grant(g) = &mut grant.payload else {
        panic!()
    };
    g.grantee = AGENT.public_key();
    g.authors = vec![AuthorEntry {
        actor: agent,
        kind: ActorKind::Agent,
        label: "A".into(),
    }];
    let body = deve_ledger::encode(&grant);
    let frame = encode_frame(&body, &sign_op(&[1; 32], &body));
    receive(e, &[frame], 1, false);
    e.set_agent_keys(|k| {
        (k == AGENT.public_key()).then(|| Box::new(AGENT) as Box<dyn DeviceSigner>)
    });
    agent
}

#[test]
fn person_and_agent_same_intent_different_targets() {
    let mut e = open("authors", true);
    let agent = grant_agent(&mut e);
    let d = new_document(&mut e);
    let p = edit(&mut e, 2, d, base(101, [OpId(d.0)]), "定理成立");
    let insert = |head, pos, text| Command::DocEdit {
        doc: d,
        merge: false,
        base: base(102, [head]),
        input: EditInput::Splices(vec![Splice { pos, len: 0, text }]),
    };
    let a = submit_as(&mut e, 3, AGENT, agent, insert(p, 2, "仍")).inline_ops[0].id;
    let h = submit(&mut e, 4, insert(a, 5, "，证明见附录")).inline_ops[0].id;
    let before = "定理仍成立，证明见附录";
    assert_eq!(view(&mut e, d, MAIN, At::Tip).1, before);
    let u = submit(&mut e, 5, undo(base(103, [h]), 102)).inline_ops[0].id;
    assert_eq!(view(&mut e, d, MAIN, At::Tip).1, "定理仍成立");
    let r = submit(&mut e, 6, redo(base(104, [u]), &[u])).inline_ops[0].id;
    assert_eq!(view(&mut e, d, MAIN, At::Tip).1, before);
    let selected = Command::UndoIntent {
        base: base(105, [r]),
        target_author: agent,
        target_intent: IntentId::from_u64(102),
    };
    let v = submit(&mut e, 7, selected).inline_ops[0].id;
    e = reopen(e, "authors");
    assert_eq!(view(&mut e, d, MAIN, At::Tip).1, "定理成立，证明见附录");
    submit(&mut e, 8, redo(base(106, [v]), &[v]));
    e = reopen(e, "authors");
    assert_eq!(view(&mut e, d, MAIN, At::Tip).1, before);
    let page = e
        .view_get(MAIN, &At::Tip, Scope::Document(d), None, NonZeroUsize::MAX)
        .unwrap();
    let SnapshotPage::Document(text) = page.items else {
        panic!()
    };
    assert_eq!(
        text.runs
            .iter()
            .filter(|run| run.author == agent)
            .map(|run| run.op)
            .collect::<Vec<_>>(),
        [a]
    );
    e.close().unwrap();
}

#[test]
fn lost_reply_same_request_vs_new_undo() {
    for retry in [true, false] {
        let name = format!("lost-{retry}");
        let mut e = open(&name, true);
        let (d, p) = create(&mut e, 101);
        let first = submit(&mut e, 3, undo(base(110, [p]), 101));
        e = reopen(e, &name);
        let second = if retry {
            let receipt = submit(&mut e, 3, undo(base(110, [p]), 101));
            assert_eq!(receipt, first);
            receipt
        } else {
            submit(&mut e, 4, undo(base(111, [first.inline_ops[0].id]), 101))
        };
        let u = second.inline_ops[0].id;
        assert_eq!(u == first.inline_ops[0].id, retry);
        submit(&mut e, 5, redo(base(112, [u]), &[u]));
        e = reopen(e, &name);
        assert_eq!(view(&mut e, d, MAIN, At::Tip), state(true, retry));
        e.close().unwrap();
    }
}

#[test]
fn same_projection_on_read_resume_and_undo() {
    use deve_model::Target;
    let mut e = open("projection", true);
    let (d, p) = create(&mut e, 101);
    let m = edit(&mut e, 3, d, base(102, [p]), "甲");
    let rd = e.test_reader();
    let groups = [
        (Target::Doc(d), PROPOSAL),
        (Target::Doc(d), MAIN),
        (Target::Doc(d), PROPOSAL),
    ];
    let mut stream = rd.delivery_tip_heads(&groups).unwrap();
    assert_eq!(stream.heads(), vec![Frontier::from([m]); 3]);
    let mut s = rd.at_cut(|c| c.op(m)).unwrap().unwrap();
    s.branch = PROPOSAL;
    s.intent = IntentId::from_u64(103);
    s.auth_deps = [m].into();
    assert_eq!(s.parents, [p].into());
    let body = deve_ledger::encode(&s);
    let q = op_id(&body);
    receive(
        &mut e,
        &[encode_frame(&body, &sign_op(&[3; 32], &body))],
        1,
        false,
    );
    let check = |stream: &mut deve_ledger::store::DeliveryHeads, expected: Frontier| {
        rd.advance_delivery(stream).unwrap().unwrap().unwrap();
        let fresh = rd
            .delivery_heads(stream.position(), &groups)
            .unwrap()
            .unwrap();
        assert_eq!(fresh.heads(), stream.heads());
        assert_eq!(
            fresh.heads(),
            &[expected.clone(), [m].into(), expected.clone()]
        );
        assert_eq!(
            rd.at_cut(|c| c.heads(Target::Doc(d), PROPOSAL)).unwrap(),
            expected
        );
    };
    assert_eq!(rd.at_cut(|c| c.covers_l(q, m)).unwrap(), Some(true));
    assert_eq!(rd.at_cut(|c| c.covers_r(q, m)).unwrap(), Some(false));
    check(&mut stream, [m, q].into());
    assert_eq!(view(&mut e, d, PROPOSAL, At::Tip).1, "甲甲仍");
    let b = CommandBase {
        branch: PROPOSAL,
        ..base(104, [q])
    };
    let u = submit(&mut e, 4, undo(b, 102)).inline_ops[0].id;
    assert_eq!(
        rd.at_cut(|c| c.op(u)).unwrap().unwrap().parents,
        [m, q].into()
    );
    check(&mut stream, [u].into());
    drop(rd);
    e = reopen(e, "projection");
    assert_eq!(view(&mut e, d, PROPOSAL, At::Tip).1, "甲仍");
    assert_eq!(
        view(&mut e, d, PROPOSAL, At::Frontier([q].into())).1,
        "甲甲仍"
    );
    e.close().unwrap();
}

#[test]
fn proposal_tip_keeps_following_main() {
    let mut e = open("branch", true);
    let (d, p) = create(&mut e, 101);
    let b = CommandBase {
        branch: PROPOSAL,
        ..base(102, [p])
    };
    let u = submit(&mut e, 3, undo(b, 101)).inline_ops[0].id;
    assert_eq!(view(&mut e, d, PROPOSAL, At::Tip), state(true, false));
    edit(&mut e, 4, d, base(103, [p]), "甲");
    e = reopen(e, "branch");
    assert_eq!(
        view(&mut e, d, PROPOSAL, At::Frontier([u].into())),
        state(true, false)
    );
    assert_eq!(view(&mut e, d, PROPOSAL, At::Tip), (true, "甲".into()));
    assert_eq!(view(&mut e, d, MAIN, At::Tip), (true, "甲仍".into()));
    e.close().unwrap();
}

#[test]
fn agent_undo_through_sibling_evidence_preserves_delete_and_move() {
    use deve_model::{BranchId, NodeId, NodeKind, NodeRef, Op, Payload, Target, TreeMove};
    let name = "mixed";
    let mut e = open(name, true);
    let agent = grant_agent(&mut e);
    let (doc, p) = create(&mut e, 101);
    let d = OpId(doc.0);
    let target = Target::Doc(doc);
    let insert = Command::DocEdit {
        doc,
        base: base(102, [p]),
        merge: false,
        input: EditInput::Splices(vec![Splice {
            pos: 0,
            len: 0,
            text: "甲",
        }]),
    };
    let m = submit_as(&mut e, 3, AGENT, agent, insert).inline_ops[0].id;
    let rd = e.test_reader();
    let get = |id| rd.at_cut(|c| c.op(id)).unwrap().unwrap();
    let seed = get(p);
    // q --auth--> sibling --parent--> m. The sibling stays invisible on B.
    let sibling = insertion(
        &seed,
        BranchId([b'S'; 16]),
        103,
        '外',
        [m].into(),
        Frontier::root(),
    );
    let delete = original(&Op {
        branch: PROPOSAL,
        intent: IntentId::from_u64(104),
        parents: [p].into(),
        auth_deps: [id(&sibling)].into(),
        payload: Payload::Delete { pos: 0, len: 1 },
        ..seed
    });
    let q = id(&delete);
    let tree = get(d);
    let folder = original(&Op {
        intent: IntentId::from_u64(105),
        parents: [d].into(),
        auth_deps: Frontier::root(),
        payload: Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Dir),
            new_parent: NodeId::ROOT,
            name: "folder".into(),
        }),
        ..tree.clone()
    });
    let f = id(&folder);
    let rename = original(&Op {
        branch: PROPOSAL,
        intent: IntentId::from_u64(106),
        parents: [d].into(),
        auth_deps: [q, f].into(),
        payload: Payload::Move(TreeMove {
            child: NodeRef::Existing(doc),
            new_parent: NodeId::ROOT,
            name: "renamed".into(),
        }),
        ..tree
    });
    let t = id(&rename);
    let groups = [
        (Target::Tree, PROPOSAL),
        (target, PROPOSAL),
        (Target::Tree, MAIN),
        (target, MAIN),
    ];
    let mut live = rd.delivery_tip_heads(&groups).unwrap();
    receive(&mut e, &[sibling, delete, folder, rename], 4, false);
    let step = rd.advance_delivery(&mut live).unwrap().unwrap().unwrap();
    let fresh = rd.delivery_heads(step.position, &groups).unwrap().unwrap();
    assert_eq!(live.heads(), fresh.heads());
    assert_eq!(
        fresh.heads(),
        &[[f, t].into(), [m, q].into(), [f].into(), [m].into()]
    );
    for (dag, own, other) in [(Target::Tree, t, f), (target, q, m)] {
        let expected = Frontier::from([other, own]);
        assert_eq!(rd.at_cut(|c| c.covers_l(own, other)).unwrap(), Some(true));
        assert_eq!(rd.at_cut(|c| c.covers_r(own, other)).unwrap(), Some(false));
        assert_eq!(rd.at_cut(|c| c.heads(dag, PROPOSAL)).unwrap(), expected);
        assert_eq!(command::heads(&mut e, dag, PROPOSAL, 1).unwrap(), expected);
        for adapter in screen::ADAPTERS {
            assert_eq!(
                adapter.read(&rd, &[own].into(), &[other].into()).unwrap(),
                expected
            );
        }
    }
    let check = |e: &mut deve_core::Engine, visible: bool| {
        assert_eq!(view(e, doc, MAIN, At::Tip).1, "甲仍");
        let SnapshotPage::Tree(nodes) = e
            .view_get(PROPOSAL, &At::Tip, Scope::Tree, None, NonZeroUsize::MAX)
            .unwrap()
            .items
        else {
            panic!()
        };
        assert!(
            nodes
                .iter()
                .any(|node| node.id == doc && node.name == "renamed")
        );
        assert!(
            nodes
                .iter()
                .any(|node| node.id == NodeId(f.0) && node.name == "folder")
        );
        let SnapshotPage::Document(page) = e
            .view_get(
                PROPOSAL,
                &At::Tip,
                Scope::Document(doc),
                None,
                NonZeroUsize::MAX,
            )
            .unwrap()
            .items
        else {
            panic!()
        };
        assert_eq!(page.text, if visible { "甲" } else { "" });
        assert_eq!(page.runs.len(), usize::from(visible));
        if visible {
            assert_eq!((page.runs[0].op, page.runs[0].author), (m, agent));
        }
    };
    check(&mut e, true);
    let at = |n, head| CommandBase {
        branch: PROPOSAL,
        ..base(n, [head])
    };
    let applied = submit(
        &mut e,
        4,
        Command::UndoIntent {
            base: at(107, t),
            target_author: agent,
            target_intent: IntentId::from_u64(102),
        },
    );
    assert_eq!(applied.op_count, 1);
    let u = applied.inline_ops[0].id;
    assert_eq!(get(u).parents, Frontier::from([q, m]));
    drop(rd);
    let mut e = reopen(e, name);
    check(&mut e, false);
    submit(&mut e, 5, redo(at(108, u), &[u]));
    let mut e = reopen(e, name);
    check(&mut e, true);
    e.close().unwrap();
}

#[path = "../reduction/signed.rs"]
mod cancellation;

#[path = "../continuation/signed.rs"]
mod continuation;
