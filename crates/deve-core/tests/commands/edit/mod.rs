use super::*;
use deve_core::{DocumentPage, SnapshotPage, diff::DiffLimits};
use deve_model::request::{EditInput, RequestForm, Splice};

mod detail;
mod state;
mod text;
mod trial;

fn doc() -> DocId {
    NodeId(world().id("c0").0)
}
fn at(head: OpId, n: u64) -> CommandBase {
    CommandBase {
        base: [head].into(),
        ..base(n)
    }
}
fn list<'a>(splices: &[(u32, u32, &'a str)]) -> EditInput<'a> {
    EditInput::Splices(
        splices
            .iter()
            .map(|&(pos, len, text)| Splice { pos, len, text })
            .collect(),
    )
}
fn edit<'a>(head: OpId, merge: bool, splices: &[(u32, u32, &'a str)]) -> RequestV1<'a> {
    request(Command::DocEdit {
        doc: doc(),
        base: at(head, 500),
        merge,
        input: list(splices),
    })
}
fn whole(head: OpId, merge: bool, text: &str) -> RequestV1<'_> {
    request(Command::DocEdit {
        doc: doc(),
        base: at(head, 501),
        merge,
        input: EditInput::Whole(text),
    })
}
fn diff_engine(db: &Db, work: u64) -> Engine {
    Engine::with_diff_limits(
        db.open(),
        db.0.path(),
        0,
        Box::new(Signer("K")),
        Box::new(|| Some(1000)),
        DiffLimits::for_tests(100, work),
    )
    .unwrap()
}
fn read_at(e: &mut Engine, at: At) -> DocumentPage {
    let page = e
        .view_get(
            MAIN,
            &at,
            Scope::Document(doc()),
            None,
            std::num::NonZeroUsize::MAX,
        )
        .unwrap();
    assert!(page.next.is_none());
    let SnapshotPage::Document(d) = page.items else {
        panic!()
    };
    d
}
fn read(e: &mut Engine) -> DocumentPage {
    read_at(e, At::Tip)
}
fn ids(d: &DocumentPage) -> Vec<(OpId, u32)> {
    d.runs
        .iter()
        .flat_map(|r| (r.offset..r.offset + r.len).map(move |i| (r.op, i)))
        .collect()
}
fn op(e: &Engine, id: OpId) -> Op {
    e.test_reader().at_cut(|cut| cut.op(id)).unwrap().unwrap()
}
fn admit(e: &mut Engine, frame: &[u8]) -> OpId {
    assert_eq!(deliver(e, frame), Response::New(State::Admitted));
    id(frame)
}
fn ins(pos: u32, text: &str) -> Payload {
    Payload::Insert {
        pos,
        text: text.into(),
    }
}
fn del(pos: u32, len: u32) -> Payload {
    Payload::Delete { pos, len }
}
fn peer(head: OpId, n: u64, payload: Payload) -> Vec<u8> {
    let mut op = world().get("tX").op.clone();
    op.intent = IntentId::from_u64(n);
    op.parents = [head].into();
    op.payload = payload;
    signed(&op, "D1")
}
fn undo(intent: u64) -> Payload {
    Payload::Undo {
        target: IntentKey {
            author: actor("P"),
            intent: IntentId::from_u64(intent),
        },
    }
}
// Seed on K's grant so the first edit needs no additional witness.
fn seed_db(text: &str) -> (Db, OpId) {
    let mut t = world().get("t0").op.clone();
    t.signer = key("K");
    let g = id(&fixture("gH"));
    t.grant = Some(g);
    t.auth_deps = [world().id("c0"), g].into();
    t.payload = ins(0, text);
    let frame = signed(&t, "K");
    let head = id(&frame);
    (
        Db::new(&[fixture("g1"), fixture("c0"), fixture("gH"), frame]),
        head,
    )
}
fn setup(text: &str) -> (Db, Engine, OpId) {
    let (db, b) = seed_db(text);
    let e = diff_engine(&db, 10000);
    (db, e, b)
}
fn answer(e: &mut Engine, n: u8, r: &RequestV1<'_>) -> Receipt {
    let s = signatures();
    let result = receipt(run(e, req("K", n), r));
    assert_eq!(result.digest, r.digest());
    assert_eq!(signatures() - s, result.op_count as usize);
    persisted(e, &result);
    result
}
fn success(e: &mut Engine, n: u8, r: &RequestV1<'_>, count: u64) -> Receipt {
    let result = answer(e, n, r);
    assert_eq!(result.state, ReceiptState::Committed);
    assert_eq!(result.op_count, count);
    result
}
fn failure(e: &mut Engine, n: u8, r: &RequestV1<'_>, code: Code) -> Receipt {
    let result = answer(e, n, r);
    assert_eq!(
        result.state,
        ReceiptState::Rejected {
            code: code.name().into(),
            failing: None
        }
    );
    result
}
fn detail(r: &Receipt) -> Detail {
    codec::decode_detail(r.detail_tag, r.inline_detail.as_ref().unwrap()).unwrap()
}
fn method<'a>(r: &'a RequestV1<'a>) -> &'a Command<'a> {
    let RequestForm::Command(c) = &r.form else {
        unreachable!()
    };
    c.command()
}
fn next(e: &Engine, r: &RequestV1<'_>, receipt: &Receipt) -> Frontier {
    e.next_base(method(r), receipt.inline_ops.iter().map(|o| o.id))
        .unwrap()
        .unwrap()
}

