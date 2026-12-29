//! Standalone v1 observations. No new operation type, storage format or mock admission.
#[path = "../../../../crates/deve-ledger/tests/common/allocations.rs"]
mod allocations;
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

#[test]
fn person_and_agent_same_intent_different_targets() {
    use deve_model::{ActorKind, AuthorEntry, Payload};
    let mut e = open("authors", true);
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
    receive(&mut e, &[frame], 1, false);
    e.set_agent_keys(|k| {
        (k == AGENT.public_key()).then(|| Box::new(AGENT) as Box<dyn DeviceSigner>)
    });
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
