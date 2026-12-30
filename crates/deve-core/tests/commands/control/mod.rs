//! Local histories use the public commands. Signed frames supply peer-only edges.
mod agent;
mod branches;
mod multi;
mod priority;
mod trial;
mod vectors;

use super::*;
use codec::{BaseConflict, Conflict, Position, SigningReason, TreePositions};
use deve_core::{DocumentPage, SnapshotPage, TextRun};
use request::{EditInput, Splice};
use std::num::NonZeroUsize;

const B: BranchId = BranchId([b'B'; 16]);
fn doc() -> DocId {
    NodeId(world().id("c0").0)
}
fn at(n: u64, heads: impl Into<Frontier>) -> CommandBase {
    CommandBase {
        base: heads.into(),
        ..base(n)
    }
}
fn undo(b: CommandBase, target: u64) -> RequestV1<'static> {
    undo_by(b, actor("P"), target)
}
fn undo_by(base: CommandBase, target_author: ActorId, target: u64) -> RequestV1<'static> {
    request(Command::UndoIntent {
        base,
        target_author,
        target_intent: IntentId::from_u64(target),
    })
}
fn redo(base: CommandBase, targets: impl IntoIterator<Item = OpId>) -> RequestV1<'static> {
    request(Command::RedoOps {
        base,
        targets: targets.into_iter().collect(),
    })
}
fn ids(r: &Receipt) -> Vec<OpId> {
    r.inline_ops.iter().map(|o| o.id).collect()
}
fn apply(e: &mut Engine, n: u8, r: &RequestV1<'_>, flags: &[(Target, bool)]) -> Receipt {
    apply_as(e, req("K", n), r, flags)
}
fn apply_as(
    e: &mut Engine,
    key: RequestKey,
    r: &RequestV1<'_>,
    flags: &[(Target, bool)],
) -> Receipt {
    let before = signatures();
    let got = receipt(run(e, key, r));
    assert_eq!(got.key, key);
    assert_eq!(got.state, ReceiptState::Committed);
    assert_eq!(got.digest, r.digest());
    assert_eq!(got.op_count as usize, flags.len());
    assert_eq!(signatures() - before, flags.len());
    check_detail(&got, Detail::VisibleChanged(flags.to_vec()));
    for (o, &(target, _)) in got.inline_ops.iter().zip(flags) {
        assert_eq!(op(e, o.id).target, target);
    }
    persisted(e, &got);
    got
}
fn reject(e: &mut Engine, n: u8, r: &RequestV1<'_>, code: Code, detail: Detail) -> Receipt {
    let before = signatures();
    let got = receipt(run(e, req("K", n), r));
    assert_eq!(signatures(), before);
    rejected(&got, code, detail);
    persisted(e, &got);
    got
}
fn write(
    e: &mut Engine,
    n: u8,
    doc: DocId,
    base: CommandBase,
    pos: u32,
    len: u32,
    text: &str,
) -> OpId {
    let cmd = Command::DocEdit {
        doc,
        base,
        merge: false,
        input: EditInput::Splices(vec![Splice { pos, len, text }]),
    };
    committed(e, n, &request(cmd)).inline_ops[0].id
}
fn make(e: &mut Engine, n: u8, base: CommandBase, parent: NodeId, name: &str) -> DocId {
    let r = request(Command::DocCreate { base, parent, name });
    NodeId(committed(e, n, &r).inline_ops[0].id.0)
}
fn trash(e: &mut Engine, n: u8, node: NodeId, base: CommandBase) -> OpId {
    committed(e, n, &request(Command::TreeDelete { node, base })).inline_ops[0].id
}
fn read(e: &mut Engine, branch: BranchId, doc: DocId) -> (Frontier, DocumentPage) {
    read_at(e, branch, doc, &At::Tip)
}
fn read_at(e: &mut Engine, branch: BranchId, doc: DocId, at: &At) -> (Frontier, DocumentPage) {
    let page = e
        .view_get(branch, at, Scope::Document(doc), None, NonZeroUsize::MAX)
        .unwrap();
    assert!(page.next.is_none());
    let SnapshotPage::Document(d) = page.items else {
        panic!()
    };
    (page.version, d)
}
fn tree(e: &mut Engine, branch: BranchId) -> (Frontier, Vec<deve_core::Node>) {
    let page = e
        .view_get(branch, &At::Tip, Scope::Tree, None, NonZeroUsize::MAX)
        .unwrap();
    assert!(page.next.is_none());
    let SnapshotPage::Tree(nodes) = page.items else {
        panic!()
    };
    (page.version, nodes)
}
fn pos(parent: NodeId, name: &str) -> Option<Position> {
    Some(Position {
        parent,
        name: name.into(),
    })
}
fn control_op(n: u64, parents: Frontier, payload: Payload) -> Op {
    Op {
        rules: deve_ledger::RULES_V1,
        repo: repo("R1"),
        author: actor("P"),
        signer: key("K"),
        grant: Some(id(&fixture("gH"))),
        target: Target::Doc(doc()),
        branch: MAIN,
        parents,
        auth_deps: Frontier::root(),
        intent: IntentId::from_u64(n),
        payload,
    }
}
fn undo_payload(n: u64) -> Payload {
    Payload::Undo {
        target: IntentKey {
            author: actor("P"),
            intent: IntentId::from_u64(n),
        },
    }
}
fn exact(e: &Engine, actual: OpId, want: Op) {
    assert_eq!(op(e, actual), want);
    assert_eq!(actual, op_id(&encode(&want)));
}
fn one(r: &Receipt) -> OpId {
    assert_eq!(r.op_count, 1);
    assert!(r.inline_ops[0].new);
    r.inline_ops[0].id
}
fn text(e: &mut Engine) -> DocumentPage {
    read(e, MAIN, doc()).1
}

