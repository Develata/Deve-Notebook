//! Movement by grapheme clusters and by words (UAX #29).

use crate::{Direction, Pos, Text};
use std::borrow::Cow;
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete, UnicodeSegmentation};

impl Text {
    /// Whether a position is between two grapheme clusters. The start and the
    /// end of the text are.
    pub fn is_grapheme_boundary(&self, at: Pos) -> bool {
        let Ok(byte) = self.byte_of(at) else {
            return false;
        };
        let mut cursor = GraphemeCursor::new(byte.0, self.len_bytes(), true);
        let (chunk, start, ..) = self.rope().chunk_at_byte(byte.0);
        loop {
            match cursor.is_boundary(chunk, start) {
                Ok(found) => return found,
                Err(GraphemeIncomplete::PreContext(end)) => self.pre_context(&mut cursor, end),
                Err(_) => unreachable!("the chunk holds the position"),
            }
        }
    }

    /// The end of the cluster that begins at or holds `at`, or the end of the
    /// text.
    pub fn next_grapheme(&self, at: Pos) -> Pos {
        let Ok(byte) = self.byte_of(at) else {
            return self.end();
        };
        let mut cursor = GraphemeCursor::new(byte.0, self.len_bytes(), true);
        let (mut chunk, mut start, ..) = self.rope().chunk_at_byte(byte.0);
        loop {
            match cursor.next_boundary(chunk, start) {
                Ok(None) => return self.end(),
                Ok(Some(found)) => return self.pos_at(found),
                Err(GraphemeIncomplete::NextChunk) => {
                    (chunk, start, ..) = self.rope().chunk_at_byte(start + chunk.len());
                }
                Err(GraphemeIncomplete::PreContext(end)) => self.pre_context(&mut cursor, end),
                Err(_) => unreachable!("the chunk holds the position"),
            }
        }
    }

    /// The start of the cluster that ends at or holds `at`, or the start of the
    /// text.
    pub fn prev_grapheme(&self, at: Pos) -> Pos {
        let byte = self.byte_of(at).map_or(self.len_bytes(), |byte| byte.0);
        let mut cursor = GraphemeCursor::new(byte, self.len_bytes(), true);
        let (mut chunk, mut start, ..) = self.rope().chunk_at_byte(byte);
        loop {
            match cursor.prev_boundary(chunk, start) {
                Ok(None) => return Pos(0),
                Ok(Some(found)) => return self.pos_at(found),
                Err(GraphemeIncomplete::PrevChunk) => {
                    (chunk, start, ..) = self.rope().chunk_at_byte(start - 1);
                }
                Err(GraphemeIncomplete::PreContext(end)) => self.pre_context(&mut cursor, end),
                Err(_) => unreachable!("the chunk holds the position"),
            }
        }
    }

    /// `at`, or the end of the cluster it is inside.
    pub fn ceil_grapheme(&self, at: Pos) -> Pos {
        if self.is_grapheme_boundary(at) {
            at
        } else {
            self.next_grapheme(at)
        }
    }

    /// `at`, or the start of the cluster it is inside.
    pub fn floor_grapheme(&self, at: Pos) -> Pos {
        if self.is_grapheme_boundary(at) {
            at
        } else {
            self.prev_grapheme(at)
        }
    }

    /// The end of the first word that ends behind `at`, or the end of the text.
    ///
    /// A word is a segment of UAX #29 that has a letter, a digit or an
    /// ideograph. The rules have no dictionary, so each Han character is a word.
    pub fn next_word_end(&self, at: Pos) -> Pos {
        self.word_edge(at, Direction::Forward, false)
    }

    /// The start of the last word that begins before `at`, or the start of the
    /// text.
    pub fn prev_word_start(&self, at: Pos) -> Pos {
        self.word_edge(at, Direction::Back, false)
    }

    /// The segment around `at`: a word, a run of spaces, or a sign. At a
    /// boundary, the one behind it. Empty only at the end of the text.
    pub fn segment_at(&self, at: Pos) -> Range<Pos> {
        if at >= self.end() {
            return self.end()..self.end();
        }
        let part = self.word_part(at.0);
        let found = part.segments().find(|segment| segment.end > at.0);
        let segment = found.expect("the part contains the character");
        Pos(segment.start)..Pos(segment.end)
    }

