//! Text fixtures. Expected outputs come from the roadmap's Phase 1a gates
//! and from the papers (Fugue: Weidner and Kleppmann, arXiv 2305.00583;
//! Eg-walker: Gentle and Kleppmann, arXiv 2409.14252), never from an
//! implementation.

use super::order::delivery_orders;
use deve_crdt::text::{TextReplica, to_string};
use deve_model::{ActorId, CharId, Frontier, OpId, TextEvent, TextOp};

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

    // Positions count Unicode scalar values (provisional unit). U+1F44D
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
