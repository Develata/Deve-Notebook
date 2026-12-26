//! Movement on a rope against the same rules on one string.

use super::*;
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

/// Pieces that make long and short clusters, words with signs inside, and
/// every kind of line break.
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
    "\u{ad}",
    "\u{301}",
    "\u{200d}",
    "_",
    "'",
    "🇨",
    "\u{3000}",
];

fn joined() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(PIECES), 0..40).prop_map(|all| all.concat())
}

fn mixed_scalars() -> impl Strategy<Value = String> {
    let scalar = prop_oneof![
        4 => any::<char>(),
        3 => prop::sample::select(vec![
            'a', '1', ' ', '\r', '\n', '_', '\'', '.', '数', '🇨', '\u{301}', '\u{600}',
            '\u{903}', '\u{200d}', '\u{ad}', '\u{fe0f}',
        ]),
    ];
    prop::collection::vec(scalar, 0..64).prop_map(|chars| chars.into_iter().collect())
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
    #![proptest_config(ProptestConfig {
        cases: 200,
        rng_seed: RngSeed::Fixed(0x6a_e2_05),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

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
    fn words_match_one_string(string in joined()) {
        check_words(&string)?;
    }

    #[test]
    fn words_and_erasures_match_one_string_of_arbitrary_scalars(string in mixed_scalars()) {
        check_words(&string)?;
    }
}

fn check_words(string: &str) -> Result<(), proptest::test_runner::TestCaseError> {
    let text = Text::try_from(string).unwrap();
    let chars: Vec<_> = string.chars().collect();
    let clusters = boundaries(string.graphemes(true));
    let floor = |p| clusters.iter().copied().rfind(|&n| n <= p).unwrap();
    let ceil = |p| clusters.iter().copied().find(|&n| n >= p).unwrap();
    let ends = boundaries(string.split_word_bounds());
    let segments: Vec<_> = string
        .split_word_bounds()
        .zip(ends.windows(2))
        .map(|(segment, ends)| (ends[0], ends[1], segment.chars().any(char::is_alphanumeric)))
        .collect();
    for at in 0..=text.len() {
        let next = segments.iter().find(|(_, end, word)| *word && *end > at);
        let next = next.map_or(text.len(), |segment| segment.1);
        prop_assert_eq!(text.next_word_end(Pos(at)), Pos(next), "end from {}", at);
        let previous = segments
            .iter()
            .rfind(|(start, _, word)| *word && *start < at);
        let previous = previous.map_or(0, |segment| segment.0);
        prop_assert_eq!(
            text.prev_word_start(Pos(at)),
            Pos(previous),
            "start from {}",
            at
        );
        let around = segments
            .iter()
            .find(|(start, end, _)| *start <= at && at < *end);
        let around = around.map_or((at, at), |segment| (segment.0, segment.1));
        prop_assert_eq!(text.segment_at(Pos(at)), Pos(around.0)..Pos(around.1));

        // Derive the caret and both line limits from the string alone.
        let i = at as usize;
        let at_crlf = i > 0 && chars.get(i - 1..=i) == Some(&['\r', '\n'][..]);
        let caret = if at_crlf { at - 1 } else { ceil(at) };
        let i = caret as usize;
        let br = |c: &char| matches!(*c, '\r' | '\n');
        let left = chars[..i].iter().rposition(br).map_or(0, |n| n as u32 + 1);
        let right = chars[i..]
            .iter()
            .position(br)
            .map_or(text.len(), |n| n as u32 + caret);
        let word = segments
            .iter()
            .rfind(|(start, _, word)| *word && *start < caret);
        let back = if left == caret && left != 0 {
            floor(left - 1)
        } else {
            floor(word.map_or(0, |s| s.0).max(left))
        };
        let word = segments.iter().find(|(_, end, word)| *word && *end > caret);
        let forward = if right == caret && right < text.len() {
            ceil(right + 1)
        } else {
            ceil(word.map_or(text.len(), |s| s.1).min(right))
        };
        prop_assert_eq!(
            text.reach(Pos(at), crate::Unit::Word, Direction::Back),
            Pos(back),
            "back from {}",
            at
        );
        prop_assert_eq!(
            text.reach(Pos(at), crate::Unit::Word, Direction::Forward),
            Pos(forward),
            "forward from {}",
            at
        );
    }
    Ok(())
}

/// A word can span many chunks of the rope.
#[test]
fn a_word_may_be_long() {
    let string = format!("a {} b", "y".repeat(5000));
    let text = Text::try_from(string.as_str()).unwrap();
    assert_eq!(text.next_word_end(Pos(3)), Pos(5002));
    assert_eq!(text.prev_word_start(Pos(5002)), Pos(2));
    assert_eq!(text.segment_at(Pos(2500)), Pos(2)..Pos(5002));
}

/// Segmentation takes place on the whole string for the reference. Marks and
/// format characters can stand between two letters, or around punctuation.
#[test]
fn word_motion_and_segments_see_past_long_runs() {
    for n in [64, 65, 256, 257, 1024] {
        let marks = "\u{301}".repeat(n);
        let format = "\u{ad}".repeat(n);
        let flags = "🇨\u{301}🇳".repeat(n);
        for source in [
            format!("a{marks}_ b"),
            format!("b {format}a"),
            format!("b {}a", "_".repeat(n)),
            format!("a{marks}'b c"),
            format!("3.{format}14"),
            format!("🇨{flags}🇳"),
            format!("א{format}\"ב"),
            format!("👨{marks}\u{200d}👩"),
        ] {
            let text = Text::try_from(source.as_str()).unwrap();
            let segments = source.split_word_bounds().collect::<Vec<_>>();
            let ends = boundaries(segments.iter().copied());
            let words: Vec<_> = ends
                .windows(2)
                .zip(&segments)
                .filter(|(_, s)| s.chars().any(char::is_alphanumeric))
                .map(|(pair, _)| pair)
                .collect();
            for at in (0..text.len()).filter(|at| *at < 4 || *at % 61 == 0 || text.len() - at <= 4)
            {
                let forward = words
                    .iter()
                    .find(|pair| pair[1] > at)
                    .map_or(text.len(), |pair| pair[1]);
                let back = words
                    .iter()
                    .rfind(|pair| pair[0] < at)
                    .map_or(0, |pair| pair[0]);
                let here = ends.windows(2).find(|pair| pair[1] > at).unwrap();
                assert_eq!(
                    text.next_word_end(Pos(at)),
                    Pos(forward),
                    "forward from {at} n={n}"
                );
                assert_eq!(
                    text.prev_word_start(Pos(at)),
                    Pos(back),
                    "back from {at} n={n}"
                );
                assert_eq!(
                    text.segment_at(Pos(at)),
                    Pos(here[0])..Pos(here[1]),
                    "at {at} n={n}"
                );
            }
        }
    }
}

#[test]
fn a_word_can_begin_before_an_apostrophe_and_a_long_accent_run() {
    let source = format!("a{}'b", "\u{301}".repeat(256));
    let text = Text::try_from(source.as_str()).unwrap();
    assert_eq!(source.split_word_bounds().count(), 1);
    assert_eq!(text.segment_at(Pos(257)), Pos(0)..text.end());
}

#[test]
fn a_word_can_end_with_the_first_letter_after_a_long_run() {
    let source = format!("a {}b", "_".repeat(65));
    let text = Text::try_from(source.as_str()).unwrap();
    assert_eq!(text.prev_word_start(Pos(3)), Pos(2));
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
