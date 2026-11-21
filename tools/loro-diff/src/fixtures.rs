//! The shared paper fixtures, re-expressed for this tool.
//!
//! The originals live in `crates/deve-crdt/tests/common/text_fixtures.rs`,
//! which another crate cannot import. Every fixture below keeps the
//! original's name, events and expected text; the tests check that the
//! FugueMax reference still reaches the expected text, so a transcription
//! error shows up as a failure here rather than as a Loro "difference".

use deve_model::{ActorId, CharId, Frontier, OpId, TextEvent, TextOp};

/// One fixture: an event set and the text FugueMax must reach.
pub struct Fixture {
    /// The original fixture's name.
    pub name: &'static str,
    /// The events.
    pub events: Vec<TextEvent>,
    /// Expected FugueMax text (from the original fixture).
    pub text: &'static str,
}

fn parents(ids: &[u64]) -> Frontier {
    ids.iter().map(|&p| OpId::from_u64(p)).collect()
}

/// An insert event, as the original fixtures' `ins`.
pub fn ins(id: u64, author: u64, text_parents: &[u64], pos: u32, text: &str) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(author),
        text_parents: parents(text_parents),
        auth_deps: Frontier::root(),
        op: TextOp::Insert {
            pos,
            text: text.to_owned(),
        },
    }
}

/// A delete event, as the original fixtures' `del`.
pub fn del(id: u64, author: u64, text_parents: &[u64], pos: u32, len: u32) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(author),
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

fn fx(name: &'static str, events: Vec<TextEvent>, text: &'static str) -> Fixture {
    Fixture { name, events, text }
}

