//! Text fixtures. Expected outputs come from the roadmap's Phase 1a gates
//! and from the papers, never from an implementation: [F] Weidner and
//! Kleppmann, arXiv 2305.00583v3; [E] Gentle and Kleppmann, arXiv
//! 2409.14252v1. Where a paper prints no FugueMax result, the expected text
//! was derived by hand from [F] Algorithm 1 with the §5.3 changes, as
//! `docs/work/1a-semantics.md` §2 states them.

use super::order::delivery_orders;
use deve_crdt::text::{TextReplica, to_string};
use deve_model::{ActorId, CharId, Frontier, IntentId, OpId, TextEvent, TextOp};

/// One fixture: an event set and the visible text every replica must reach.
pub struct TextFixture {
    /// Name, with the source locator.
    pub name: &'static str,
    /// The events, in no particular order.
    pub events: Vec<TextEvent>,
    /// Expected visible text.
    pub text: &'static str,
    /// Expected character identities, when the fixture pins them.
    pub ids: Option<Vec<CharId>>,
}

/// Actor IDs used by the fixtures.
pub fn actor(n: u64) -> ActorId {
    ActorId::from_u64(n)
}

fn parents(ids: &[u64]) -> Frontier {
    ids.iter().map(|&p| OpId::from_u64(p)).collect()
}

/// An insert event.
pub fn ins(id: u64, author: u64, text_parents: &[u64], pos: u32, text: &str) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author: actor(author),
        intent: IntentId::from_u64(id),
        text_parents: parents(text_parents),
        auth_deps: Frontier::root(),
        op: TextOp::Insert {
            pos,
            text: text.to_owned(),
        },
    }
}

/// A delete event.
pub fn del(id: u64, author: u64, text_parents: &[u64], pos: u32, len: u32) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author: actor(author),
        intent: IntentId::from_u64(id),
        text_parents: parents(text_parents),
        auth_deps: Frontier::root(),
        op: TextOp::Delete { pos, len },
    }
}

/// The character at `offset` of the insert op `op`.
pub fn ch(op: u64, offset: u32) -> CharId {
    CharId {
        op: OpId::from_u64(op),
        offset,
    }
}

