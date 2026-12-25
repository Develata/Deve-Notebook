//! Lines. One ends at LF, CR or CRLF, and at nothing else (CommonMark 0.31.2,
//! §2.1; ADR 0022 §2).
//!
//! `ropey` counts more signs as line breaks if any crate of the build turns its
//! feature `unicode_lines` on. So none of its functions that count lines is
//! used here.

use crate::{ChangeError, Pos, Text};
use std::ops::Range;

/// A line break to put in, and the place behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Break {
    pub text: &'static str,
    pub behind: Pos,
}

impl Break {
    fn at(start: Pos, text: &'static str, after: Option<char>) -> Result<Self, ChangeError> {
        // A final CR and the LF behind it make a single break. The position
        // must fit even before the editor has checked the new text's length.
        let joins = text.ends_with('\r') && after == Some('\n');
        let advance = text.len() as u32 + u32::from(joins);
        let behind = start.0.checked_add(advance).ok_or(ChangeError::TooLong)?;
        Ok(Self {
            text,
            behind: Pos(behind),
        })
    }
}

/// Whole lines, next to each other.
struct Lines {
    start: Pos,
    /// Before the line break of the last one.
    end: Pos,
    /// Behind it. The same as `end` if it has none.
    next: Pos,
}

impl Text {
    /// The start of the line that a position is in.
    pub fn line_start(&self, at: Pos) -> Pos {
        let mut at = self.before_break(at);
        let mut chars = self.rope().chars_at(at.0 as usize).reversed();
        while chars.next().is_some_and(|char| !is_break(char)) {
            at.0 -= 1;
        }
        at
    }

    /// The end of the line that a position is in, before its line break.
    pub fn line_end(&self, at: Pos) -> Pos {
        let mut at = self.before_break(at);
        let mut chars = self.rope().chars_at(at.0 as usize);
        while chars.next().is_some_and(|char| !is_break(char)) {
            at.0 += 1;
        }
        at
    }

    /// Whether a position is between the CR and the LF of one line break.
    pub(crate) fn is_inside_break(&self, at: Pos) -> bool {
        self.char_before(at) == Some('\r') && self.char_at(at) == Some('\n')
    }

    /// The line break that makes one line more in place of `gap`: the first
    /// one of the text if it does, or else CRLF, or else LF. Beside a CR or an
    /// LF, some of them make none or two.
    pub(crate) fn line_break(&self, gap: Range<Pos>) -> Result<Break, ChangeError> {
        let first = self.break_at(self.line_end(Pos(0))).unwrap_or("\n");
        let (before, after) = (self.char_before(gap.start), self.char_at(gap.end));
        let lines = |text: &str| breaks(before.into_iter().chain(text.chars()).chain(after));
        let text = [first, "\r\n", "\n"]
            .into_iter()
            .find(|text| lines(text) == lines("") + 1)
            .expect("one of the three always does");
        Break::at(gap.start, text, after)
    }

    /// The lines that a range touches, with the line break of the last one.
    pub(crate) fn whole_lines(&self, range: Range<Pos>) -> Range<Pos> {
        let lines = self.lines(range);
        lines.start..lines.next
    }

    /// What has to go so that exactly the lines go that a range touches, and
    /// where the line behind them starts then.
    pub(crate) fn without_lines(&self, range: Range<Pos>) -> (Range<Pos>, Pos) {
        let Lines { start, end, next } = self.lines(range);
        let before = match self.break_before(start) {
            0 => start,
            len => Pos(start.0 - len),
        };
        let count = 1 + breaks(self.rope().slice(start.0 as usize..end.0 as usize).chars());
        // A CR in front and an LF behind would become one break.
        let ways = [start..next, start..end, before..end];
        let gone = ways.into_iter().find(|way| self.lines_in(way) == count);
        // Nothing is left but one empty line.
        let gone = gone.unwrap_or(start..next);
        let behind = Pos(next.0 - (gone.end.0 - gone.start.0));
        (gone, behind)
    }

    fn lines(&self, range: Range<Pos>) -> Lines {
        let start = self.line_start(range.start);
        // A range that ends at the start of a line does not touch it.
        if range.start < range.end && self.line_start(range.end) == range.end {
            let next = range.end;
            let end = Pos(next.0 - self.break_before(next));
            return Lines { start, end, next };
        }
        let end = self.line_end(range.end);
        let len = self.break_at(end).map_or(0, str::len);
        let next = Pos(end.0 + len as u32);
        Lines { start, end, next }
    }

    /// How many lines fewer there are without a range.
    fn lines_in(&self, range: &Range<Pos>) -> u32 {
        let inside = self
            .rope()
            .slice(range.start.0 as usize..range.end.0 as usize);
        let (before, after) = (self.char_before(range.start), self.char_at(range.end));
        let with = breaks(before.into_iter().chain(inside.chars()).chain(after));
        with - breaks(before.into_iter().chain(after))
    }

    fn before_break(&self, at: Pos) -> Pos {
        let at = at.min(self.end());
        Pos(at.0 - u32::from(self.is_inside_break(at)))
    }

    /// The line break that begins at a place.
    fn break_at(&self, at: Pos) -> Option<&'static str> {
        match (self.char_at(at)?, self.char_at(Pos(at.0 + 1))) {
            ('\r', Some('\n')) => Some("\r\n"),
            ('\r', _) => Some("\r"),
            ('\n', _) => Some("\n"),
            _ => None,
        }
    }

    /// The length of the line break that ends at a place.
    fn break_before(&self, at: Pos) -> u32 {
        match self.char_before(at) {
            Some('\n') => 1 + u32::from(self.is_inside_break(Pos(at.0 - 1))),
            Some('\r') => 1,
            _ => 0,
        }
    }

    fn char_at(&self, at: Pos) -> Option<char> {
        self.rope().get_char(at.0 as usize)
    }

    fn char_before(&self, at: Pos) -> Option<char> {
        self.char_at(Pos(at.0.checked_sub(1)?))
    }
}

fn is_break(char: char) -> bool {
    matches!(char, '\r' | '\n')
}

/// How many line breaks there are in some characters.
fn breaks(chars: impl Iterator<Item = char>) -> u32 {
    let mut last = None;
    let mut count = 0;
    for char in chars {
        let ends = match char {
            '\n' => last != Some('\r'),
            char => char == '\r',
        };
        count += u32::from(ends);
        last = Some(char);
    }
    count
}

#[cfg(test)]
mod tests;