#[test]
fn c6_c7_c8_bytes_and_e1_witness() {
    for (name, signer) in [("C6", "D4"), ("C7", "D2"), ("C8", "D2")] {
        let v = &vectors()["commands"][name];
        let db = Db::vector(v["store"].as_str().unwrap());
        let mut e = db.engine();
        e.test_set_signer(Box::new(Signer(signer)));
        let raw = unhex(v["request"].as_str().unwrap());
        let r = RequestV1::decode_command(&raw).unwrap();
        assert_eq!(r.encode(), raw);
        let got = receipt(run(&mut e, req(signer, 1), &r));
        assert_eq!(got.state, ReceiptState::Committed);
        let expected = v["built_ops"].as_array().unwrap();
        assert_eq!(got.op_count, expected.len() as u64);
        let mut e = db.reopen(e);
        persisted(&e, &got);
        for (actual, want) in got.inline_ops.iter().zip(expected) {
            assert!(actual.new);
            assert_eq!(
                actual.id,
                OpId(unhex_array(want["op_id"].as_str().unwrap()))
            );
            assert_eq!(
                encode(&op(&e, actual.id)),
                unhex(want["body"].as_str().unwrap())
            );
        }
        if name == "C6" {
            let built = op(&e, got.inline_ops[0].id);
            assert_eq!(built, world().get("e1").op);
            assert_eq!(built.auth_deps, [world().id("g7")].into());
            let mut redundant = built;
            redundant.auth_deps = [world().id("c0"), world().id("g7")].into();
            assert_eq!(redundant, world().get("e1b").op);
            admit(&mut e, &fixture("e1b"));
            assert_eq!(read(&mut e).text, "Xa");
        }
    }
}

#[test]
fn cx2_witness_covered_only_by_create() {
    let mut first = grant(980, 0, Frontier::root());
    let Payload::Grant(g) = &mut first.payload else {
        unreachable!()
    };
    g.grantee = key("D1");
    let frame = signed(&first, "R");
    let db = Db::new(std::slice::from_ref(&frame));
    let mut e = db.engine();
    e.test_set_signer(Box::new(Signer("D1")));
    let session = e.open_session(key("D1")).unwrap();
    assert_eq!(session.author(), Some(actor("P")));
    admit(&mut e, &fixture("g1"));
    admit(&mut e, &fixture("c0"));
    admit(&mut e, &signed(&revoke(id(&frame)), "R"));
    assert_eq!(e.open_session(key("D1")).unwrap().author(), None);
    let r = request(Command::DocEdit {
        doc: doc(),
        base: at(world().id("c0"), 7),
        merge: false,
        input: list(&[(0, 0, "ab")]),
    });
    let got = receipt(run_in(&mut e, &session, [9; 16], &r));
    assert_eq!(got.inline_ops[0].id, world().id("t0"));
    let want = &vectors()["construction_checks"]["CX2"]["built_ops"][0];
    assert_eq!(
        encode(&op(&e, world().id("t0"))),
        unhex(want["body"].as_str().unwrap())
    );
}

#[test]
fn stale_disjoint_edit() {
    let (db, mut e, b) = setup("abcd");
    let x = admit(&mut e, &peer(b, 11, ins(0, "X")));
    let y = success(&mut e, 1, &edit(b, false, &[(4, 0, "Y")]), 1).inline_ops[0].id;
    let mut e = db.reopen(e);
    let d = read(&mut e);
    assert_eq!(d.text, "XabcdY");
    assert_eq!(ids(&d), [(x, 0), (b, 0), (b, 1), (b, 2), (b, 3), (y, 0)]);
    assert_eq!(op(&e, y).parents, [b].into());
}

