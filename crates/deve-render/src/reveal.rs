//! Which parts of a block are shown as source.

use std::{ops::Range, sync::Arc};

use crate::source::model::{Body, Kind, MarkKind, What};

/// The parts of a block that are source. Two that are equal look the same.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Reveal {
    #[default]
    Nothing,
    /// Relative to the block. They ascend, none is empty, and between two of
    /// them is something. Together they are not the whole block.
    Parts(Arc<[Range<u32>]>),
    All,
}

impl Reveal {
    /// What `touches` reveal in the block that starts at `at`. Each of them is a
    /// range of the text that touches the block, and can go beyond it. With
    /// `cells`, one that lies inside of a cell reveals only that.
    ///
    /// O(source + (marks + spans) × touches).
    pub fn new(
        source: &str,
        body: &Body,
        at: usize,
        touches: &[Range<usize>],
        cells: bool,
    ) -> Self {
        let len = body.len as usize;
        let is_around = |t: &Range<usize>| t.start <= at && t.end >= at + len;
        if touches.iter().any(is_around) && len > 0 {
            return Self::All;
        }
        let own = |t: &Range<usize>| t.start.saturating_sub(at)..t.end.saturating_sub(at).min(len);
        match body.kind {
            Kind::Paragraph | Kind::Blank { .. } => {
                let reach = reach(body);
                let parts = touches.iter().map(own);
                let parts = parts.map(|part| lines(source, part, &reach));
                Self::of(parts.collect(), body.len)
            }
            Kind::Table { .. } if cells => {
                let parts = touches.iter().map(|t| cell_around(body, at, t));
                let parts: Option<Vec<_>> = parts.collect();
                parts.map_or(Self::All, |parts| Self::of(parts, body.len))
            }
            _ => Self::All,
        }
    }

    /// Joins what meets.
    fn of(mut parts: Vec<Range<u32>>, len: u32) -> Self {
        parts.retain(|part| !part.is_empty());
        parts.sort_unstable_by_key(|part| part.start);
        parts.dedup_by(|next, last| {
            let meets = next.start <= last.end;
            if meets {
                last.end = last.end.max(next.end);
            }
            meets
        });
        match &parts[..] {
            [] => Self::Nothing,
            [all] if *all == (0..len) => Self::All,
            _ => Self::Parts(parts.into()),
        }
    }

    /// Whether the byte at `at` is source, and up to where that is so. O(log
    /// parts).
    pub fn at(&self, at: u32) -> (bool, u32) {
        match self {
            Self::Nothing => (false, u32::MAX),
            Self::All => (true, u32::MAX),
            Self::Parts(parts) => {
                let next = parts.partition_point(|part| part.end <= at);
                match parts.get(next) {
                    Some(part) if part.start <= at => (true, part.end),
                    Some(part) => (false, part.start),
                    None => (false, u32::MAX),
                }
            }
        }
    }

    /// The parts in a block of `len` bytes.
    pub fn parts(&self, len: u32) -> impl Iterator<Item = Range<u32>> {
        let (all, parts) = match self {
            Self::Nothing => (None, &[][..]),
            Self::All => (Some(0..len), &[][..]),
            Self::Parts(parts) => (None, &parts[..]),
        };
        all.into_iter().chain(parts.iter().cloned())
    }
}

/// The cell of a table in the block at `at` that all of `touch` lies in, with its
/// blanks.
pub(crate) fn cell_around(body: &Body, at: usize, touch: &Range<usize>) -> Option<Range<u32>> {
    let cells = body.marks.iter();
    let mut cells = cells.filter(|mark| matches!(mark.kind, MarkKind::Cell { .. }));
    // One that the source does not have starts where the one before it ends, so
    // it is never the first.
    let cell = cells.find(|c| {
        let (start, end) = (at + c.start as usize, at + c.end as usize);
        start <= touch.start && touch.end <= end
    });
    cell.map(|c| c.start..c.end)
}

/// What a line has whole or not at all, by its start.
fn reach(body: &Body) -> Vec<Range<u32>> {
    let marks = body.marks.iter().filter_map(|mark| match mark.kind {
        MarkKind::Task | MarkKind::Row { .. } | MarkKind::Cell { .. } => None,
        _ => Some(mark.start..mark.end),
    });
    let whole = body.spans().filter_map(|(range, what)| match what {
        What::Math { .. } | What::Comment => Some(range.start as u32..range.end as u32),
        _ => None,
    });
    let mut reach: Vec<_> = marks.chain(whole).collect();
    reach.sort_by_key(|range| range.start);
    reach
}

/// The lines that `part` touches, and those that something in `reach` reaches
/// from them, and so on.
fn lines(source: &str, part: Range<usize>, reach: &[Range<u32>]) -> Range<u32> {
    let mut start = line_start(source, part.start.min(part.end)) as u32;
    let mut end = line_end(source, part.end) as u32;
    // In the order of their starts the end has grown as far as it can when the
    // next one is met, and the other way round for the start. One that reaches
    // over both ends is met by both.
    for one in reach {
        if one.start < end && one.end > end {
            // It can end behind a line ending.
            end = line_end(source, one.end as usize - 1) as u32;
        }
    }
    for one in reach.iter().rev() {
        if one.end > start && one.start < start {
            start = line_start(source, one.start as usize) as u32;
        }
    }
    start..end
}

/// Where the line starts that has a place, with the one before its line ending.
fn line_start(source: &str, at: usize) -> usize {
    let bytes = source.as_bytes();
    let is_start = |i: &usize| match bytes[..*i].last() {
        None | Some(b'\n') => true,
        Some(b'\r') => bytes.get(*i) != Some(&b'\n'),
        Some(_) => false,
    };
    (0..=at).rev().find(is_start).unwrap_or(0)
}

/// Where the next line starts, or the end of the text.
fn line_end(source: &str, at: usize) -> usize {
    let bytes = source.as_bytes();
    let Some(ending) = bytes[at..].iter().position(|b| matches!(b, b'\n' | b'\r')) else {
        return bytes.len();
    };
    let ending = at + ending;
    match bytes[ending..] {
        [b'\r', b'\n', ..] => ending + 2,
        _ => ending + 1,
    }
}
