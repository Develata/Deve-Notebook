//! Movement on a rope against the same rules on one string.

use super::*;
use proptest::prelude::*;

/// Pieces that make long and short clusters, words with signs inside, and
/// every kind of line break. No run of marks is longer than the small margin
/// used below.
const PIECES: &[&str] = &[
    "a",
    "word",
    "can't",
    "3.14",
    " ",
    "  ",
    "\t",
    "\n",
    "\r\n",
    "\r",
    "数",
    "学",
    "，",
    "。",
    "カタカナ",
    "e\u{301}",
    "👨‍👩‍👧‍👦",
    "🇨🇳",
    "🇨🇳🇫🇷🇩🇪🇯🇵",
    "👍🏽",
    "$x_1$",
    "—",
    "नि",
    "각",
    "שלום",
];

const SMALL: Window = Window {
    first: 8,
    margin: 8,
};

fn joined() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(PIECES), 0..40).prop_map(|all| all.concat())
}

/// Pads the text so that it crosses the pieces of the rope, at every offset.
fn long() -> impl Strategy<Value = String> {
    (joined(), 0..1100usize, joined(), 0..1100usize, joined())
        .prop_map(|(a, n, b, m, c)| format!("{a}{}{b}{}{c}", "x".repeat(n), "数".repeat(m)))
}

fn boundaries<'a>(segments: impl Iterator<Item = &'a str>) -> Vec<u32> {
    let mut at = 0;
    std::iter::once(0)
        .chain(segments.map(|segment| {
            at += segment.chars().count() as u32;
            at
        }))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn clusters_match_one_string(string in long()) {
        let text = Text::try_from(string.as_str()).unwrap();
        let expected = boundaries(string.graphemes(true));
        let mut index = 0;
        for at in 0..=text.len() {
            if expected.get(index + 1) == Some(&at) {
                index += 1;
            }
            let here = expected[index] == at;
            let last = expected[index];
            let next = expected.get(index + 1).copied().unwrap_or(text.len());
            let before = if here { index.checked_sub(1).map_or(0, |i| expected[i]) } else { last };
            prop_assert_eq!(text.is_grapheme_boundary(Pos(at)), here);
            prop_assert_eq!(text.next_grapheme(Pos(at)), Pos(next));
            prop_assert_eq!(text.prev_grapheme(Pos(at)), Pos(before));
            prop_assert_eq!(text.ceil_grapheme(Pos(at)), Pos(if here { at } else { next }));
            prop_assert_eq!(text.floor_grapheme(Pos(at)), Pos(last));
        }
    }

    #[test]
    fn words_match_one_string(string in joined(), wide in any::<bool>()) {
        let text = Text::try_from(string.as_str()).unwrap();
        let window = if wide { WINDOW } else { SMALL };
        let ends = boundaries(string.split_word_bounds());
        let segments: Vec<_> = string
            .split_word_bounds()
            .zip(ends.windows(2))
            .map(|(segment, ends)| (ends[0], ends[1], segment.chars().any(char::is_alphanumeric)))
            .collect();
        for at in 0..=text.len() {
            let next = segments.iter().find(|(_, end, word)| *word && *end > at);
            let next = next.map_or(text.len(), |segment| segment.1);
            prop_assert_eq!(text.next_word_end_in(Pos(at), window), Pos(next), "end from {}", at);
            let previous = segments.iter().rfind(|(start, _, word)| *word && *start < at);
            let previous = previous.map_or(0, |segment| segment.0);
            prop_assert_eq!(text.prev_word_start_in(Pos(at), window), Pos(previous), "start from {}", at);
            let around = segments.iter().find(|(start, end, _)| *start <= at && at < *end);
            let around = around.map_or((at, at), |segment| (segment.0, segment.1));
            prop_assert_eq!(text.segment_at_in(Pos(at), window), Pos(around.0)..Pos(around.1));
        }
    }
}

/// A word longer than any first window ends where it ends.
#[test]
fn a_word_may_be_long() {
    let string = format!("a {} b", "y".repeat(5000));
    let text = Text::try_from(string.as_str()).unwrap();
    assert_eq!(text.next_word_end(Pos(3)), Pos(5002));
    assert_eq!(text.prev_word_start(Pos(5002)), Pos(2));
    assert_eq!(text.segment_at(Pos(2500)), Pos(2)..Pos(5002));
}

#[test]
fn positions_outside_the_text_go_to_its_end() {
    let text = Text::try_from("ab c").unwrap();
    assert_eq!(text.next_grapheme(Pos(9)), Pos(4));
    assert_eq!(text.prev_grapheme(Pos(9)), Pos(3));
    assert_eq!(text.next_word_end(Pos(9)), Pos(4));
    assert_eq!(text.prev_word_start(Pos(9)), Pos(3));
    assert_eq!(text.segment_at(Pos(9)), Pos(4)..Pos(4));
    assert!(!text.is_grapheme_boundary(Pos(9)));
}

/// Near the longest text there can be, what is too close to a cut is still not
/// trusted.
#[test]
fn the_margin_ends_where_positions_end() {
    let read = Read {
        text: String::new(),
        range: u32::MAX - 500..u32::MAX - 10,
        whole: u32::MAX,
        margin: 64,
    };
    assert!(read.trusts(u32::MAX - 74));
    assert!(!read.trusts(u32::MAX - 73));
    assert!(!read.trusts(u32::MAX - 20));
    assert!(read.trusts(u32::MAX - 436));
    assert!(!read.trusts(u32::MAX - 437));
}