    /// On a deletion, stop at a line break. If it is the first thing in the
    /// way, delete just that break. A movement can pass any number of lines.
    pub(crate) fn word_edge(&self, from: Pos, direction: Direction, erase: bool) -> Pos {
        let mut at = from.min(self.end());
        loop {
            let index = match direction {
                Direction::Forward if at < self.end() => at.0,
                Direction::Back if at.0 > 0 => at.0 - 1,
                _ => return at,
            };
            let part = self.word_part(index);
            let edge = match direction {
                Direction::Forward => Pos(part.range.end),
                Direction::Back => Pos(part.range.start),
            };
            if erase && part.text.starts_with(['\r', '\n']) {
                return if at == from { edge } else { at };
            }
            let mut words = part.segments().filter(|s| s.word);
            let found = match direction {
                Direction::Forward => words.find(|s| s.end > at.0).map(|s| s.end),
                Direction::Back => words.filter(|s| s.start < at.0).last().map(|s| s.start),
            };
            if let Some(place) = found {
                return Pos(place);
            }
            at = edge;
        }
    }

    /// The part containing character `index`, cut only at known word boundaries.
    /// The two sides of a cut can be segmented independently. A fixed number of
    /// characters would miss the only letter in a word of many underscores, or
    /// the context of an apostrophe behind a long run of marks.
    fn word_part(&self, index: u32) -> Read<'_> {
        let mut ahead = self.rope().chars_at(index as usize);
        let back = ahead.clone().reversed();
        let here = ahead.next().expect("index names a character");
        let (mut start, mut end) = (index, index + 1);
        let mut right = here;
        for left in back {
            if can_cut(left, right) {
                break;
            }
            start -= 1;
            right = left;
        }
        let mut left = here;
        for right in ahead {
            if can_cut(left, right) {
                break;
            }
            end += 1;
            left = right;
        }
        let slice = self.rope().slice(start as usize..end as usize);
        Read {
            text: slice.into(),
            range: start..end,
        }
    }

    fn pre_context(&self, cursor: &mut GraphemeCursor, end: usize) {
        let (chunk, start, ..) = self.rope().chunk_at_byte(end - 1);
        cursor.provide_context(&chunk[..end - start], start);
    }

    fn pos_at(&self, byte: usize) -> Pos {
        Pos(self.rope().byte_to_char(byte) as u32)
    }
}

/// UAX #29 WB3, WB3a and WB3b isolate each line break, CRLF included.
/// Between two ASCII characters only WB3d joins a space to its neighbour,
/// and then both are spaces. Elsewhere leave the decision to the segmenter.
fn can_cut(left: char, right: char) -> bool {
    match (left, right) {
        ('\r', '\n') => false,
        ('\r' | '\n', _) | (_, '\r' | '\n') => true,
        _ => left.is_ascii() && right.is_ascii() && (left == ' ') != (right == ' '),
    }
}

/// A run of complete segments. Only a run across rope chunks needs a copy.
struct Read<'a> {
    text: Cow<'a, str>,
    range: Range<u32>,
}

struct Segment {
    start: u32,
    end: u32,
    word: bool,
}

impl Read<'_> {
    fn segments(&self) -> impl Iterator<Item = Segment> {
        let mut at = self.range.start;
        segments(&self.text).map(move |(range, word)| {
            let start = at;
            at += self.text[range].chars().count() as u32;
            Segment {
                start,
                end: at,
                word,
            }
        })
    }
}

/// The segments of a text, in bytes. A word has a letter, a digit or an
/// ideograph.
pub(crate) fn segments(text: &str) -> impl Iterator<Item = (Range<usize>, bool)> {
    text.split_word_bound_indices().map(|(at, segment)| {
        let word = segment.chars().any(char::is_alphanumeric);
        (at..at + segment.len(), word)
    })
}

#[cfg(test)]
mod tests;