/// All text fixtures.
pub fn text_fixtures() -> Vec<TextFixture> {
    let mut out = Vec::new();

    out.push(TextFixture {
        name: "sequential typing by one actor",
        events: vec![
            ins(1, 1, &[], 0, "helo"),
            ins(2, 1, &[1], 3, "l"),
            del(3, 1, &[2], 0, 1),
            ins(4, 1, &[3], 0, "H"),
        ],
        text: "Hello",
        ids: Some(vec![ch(4, 0), ch(1, 1), ch(1, 2), ch(2, 0), ch(1, 3)]),
    });

    // Roadmap Phase 1a, "two dependency sets" (architecture.md §4): base
    // `ab`; the user deletes position 1 (`b`) in the old buffer. Meanwhile
    // the other side inserts `X` at the start and then issues the user's
    // capability G, so X is in G's past but not in the delete's
    // text_parents. Replay must delete `b`, giving `Xa`.
    let g = OpId::from_u64(90); // the capability op; not a text event
    let mut delete_b = del(3, 1, &[1], 1, 1);
    delete_b.auth_deps = Frontier::from([g]);
    out.push(TextFixture {
        name: "roadmap 1a two dependency sets: delete in the old buffer gives Xa",
        events: vec![ins(1, 1, &[], 0, "ab"), ins(2, 2, &[1], 0, "X"), delete_b],
        text: "Xa",
        ids: Some(vec![ch(2, 0), ch(1, 0)]),
    });
    // Same edit intent, target and authorization, different auth_deps: the
    // same character is deleted.
    let mut delete_b_other_deps = del(3, 1, &[1], 1, 1);
    delete_b_other_deps.auth_deps = Frontier::from([OpId::from_u64(91), g]);
    out.push(TextFixture {
        name: "roadmap 1a two dependency sets: other auth_deps delete the same character",
        events: vec![
            ins(1, 1, &[], 0, "ab"),
            ins(2, 2, &[1], 0, "X"),
            delete_b_other_deps,
        ],
        text: "Xa",
        ids: Some(vec![ch(2, 0), ch(1, 0)]),
    });

    // Positions count Unicode scalar values (F1, frozen in Op v1). U+1F44D
    // THUMBS UP SIGN followed by U+1F3FD skin tone modifier is two scalars.
    out.push(TextFixture {
        name: "spike 1: emoji with a modifier counts as two scalars",
        events: vec![
            ins(1, 1, &[], 0, "a\u{1F44D}\u{1F3FD}b"),
            del(2, 1, &[1], 1, 2),
        ],
        text: "ab",
        ids: Some(vec![ch(1, 0), ch(1, 3)]),
    });
    // A combining acute accent is its own scalar; an insert may land
    // between it and its base (rendering is not the replay's concern).
    out.push(TextFixture {
        name: "spike 1: insert between a base letter and a combining mark",
        events: vec![ins(1, 1, &[], 0, "e\u{301}"), ins(2, 2, &[1], 1, "x")],
        text: "ex\u{301}",
        ids: Some(vec![ch(1, 0), ch(2, 0), ch(1, 1)]),
    });

    // [F] Table 1 / App. A.1 (p. 14), forward interleaving: one user types
    // `a` then `b`, another concurrently types `x`. `axb` must never occur;
    // a and x are right children of the root with right origin `end`, so
    // the op id decides.
    out.push(TextFixture {
        name: "[F] Table 1 forward, a < x: abx",
        events: vec![
            ins(1, 1, &[], 0, "a"),
            ins(2, 1, &[1], 1, "b"),
            ins(3, 2, &[], 0, "x"),
        ],
        text: "abx",
        ids: None,
    });
    out.push(TextFixture {
        name: "[F] Table 1 forward, x < a: xab",
        events: vec![
            ins(2, 1, &[], 0, "a"),
            ins(3, 1, &[2], 1, "b"),
            ins(1, 2, &[], 0, "x"),
        ],
        text: "xab",
        ids: None,
    });
    // The same with `ab` as one multi-character insert.
    out.push(TextFixture {
        name: "[F] Table 1 forward as one insert of `ab`, x < ab: xab",
        events: vec![ins(2, 1, &[], 0, "ab"), ins(1, 2, &[], 0, "x")],
        text: "xab",
        ids: Some(vec![ch(1, 0), ch(2, 0), ch(2, 1)]),
    });
    // [F] Table 1 / App. A.1, backward interleaving on one replica: `b`,
    // then `a` prepended; concurrently `x`. a becomes b's left child.
    out.push(TextFixture {
        name: "[F] Table 1 backward one replica, b < x: abx",
        events: vec![
            ins(1, 1, &[], 0, "b"),
            ins(2, 1, &[1], 0, "a"),
            ins(3, 2, &[], 0, "x"),
        ],
        text: "abx",
        ids: None,
    });
    out.push(TextFixture {
        name: "[F] Table 1 backward one replica, x < b: xab",
        events: vec![
            ins(2, 1, &[], 0, "b"),
            ins(3, 1, &[2], 0, "a"),
            ins(1, 2, &[], 0, "x"),
        ],
        text: "xab",
        ids: None,
    });
    // [F] App. A.1.2 (p. 14), backward interleaving across replicas: C
    // inserts b; A, having seen b, prepends a; B concurrently inserts x;
    // ids A < B < C. adOPTed/TTF give axb; FugueMax gives xab.
    out.push(TextFixture {
        name: "[F] App. A.1.2 backward multi-replica: xab",
        events: vec![
            ins(3, 3, &[], 0, "b"),
            ins(1, 1, &[3], 0, "a"),
            ins(2, 2, &[], 0, "x"),
        ],
        text: "xab",
        ids: None,
    });
    // [F] Fig. 6 (p. 7): replicas insert A, B, C concurrently; replica 1,
    // having seen A and C, inserts X between them. Final order AXBC.
    out.push(TextFixture {
        name: "[F] Fig. 6: AXBC",
        events: vec![
            ins(1, 1, &[], 0, "A"),
            ins(2, 2, &[], 0, "B"),
            ins(3, 3, &[], 0, "C"),
            ins(4, 1, &[1, 3], 1, "X"),
        ],
        text: "AXBC",
        ids: None,
    });
    // [F] Fig. 7 (pp. 7-8): as Fig. 6, and replica 2, having seen A and B,
    // inserts Y between them. The only maximally non-interleaving order is
    // AXYBC (Theorems 9, 10).
    out.push(TextFixture {
        name: "[F] Fig. 7: AXYBC",
        events: vec![
            ins(1, 1, &[], 0, "A"),
            ins(2, 2, &[], 0, "B"),
            ins(3, 3, &[], 0, "C"),
            ins(4, 1, &[1, 3], 1, "X"),
            ins(5, 2, &[1, 2], 1, "Y"),
        ],
        text: "AXYBC",
        ids: None,
    });
    // Fig. 7 with the ids of X and Y swapped. Here plain Fugue (siblings by
    // id) gives AYXBC; FugueMax orders right siblings by right origin in
    // reverse list order (Definition 6, p. 8): X's origin C follows Y's
    // origin B, so X comes first. This fixture tells the two apart.
    out.push(TextFixture {
        name: "[F] Fig. 7 with Y's id below X's: FugueMax still gives AXYBC",
        events: vec![
            ins(1, 1, &[], 0, "A"),
            ins(2, 2, &[], 0, "B"),
            ins(3, 3, &[], 0, "C"),
            ins(5, 1, &[1, 3], 1, "X"),
            ins(4, 2, &[1, 2], 1, "Y"),
        ],
        text: "AXYBC",
        ids: None,
    });
    // [F] Fig. 10 / App. A.3 (p. 16): from `a`, P inserts e then d at 1; Q
    // inserts c at 1, receives e, inserts b at 1. The paper shows an RGA
    // variant diverging here; the FugueMax results below are derived by
    // hand from 1a-semantics §2 and depend on how the op ids interleave.
    out.push(TextFixture {
        name: "[F] Fig. 10, Q's ids lower: abcde",
        events: vec![
            ins(1, 1, &[], 0, "a"),
            ins(4, 2, &[1], 1, "e"),
            ins(5, 2, &[4], 1, "d"),
            ins(2, 3, &[1], 1, "c"),
            ins(3, 3, &[2, 4], 1, "b"),
        ],
        text: "abcde",
        ids: None,
    });
    out.push(TextFixture {
        name: "[F] Fig. 10, P's ids lower: adbec",
        events: vec![
            ins(1, 1, &[], 0, "a"),
            ins(2, 2, &[1], 1, "e"),
            ins(3, 2, &[2], 1, "d"),
            ins(4, 3, &[1], 1, "c"),
            ins(5, 3, &[4, 2], 1, "b"),
        ],
        text: "adbec",
        ids: None,
    });
    // Third interleaving of the ids (a=1, e=2, c=3, b=4, d=5): e < c, so a's
    // right children are e then c; b and d are both left children of e,
    // b < d. Result abdec.
    out.push(TextFixture {
        name: "[F] Fig. 10, ids a<e<c<b<d: abdec",
        events: vec![
            ins(1, 1, &[], 0, "a"),
            ins(2, 2, &[1], 1, "e"),
            ins(5, 2, &[2], 1, "d"),
            ins(3, 3, &[1], 1, "c"),
            ins(4, 3, &[3, 2], 1, "b"),
        ],
        text: "abdec",
        ids: None,
    });
    // [E] Figs. 1-2 (pp. 2-3): "Helo", then concurrently `l` at 3 and `!`
    // at 4. Final text "Hello!".
    out.push(TextFixture {
        name: "[E] Figs. 1-2: Hello!",
        events: vec![
            ins(1, 1, &[], 0, "H"),
            ins(2, 1, &[1], 1, "e"),
            ins(3, 1, &[2], 2, "l"),
            ins(4, 1, &[3], 3, "o"),
            ins(5, 1, &[4], 3, "l"),
            ins(6, 2, &[4], 4, "!"),
        ],
        text: "Hello!",
        ids: None,
    });
    // [E] Fig. 4 (p. 6): "hi"; one branch capitalizes (insert H, delete h),
    // the other deletes i and types "ey"; then "!" after both. Final
    // "Hey!"; Fig. 7 gives the record order H h e y ! i.
    out.push(TextFixture {
        name: "[E] Fig. 4: Hey!",
        events: vec![
            ins(1, 1, &[], 0, "h"),
            ins(2, 1, &[1], 1, "i"),
            ins(3, 1, &[2], 0, "H"),
            del(4, 1, &[3], 1, 1),
            del(5, 2, &[2], 1, 1),
            ins(6, 2, &[5], 1, "e"),
            ins(7, 2, &[6], 2, "y"),
            ins(8, 1, &[4, 7], 3, "!"),
        ],
        text: "Hey!",
        ids: Some(vec![ch(3, 0), ch(6, 0), ch(7, 0), ch(8, 0)]),
    });

    // [F] §5.3 item 2 with `end` (1a-semantics §2: `end` comes after every
    // character). x (seen only a) and y (seen a and b) are both right
    // children of a; x's right origin is end, y's is b. Reverse list order
    // puts x first: axyb. An implementation that sorts `end` first gives
    // ayxb.
    out.push(TextFixture {
        name: "FugueMax: a right origin of end sorts after every character: axyb",
        events: vec![
            ins(1, 1, &[], 0, "a"),
            ins(2, 2, &[], 0, "b"),
            ins(3, 1, &[1], 1, "x"),
            ins(4, 2, &[1, 2], 1, "y"),
        ],
        text: "axyb",
        ids: None,
    });

    // Ids compare as full 32-byte strings (1a-semantics §1). Two concurrent
    // root inserts with right origin `end` tie on the origin, so the CharId
    // decides: an id whose only non-zero byte is the last sorts before one
    // whose only non-zero byte is the first. An implementation comparing
    // only the low 64 bits would order them the other way.
    let high = OpId({
        let mut b = [0u8; 32];
        b[0] = 1;
        b
    });
    let mut first_byte = ins(0, 1, &[], 0, "H");
    first_byte.id = high;
    out.push(TextFixture {
        name: "ids compare on all 32 bytes, not the low 64 bits",
        events: vec![first_byte, ins(1, 2, &[], 0, "l")],
        text: "lH",
        ids: Some(vec![
            ch(1, 0),
            CharId {
                op: high,
                offset: 0,
            },
        ]),
    });

    // Concurrent deletes of the same character: deleted once, no error.
    out.push(TextFixture {
        name: "concurrent deletes of the same character",
        events: vec![
            ins(1, 1, &[], 0, "abc"),
            del(2, 1, &[1], 1, 1),
            del(3, 2, &[1], 1, 1),
        ],
        text: "ac",
        ids: Some(vec![ch(1, 0), ch(1, 2)]),
    });

    out
}

/// Runs every fixture in every causal delivery order (up to `limit` orders
/// each) and checks the visible text and, where pinned, the character IDs
/// and that every author is the inserting op's author.
pub fn check_text_fixtures<R: TextReplica>(limit: usize) {
    for fixture in text_fixtures() {
        for order in delivery_orders(&fixture.events, limit) {
            let mut replica = R::default();
            for &i in &order {
                replica
                    .apply(&fixture.events[i])
                    .unwrap_or_else(|e| panic!("{}: order {order:?}: {e}", fixture.name));
            }
            let visible = replica.visible();
            assert_eq!(
                to_string(&visible),
                fixture.text,
                "{}: order {order:?}",
                fixture.name
            );
            if let Some(ids) = &fixture.ids {
                let got: Vec<CharId> = visible.iter().map(|c| c.id).collect();
                assert_eq!(&got, ids, "{}: order {order:?}", fixture.name);
            }
            for c in &visible {
                let author = fixture
                    .events
                    .iter()
                    .find(|e| e.id == c.id.op)
                    .map(|e| e.author);
                assert_eq!(
                    Some(c.author),
                    author,
                    "{}: author of {:?}",
                    fixture.name,
                    c.id
                );
            }
        }
    }
}
