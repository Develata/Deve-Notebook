//! Movement by grapheme clusters and by words (UAX #29).

use crate::{Pos, Text};
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete, UnicodeSegmentation};

/// How much text around a position the word functions read.
#[derive(Clone, Copy)]
struct Window {
    /// Scalars read at first on the side the search goes to. Doubled until the
    /// word ends inside.
    first: u32,
    /// Scalars read beyond the position on the other side, and how close to a
    /// cut a boundary is not trusted. The word rules look past any number of
    /// combining marks, but else only at the next two scalars or so.
    margin: u32,
}

const WINDOW: Window = Window {
    first: 256,
    margin: 64,
};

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
        self.next_word_end_in(at, WINDOW)
    }

    /// The start of the last word that begins before `at`, or the start of the
    /// text.
    pub fn prev_word_start(&self, at: Pos) -> Pos {
        self.prev_word_start_in(at, WINDOW)
    }

    /// The segment around `at`: a word, a run of spaces, or a sign. At a
    /// boundary, the one behind it. Empty only at the end of the text.
    pub fn segment_at(&self, at: Pos) -> Range<Pos> {
        self.segment_at_in(at, WINDOW)
    }

    fn next_word_end_in(&self, at: Pos, window: Window) -> Pos {
        let mut ahead = window.first;
        loop {
            let read = self.read(at, window.margin, ahead, window.margin);
            let found = read
                .segments()
                .find(|segment| segment.end > at.0 && segment.word && read.trusts(segment.end));
            if let Some(segment) = found {
                return Pos(segment.end);
            }
            if read.range.end == self.len() {
                return self.end();
            }
            ahead = ahead.saturating_mul(2);
        }
    }

    fn prev_word_start_in(&self, at: Pos, window: Window) -> Pos {
        let mut back = window.first;
        loop {
            let read = self.read(at, back, window.margin, window.margin);
            let found = read
                .segments()
                .filter(|segment| segment.start < at.0 && segment.word)
                .last();
            match found {
                Some(segment) if read.trusts(segment.start) => return Pos(segment.start),
                _ if read.range.start == 0 => return Pos(0),
                _ => back = back.saturating_mul(2),
            }
        }
    }

    fn segment_at_in(&self, at: Pos, window: Window) -> Range<Pos> {
        let mut around = window.first;
        loop {
            let read = self.read(at, around, around, window.margin);
            let found = read
                .segments()
                .find(|segment| segment.start <= at.0 && at.0 < segment.end);
            match found {
                Some(segment) if read.trusts(segment.start) && read.trusts(segment.end) => {
                    return Pos(segment.start)..Pos(segment.end);
                }
                None if at >= self.end() => return self.end()..self.end(),
                _ if read.range == (0..self.len()) => return self.end()..self.end(),
                _ => around = around.saturating_mul(2),
            }
        }
    }

    fn read(&self, at: Pos, back: u32, ahead: u32, margin: u32) -> Read {
        let at = at.0.min(self.len());
        let mut start = at.saturating_sub(back);
        // Flags pair up from the start of their run, so a cut must not be
        // inside one.
        while start > 0 && is_flag_half(self.rope().char(start as usize - 1)) {
            start -= 1;
        }
        let end = at.saturating_add(ahead).min(self.len());
        Read {
            text: self
                .rope()
                .slice(start as usize..end as usize)
                .chunks()
                .collect(),
            range: start..end,
            whole: self.len(),
            margin,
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

fn is_flag_half(char: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&char)
}

/// A part of a text, joined for the word rules, which take one string.
struct Read {
    text: String,
    range: Range<u32>,
    whole: u32,
    margin: u32,
}

struct Segment {
    start: u32,
    end: u32,
    word: bool,
}

impl Read {
    fn segments(&self) -> impl Iterator<Item = Segment> {
        let mut at = self.range.start;
        self.text.split_word_bounds().map(move |segment| {
            let start = at;
            at += segment.chars().count() as u32;
            Segment {
                start,
                end: at,
                word: segment.chars().any(char::is_alphanumeric),
            }
        })
    }

    /// Whether a boundary is far enough from a cut to be one of the whole text.
    fn trusts(&self, boundary: u32) -> bool {
        (self.range.start == 0 || boundary >= self.range.start + self.margin)
            && (self.range.end == self.whole || boundary + self.margin <= self.range.end)
    }
}

#[cfg(test)]
mod tests;
