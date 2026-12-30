//! V3 and D150. D1 is the person's host. K is a held Agent key with only
//! UNDO_OWN for controls on B. The two sessions share the same writer.
use super::*;

fn proposal() -> (Db, Engine) {
    let db = Db::new(&["g1", "g2", "c0", "t0", "k1"].map(fixture));
    let mut e = db.engine();
    e.test_set_signer(Box::new(Signer("D1")));
    e.set_agent_keys(|k| (k == key("K")).then(|| Box::new(Signer("K")) as Box<dyn DeviceSigner>));
    assert_eq!(
        e.open_session(key("D1")).unwrap().author(),
        Some(actor("P"))
    );
    assert_eq!(e.open_session(key("K")).unwrap().author(), Some(actor("A")));
    (db, e)
}

fn on(n: u64, heads: impl Into<Frontier>) -> CommandBase {
    CommandBase {
        branch: B,
        ..at(n, heads)
    }
}

fn apply_person(e: &mut Engine, n: u8, r: &RequestV1<'_>) -> Receipt {
    let made = apply_as(e, req("D1", n), r, &[(Target::Doc(doc()), true)]);
    let op = op(e, one(&made));
    assert_eq!(
        (op.signer, op.author, op.grant),
        (key("D1"), actor("P"), Some(world().id("g1")))
    );
    made
}

#[test]
fn same_intent_and_text_do_not_merge_the_two_authors() {
    let (db, mut e) = proposal();
    let k = world().id("k1");
    let edit = request(Command::DocEdit {
        doc: doc(),
        base: on(12, [k]),
        merge: false,
        input: EditInput::Splices(vec![Splice {
            pos: 0,
            len: 0,
            text: "z",
        }]),
    });
    let p = one(&receipt(run(&mut e, req("D1", 1), &edit)));
    assert_eq!(op(&e, p).intent, op(&e, k).intent);
    let before = read(&mut e, B, doc()).1;
    assert_eq!(before.text, "zzab");
    let undo = apply_person(&mut e, 2, &undo_by(on(40, [p]), actor("A"), 12));
    let u = one(&undo);
    assert_eq!(
        op(&e, u).payload,
        Payload::Undo {
            target: IntentKey {
                author: actor("A"),
                intent: op(&e, k).intent
            }
        }
    );
    let left = read(&mut e, B, doc()).1;
    assert_eq!(left.text, "zab");
    assert_eq!((left.runs[0].op, left.runs[0].author), (p, actor("P")));
    let redo = apply_person(&mut e, 3, &redo(on(41, [u]), [u]));
    let mut e = db.reopen(e);
    persisted(&e, &undo);
    persisted(&e, &redo);
    assert_eq!(read(&mut e, B, doc()).1, before);
    assert_eq!(read_at(&mut e, B, doc(), &At::Frontier([u].into())).1, left);
    assert_eq!(text(&mut e).text, "ab");
}

#[test]
fn an_agent_cannot_mix_a_persons_undo_into_its_own_redo() {
    let (db, mut e) = proposal();
    let k = world().id("k1");
    let a = actor("A");
    let own = |cmd| RequestV1::command(repo("R1"), a, cmd).unwrap();
    let flags = [(Target::Doc(doc()), false)];

    // Both undos start at k1. The second control is admitted even though
    // it has no further visible effect at the tip.
    let human = apply_person(&mut e, 1, &undo_by(on(27, [k]), a, 12));
    let agent = apply(
        &mut e,
        1,
        &own(Command::UndoIntent {
            base: on(25, [k]),
            target_author: a,
            target_intent: support::intent("a1"),
        }),
        &flags,
    );
    let (u, ua) = (one(&human), one(&agent));
    exact(&e, u, world().get("u").op.clone());
    exact(&e, ua, world().get("uA").op.clone());
    assert_eq!(read(&mut e, B, doc()).1.text, "ab");

    let mixed = |base| {
        own(Command::RedoOps {
            base,
            targets: [u, ua].into(),
        })
    };
    let before = e.test_command_reads().previews;
    let missing = reject(
        &mut e,
        2,
        &mixed(on(42, [u])),
        Code::InvalidRevert,
        Detail::None,
    );
    let full = on(42, [u, ua]);
    let denied = reject(
        &mut e,
        3,
        &mixed(full.clone()),
        Code::SigningRefusedNoGrant,
        priority::no_grant(),
    );
    let alone = reject(
        &mut e,
        5,
        &own(Command::RedoOps {
            base: full.clone(),
            targets: [u].into(),
        }),
        Code::SigningRefusedNoGrant,
        priority::no_grant(),
    );
    assert_eq!(e.test_command_reads().previews, before);

    let release = own(Command::RedoOps {
        base: full,
        targets: [ua].into(),
    });
    let released = apply(&mut e, 4, &release, &flags);
    let r = one(&released);
    assert_eq!(op(&e, r).payload, Payload::Revert { targets: vec![ua] });
    assert_eq!(read(&mut e, B, doc()).1.text, "ab");
    let restored = apply_person(&mut e, 2, &redo(on(43, [r]), [u]));
    let mut e = db.reopen(e);
    for receipt in [
        &human, &agent, &missing, &denied, &alone, &released, &restored,
    ] {
        persisted(&e, receipt);
    }
    let page = read(&mut e, B, doc()).1;
    assert_eq!(page.text, "zab");
    assert_eq!((page.runs[0].op, page.runs[0].author), (k, a));
    assert_eq!(text(&mut e).text, "ab");
}