#[test]
fn stale_k1_delete() {
    let db = Db::host();
    let mut e = db.engine();
    let session = e.open_session(key("K")).unwrap();
    admit(&mut e, &fixture("g2"));
    admit(&mut e, &fixture("k1"));
    let t = world().id("t0");
    let mut m = world().get("tX").op.clone();
    m.auth_deps = [world().id("k1")].into();
    m.payload = ins(2, "M");
    let mid = admit(&mut e, &signed(&m, "D1"));
    let x = admit(&mut e, &peer(mid, 42, ins(3, "X")));
    let got = receipt(run_in(
        &mut e,
        &session,
        [1; 16],
        &edit(mid, false, &[(0, 1, "")]),
    ));
    assert_eq!(got.state, ReceiptState::Committed);
    assert_eq!(got.op_count, 1);
    let mut e = db.reopen(e);
    let delete = op(&e, got.inline_ops[0].id);
    assert_eq!(delete.parents, [mid].into());
    assert_eq!(delete.payload, del(0, 1));
    let before = read_at(&mut e, At::Frontier(delete.parents));
    assert_eq!(before.text, "abM");
    assert_eq!(ids(&before)[0], (t, 0));
    assert_eq!(ids(&read(&mut e)), [(t, 1), (mid, 0), (x, 0)]);
}

#[test]
fn g9_exact_parents_and_stale_closure() {
    let db = Db::vector("store_C6");
    let mut e = db.engine();
    e.test_set_signer(Box::new(Signer("D4")));
    let raw = unhex(vectors()["commands"]["C6"]["request"].as_str().unwrap());
    let first = RequestV1::decode_command(&raw).unwrap();
    let receipt1 = receipt(run(&mut e, req("D4", 1), &first));
    let version = next(&e, &first, &receipt1);
    let a = world().id("e1");
    assert_eq!(version, [a].into());
    let x = world().id("tX");
    let later = admit(&mut e, &peer(a, 900, ins(1, "!")));
    let mut e = db.reopen(e);
    e.test_set_signer(Box::new(Signer("D4")));
    assert_eq!(receipt(run(&mut e, req("D4", 1), &first)), receipt1);
    assert_eq!(read_at(&mut e, At::Frontier(version)).text, "Xa");
    let r = RequestV1::command(
        repo("R1"),
        actor("U1"),
        Command::DocEdit {
            doc: doc(),
            base: at(a, 100),
            merge: false,
            input: list(&[(0, 0, "🙂")]),
        },
    )
    .unwrap();
    e.test_set_chunk_bound(280);
    let s = signatures();
    let bad = receipt(run(&mut e, req("D4", 2), &r));
    rejected(
        &bad,
        Code::BaseNotRepresentable,
        Detail::BaseNotRepresentable {
            dag: Target::Doc(doc()),
            exact_parent_count: 2,
            required_bytes: 281,
            limit: 280,
        },
    );
    assert_eq!(s, signatures());
    e.test_set_chunk_bound(281);
    let ok = receipt(run(&mut e, req("D4", 3), &r));
    let mut e = db.reopen(e);
    persisted(&e, &bad);
    let z = ok.inline_ops[0].id;
    assert_eq!(op(&e, z).parents, [a, x].into());
    assert_eq!(
        ids(&read(&mut e)),
        [(z, 0), (x, 0), (world().id("t0"), 0), (later, 0)]
    );
}

#[test]
fn session_edits_returned_base() {
    let (db, mut e, b) = setup("ab");
    let (first, second) = (
        e.open_session(key("K")).unwrap(),
        e.open_session(key("K")).unwrap(),
    );
    let r = edit(b, false, &[(2, 0, "x")]);
    let a = receipt(run_in(&mut e, &first, [1; 16], &r));
    let f = next(&e, &r, &a);
    let follow = request(Command::DocEdit {
        doc: doc(),
        base: CommandBase {
            base: f,
            ..base(222)
        },
        merge: false,
        input: list(&[(3, 0, "y")]),
    });
    let y = receipt(run_in(&mut e, &second, [2; 16], &follow)).inline_ops[0].id;
    let mut e = db.reopen(e);
    assert_eq!(op(&e, y).parents, [a.inline_ops[0].id].into());
    assert_eq!(
        ids(&read(&mut e)),
        [(b, 0), (b, 1), (a.inline_ops[0].id, 0), (y, 0)]
    );
}
