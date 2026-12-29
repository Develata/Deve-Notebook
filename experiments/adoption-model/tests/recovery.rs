//! The same indexed fixture as the independent storage experiment. This
//! runs the real text implementation, not redb or the signing path.
#[path = "../../../docs/research/2026-12-30-patch-algebra/recovery/model.rs"]
mod fixture;

use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, to_string};
use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};

fn op(i: u8) -> OpId {
    OpId::from_u64(i.into())
}
fn actor(i: u8) -> ActorId {
    ActorId::from_u64(i.into())
}

fn insert(pos: u32, text: &str) -> TextOp {
    TextOp::Insert {
        pos,
        text: text.into(),
    }
}

fn event(i: u8, body: &str) -> TextEvent {
    let (parents, author, key, edit): (&[u8], u8, u8, TextOp) = match i {
        1 => (&[], 1, 1, insert(0, "甲")),
        10 => (&[1], 31, 10, insert(1, body)),
        2 => (&[10], 2, 2, insert(0, "a")),
        3 => (&[10], 3, 3, insert(0, "b")),
        4 => (&[2, 3], 4, 4, TextOp::Delete { pos: 2, len: 1 }),
        5 => (&[4], 4, 4, insert(2, "乙")),
        6 => (&[3], 3, 6, TextOp::Delete { pos: 0, len: 1 }),
        7 => (
            &[5],
            4,
            7,
            TextOp::Undo {
                target: IntentKey {
                    author: actor(4),
                    intent: IntentId::from_u64(4),
                },
            },
        ),
        8 => (&[5], 1, 8, insert(3 + body.chars().count() as u32, "!")),
        _ => unreachable!(),
    };
    TextEvent {
        id: op(i),
        author: actor(author),
        intent: IntentId::from_u64(key.into()),
        text_parents: parents.iter().map(|&p| op(p)).collect(),
        auth_deps: Frontier::root(),
        op: edit,
    }
}

fn check(text: &EgWalkerText, g: u64, body: &str, append: bool) {
    let ids = fixture::visible(g, fixture::events(g));
    let mut runs: Vec<_> = ids.iter().map(|&i| (op(i), 0, 1)).collect();
    runs.push((op(10), 0, body.chars().count() as u32));
    if append {
        runs.push((op(8), 0, 1));
    }
    assert_eq!(text.visible_runs().collect::<Vec<_>>(), runs);
    let mut title = String::new();
    for id in ids {
        let (author, mut chars) = text.text_of(op(id), 0, 1).unwrap();
        let writer = if id == 5 { 4 } else { id };
        assert_eq!(author, actor(writer));
        let c = chars.next().unwrap();
        title += &format!("{c}/{id}/0/{writer};");
    }
    assert_eq!(title, fixture::identities(g, fixture::events(g)));
    let prefix = if g == 3 { "a甲" } else { "ab乙" };
    assert!(
        text.visible_values().eq(prefix
            .chars()
            .chain(body.chars())
            .chain(append.then_some('!')))
    );
    let (author, values) = text
        .text_of(op(10), 0, runs[prefix.chars().count()].2)
        .unwrap();
    assert_eq!(author, actor(31));
    assert!(values.eq(body.chars()));
}

#[test]
fn same_recovery_fixture_on_full_size_egwalker() {
    let mut body = String::new();
    let mut offset = 0;
    for i in 0..fixture::PAGES {
        let p = fixture::page(i);
        assert_eq!(p[..3], [10, 31, 8]);
        assert_eq!(u32::from_le_bytes(p[3..7].try_into().unwrap()), offset);
        let segment = std::str::from_utf8(&p[7..]).unwrap();
        offset += segment.chars().count() as u32;
        body += segment;
    }
    assert_eq!(body.len() + "甲".len(), 16 << 20);
    let mut text = EgWalkerText::default();
    for id in [1, 10, 2, 3, 4, 5] {
        text.apply(&event(id, &body)).unwrap();
    }
    check(&text, 1, &body, false);
    text.apply(&event(8, &body)).unwrap();
    check(&text, 2, &body, true);
    for id in [6, 7] {
        text.apply(&event(id, &body)).unwrap();
    }
    check(&text, 3, &body, true);
    let undone = text.undone();
    assert_eq!(undone.len(), 2);
    for (effect, primary) in undone.iter().zip([4, 5]) {
        assert_eq!(effect.op, op(primary));
        assert_eq!(effect.covered_by, [op(7)]);
    }
    println!(
        "reference body scalars={offset}, heap_bytes={}",
        text.heap_bytes()
    );
}

#[test]
fn reference_orders_and_individual_review_probes() {
    let mut outcomes = 0;
    for order in [
        [6, 7, 8],
        [6, 8, 7],
        [7, 6, 8],
        [7, 8, 6],
        [8, 6, 7],
        [8, 7, 6],
    ] {
        let mut r = ReferenceText::default();
        for id in [1, 10, 2, 3, 4, 5].into_iter().chain(order) {
            r.apply(&event(id, "🦀")).unwrap();
        }
        assert_eq!(to_string(&r.visible()), "a甲🦀!");
        outcomes += 1;
    }
    assert_eq!(outcomes, 6);
    let answers = fixture::decisions(fixture::seen(&fixture::WINDOW));
    assert_eq!(answers.len(), 32);
    for (mask, answer) in answers.bytes().enumerate() {
        assert_eq!(answer, if mask & 0b10101 != 0 { b'P' } else { b'R' });
    }
}