#[test]
fn un1_and_rd1() {
    let db = Db::host();
    let mut e = db.engine();
    let raw = vector_request("RD1");
    let r = RequestV1::decode_command(&raw).unwrap();
    assert!(
        vectors()["commands"]["RD1"]["expected"]
            .as_str()
            .unwrap()
            .contains("rejected, recorded: InvalidRevert")
    );
    let no = reject(&mut e, 1, &r, Code::InvalidRevert, Detail::None);
    let raw = vector_request("UN1");
    let r = RequestV1::decode_command(&raw).unwrap();
    let got = apply(&mut e, 2, &r, &[(Target::Doc(doc()), true)]);
    let mut e = db.reopen(e);
    persisted(&e, &no);
    persisted(&e, &got);
    let expected = &vectors()["commands"]["UN1"]["built_ops"][0];
    assert_eq!(
        one(&got),
        OpId(unhex_array(expected["op_id"].as_str().unwrap()))
    );
    assert_eq!(
        encode(&op(&e, one(&got))),
        unhex(expected["body"].as_str().unwrap())
    );
    assert_eq!(text(&mut e).text, "");
}

#[test]
fn cx4_and_cx5() {
    for (case, signer, author, frames, on, head, n, target) in [
        ("CX4", "D1", "P", vec!["g1", "c0", "t0"], MAIN, "t0", 24, 7),
        (
            "CX5",
            "K",
            "A",
            vec!["g1", "g2", "c0", "t0", "k1"],
            B,
            "k1",
            25,
            12,
        ),
    ] {
        // The first session is P's before the fixtures come (D69).
        let mut bootstrap = grant(980, 0, Frontier::root());
        let Payload::Grant(g) = &mut bootstrap.payload else {
            panic!()
        };
        g.grantee = key("D1");
        let frame = signed(&bootstrap, "R");
        let db = Db::new(std::slice::from_ref(&frame));
        let mut e = db.engine();
        e.test_set_signer(Box::new(Signer(signer)));
        let initial = e.open_session(key(signer)).unwrap();
        for f in frames {
            admit(&mut e, &fixture(f));
        }
        admit(&mut e, &signed(&revoke(id(&frame)), "R"));
        let session = if case == "CX4" {
            initial
        } else {
            e.open_session(key(signer)).unwrap()
        };
        let cmd = Command::UndoIntent {
            base: CommandBase {
                branch: on,
                ..at(n, [world().id(head)])
            },
            target_author: actor(author),
            target_intent: IntentId::from_u64(target),
        };
        let r = RequestV1::command(repo("R1"), actor(author), cmd).unwrap();
        let got = receipt(run_in(&mut e, &session, [1; 16], &r));
        assert_eq!(got.state, ReceiptState::Committed);
        let v = &vectors()["construction_checks"][case];
        let expected = &v["built_ops"][0];
        assert_eq!(
            one(&got),
            OpId(unhex_array(expected["op_id"].as_str().unwrap()))
        );
        assert_eq!(
            encode(&op(&e, one(&got))),
            unhex(expected["body"].as_str().unwrap())
        );
        exact(
            &e,
            one(&got),
            world().get(v["equals"].as_str().unwrap()).op.clone(),
        );
    }
}