/// All 22 text fixtures of `text_fixtures()`, in the original order.
pub fn fixtures() -> Vec<Fixture> {
    let g = OpId::from_u64(90);
    let mut delete_b = del(3, 1, &[1], 1, 1);
    delete_b.auth_deps = Frontier::from([g]);
    let mut delete_b_other_deps = del(3, 1, &[1], 1, 1);
    delete_b_other_deps.auth_deps = Frontier::from([OpId::from_u64(91), g]);
    let high = OpId({
        let mut b = [0u8; 32];
        b[0] = 1;
        b
    });
    let mut first_byte = ins(0, 1, &[], 0, "H");
    first_byte.id = high;

    vec![
        fx(
            "sequential typing by one actor",
            vec![
                ins(1, 1, &[], 0, "helo"),
                ins(2, 1, &[1], 3, "l"),
                del(3, 1, &[2], 0, 1),
                ins(4, 1, &[3], 0, "H"),
            ],
            "Hello",
        ),
        fx(
            "roadmap 1a two dependency sets: delete in the old buffer gives Xa",
            vec![ins(1, 1, &[], 0, "ab"), ins(2, 2, &[1], 0, "X"), delete_b],
            "Xa",
        ),
        fx(
            "roadmap 1a two dependency sets: other auth_deps delete the same character",
            vec![
                ins(1, 1, &[], 0, "ab"),
                ins(2, 2, &[1], 0, "X"),
                delete_b_other_deps,
            ],
            "Xa",
        ),
        fx(
            "spike 1: emoji with a modifier counts as two scalars",
            vec![
                ins(1, 1, &[], 0, "a\u{1F44D}\u{1F3FD}b"),
                del(2, 1, &[1], 1, 2),
            ],
            "ab",
        ),
        fx(
            "spike 1: insert between a base letter and a combining mark",
            vec![ins(1, 1, &[], 0, "e\u{301}"), ins(2, 2, &[1], 1, "x")],
            "ex\u{301}",
        ),
        fx(
            "[F] Table 1 forward, a < x: abx",
            vec![
                ins(1, 1, &[], 0, "a"),
                ins(2, 1, &[1], 1, "b"),
                ins(3, 2, &[], 0, "x"),
            ],
            "abx",
        ),
        fx(
            "[F] Table 1 forward, x < a: xab",
            vec![
                ins(2, 1, &[], 0, "a"),
                ins(3, 1, &[2], 1, "b"),
                ins(1, 2, &[], 0, "x"),
            ],
            "xab",
        ),
        fx(
            "[F] Table 1 forward as one insert of `ab`, x < ab: xab",
            vec![ins(2, 1, &[], 0, "ab"), ins(1, 2, &[], 0, "x")],
            "xab",
        ),
        fx(
            "[F] Table 1 backward one replica, b < x: abx",
            vec![
                ins(1, 1, &[], 0, "b"),
                ins(2, 1, &[1], 0, "a"),
                ins(3, 2, &[], 0, "x"),
            ],
            "abx",
        ),
        fx(
            "[F] Table 1 backward one replica, x < b: xab",
            vec![
                ins(2, 1, &[], 0, "b"),
                ins(3, 1, &[2], 0, "a"),
                ins(1, 2, &[], 0, "x"),
            ],
            "xab",
        ),
        fx(
            "[F] App. A.1.2 backward multi-replica: xab",
            vec![
                ins(3, 3, &[], 0, "b"),
                ins(1, 1, &[3], 0, "a"),
                ins(2, 2, &[], 0, "x"),
            ],
            "xab",
        ),
        fx(
            "[F] Fig. 6: AXBC",
            vec![
                ins(1, 1, &[], 0, "A"),
                ins(2, 2, &[], 0, "B"),
                ins(3, 3, &[], 0, "C"),
                ins(4, 1, &[1, 3], 1, "X"),
            ],
            "AXBC",
        ),
        fx(
            "[F] Fig. 7: AXYBC",
            vec![
                ins(1, 1, &[], 0, "A"),
                ins(2, 2, &[], 0, "B"),
                ins(3, 3, &[], 0, "C"),
                ins(4, 1, &[1, 3], 1, "X"),
                ins(5, 2, &[1, 2], 1, "Y"),
            ],
            "AXYBC",
        ),
        fx(
            "[F] Fig. 7 with Y's id below X's: FugueMax still gives AXYBC",
            vec![
                ins(1, 1, &[], 0, "A"),
                ins(2, 2, &[], 0, "B"),
                ins(3, 3, &[], 0, "C"),
                ins(5, 1, &[1, 3], 1, "X"),
                ins(4, 2, &[1, 2], 1, "Y"),
            ],
            "AXYBC",
        ),
        fx(
            "[F] Fig. 10, Q's ids lower: abcde",
            vec![
                ins(1, 1, &[], 0, "a"),
                ins(4, 2, &[1], 1, "e"),
                ins(5, 2, &[4], 1, "d"),
                ins(2, 3, &[1], 1, "c"),
                ins(3, 3, &[2, 4], 1, "b"),
            ],
            "abcde",
        ),
        fx(
            "[F] Fig. 10, P's ids lower: adbec",
            vec![
                ins(1, 1, &[], 0, "a"),
                ins(2, 2, &[1], 1, "e"),
                ins(3, 2, &[2], 1, "d"),
                ins(4, 3, &[1], 1, "c"),
                ins(5, 3, &[4, 2], 1, "b"),
            ],
            "adbec",
        ),
        fx(
            "[F] Fig. 10, ids a<e<c<b<d: abdec",
            vec![
                ins(1, 1, &[], 0, "a"),
                ins(2, 2, &[1], 1, "e"),
                ins(5, 2, &[2], 1, "d"),
                ins(3, 3, &[1], 1, "c"),
                ins(4, 3, &[3, 2], 1, "b"),
            ],
            "abdec",
        ),
        fx(
            "[E] Figs. 1-2: Hello!",
            vec![
                ins(1, 1, &[], 0, "H"),
                ins(2, 1, &[1], 1, "e"),
                ins(3, 1, &[2], 2, "l"),
                ins(4, 1, &[3], 3, "o"),
                ins(5, 1, &[4], 3, "l"),
                ins(6, 2, &[4], 4, "!"),
            ],
            "Hello!",
        ),
        fx(
            "[E] Fig. 4: Hey!",
            vec![
                ins(1, 1, &[], 0, "h"),
                ins(2, 1, &[1], 1, "i"),
                ins(3, 1, &[2], 0, "H"),
                del(4, 1, &[3], 1, 1),
                del(5, 2, &[2], 1, 1),
                ins(6, 2, &[5], 1, "e"),
                ins(7, 2, &[6], 2, "y"),
                ins(8, 1, &[4, 7], 3, "!"),
            ],
            "Hey!",
        ),
        fx(
            "FugueMax: a right origin of end sorts after every character: axyb",
            vec![
                ins(1, 1, &[], 0, "a"),
                ins(2, 2, &[], 0, "b"),
                ins(3, 1, &[1], 1, "x"),
                ins(4, 2, &[1, 2], 1, "y"),
            ],
            "axyb",
        ),
        fx(
            "ids compare on all 32 bytes, not the low 64 bits",
            vec![first_byte, ins(1, 2, &[], 0, "l")],
            "lH",
        ),
        fx(
            "concurrent deletes of the same character",
            vec![
                ins(1, 1, &[], 0, "abc"),
                del(2, 1, &[1], 1, 1),
                del(3, 2, &[1], 1, 1),
            ],
            "ac",
        ),
    ]
}

/// Probes added by this tool, not in the shared set: variants of fixtures
/// whose op IDs are permuted so that the right-origin rule and the ID
/// tie-break point in opposite directions.
pub fn probes() -> Vec<Fixture> {
    vec![fx(
        // "a right origin of end sorts after every character" with y's id
        // below x's. FugueMax: x (origin end) and y (origin b) are right
        // siblings under a; reverse list order of origins puts x first
        // whatever the ids, so axyb.
        "probe: `end` sorts after every character, y's id below x's: axyb",
        vec![
            ins(1, 1, &[], 0, "a"),
            ins(2, 2, &[], 0, "b"),
            ins(4, 1, &[1], 1, "x"),
            ins(3, 2, &[1, 2], 1, "y"),
        ],
        "axyb",
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_crdt::text::{ReferenceText, TextReplica, replay, to_string};

    #[test]
    fn transcription_matches_the_expected_fugue_max_text() {
        let all = fixtures();
        assert_eq!(all.len(), 22);
        for f in all.iter().chain(probes().iter()) {
            let r: ReferenceText = replay(&f.events).unwrap();
            assert_eq!(to_string(&r.visible()), f.text, "{}", f.name);
        }
    }
}
