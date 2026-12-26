//! What is on the sheets around the screen. While the pointer is down they stay as
//! they are, and others come in at the ends.

use std::{collections::VecDeque, ops::Range};

use super::breaks::{Breaks, Cuts, Piece, fits, gap};
use crate::{block::Units, heights::Heights};

/// Where a sheet begins: at a line, or at a block that is not laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Start {
    pub block: usize,
    /// In the coordinates of the block.
    pub y: Units,
    /// In the source of the block.
    pub source: u32,
}

impl Start {
    fn place(self) -> (usize, Units) {
        (self.block, self.y)
    }
}

/// What is on one sheet.
#[derive(Debug, Default)]
pub(crate) struct Sheet {
    pub start: Start,
    /// The blocks with a line on it. Their places are in its text area.
    pub(super) parts: Vec<(usize, Piece)>,
}

/// Fills a sheet from its upper edge, by the rule of [`Breaks`].
pub(crate) struct Fill {
    room: Units,
    used: Units,
    pub sheet: Sheet,
}

impl Fill {
    pub fn new(room: Units, start: Start) -> Self {
        let parts = Vec::new();
        Self {
            room,
            used: 0,
            sheet: Sheet { start, parts },
        }
    }

    /// Adds the lines of a block from `y` on. The answer is the first one that does
    /// not fit: there the next sheet begins.
    pub fn add(&mut self, block: usize, y: Units, cuts: &Cuts, height: Units) -> Option<Start> {
        if cuts.is_gap() {
            self.used += gap(self.used, height, self.room);
            return None;
        }
        let parts = &mut self.sheet.parts;
        let from = parts.len();
        for (line, source) in cuts.lines(y..Units::MAX, height) {
            let own = line.end - line.start;
            if !fits(self.used, own, self.room) {
                let y = line.start;
                return Some(Start { block, y, source });
            }
            let size = own.min(self.room);
            match parts.get_mut(from) {
                Some((_, piece)) => piece.end = line.end,
                None => {
                    let piece = Piece {
                        start: line.start,
                        end: line.end,
                        at: self.used,
                        source,
                        scale: size as f32 / own as f32,
                    };
                    parts.push((block, piece));
                }
            }
            self.used += size;
        }
        None
    }
}

/// Fills a sheet from its lower edge: with the longest stretch of lines before a
/// place that fits.
pub(crate) struct Climb {
    room: Units,
    used: Units,
    /// The space above the first line, if another one comes before it.
    gap: Units,
    /// From the last one up. Their places count from the lower edge.
    parts: Vec<(usize, Piece)>,
}

impl Climb {
    pub fn new(room: Units) -> Self {
        Self {
            room,
            used: 0,
            gap: 0,
            parts: Vec::new(),
        }
    }

    /// Adds the lines of a block that begin before `y`, from the last one up.
    /// Whether one did not fit, so that the sheet is full.
    pub fn add(&mut self, block: usize, y: Units, cuts: &Cuts, height: Units) -> bool {
        if cuts.is_gap() {
            // Below the last line it is not needed.
            self.gap += if self.used == 0 { 0 } else { height };
            return false;
        }
        for (line, source) in cuts.lines(0..y, height).rev() {
            let own = line.end - line.start;
            if !fits(self.used + self.gap, own, self.room) {
                return true;
            }
            let size = own.min(self.room);
            self.used += self.gap + size;
            self.gap = 0;
            let at = -self.used;
            match self.parts.last_mut().filter(|part| part.0 == block) {
                Some((_, piece)) => {
                    (piece.start, piece.source, piece.at) = (line.start, source, at);
                }
                None => {
                    let piece = Piece {
                        start: line.start,
                        end: line.end,
                        at,
                        source,
                        scale: size as f32 / own as f32,
                    };
                    self.parts.push((block, piece));
                }
            }
        }
        false
    }

    /// `None` without a line.
    pub fn sheet(mut self) -> Option<Sheet> {
        self.parts.reverse();
        self.parts
            .iter_mut()
            .for_each(|part| part.1.at += self.used);
        let (block, first) = *self.parts.first()?;
        Some(Sheet {
            start: Start {
                block,
                y: first.start,
                source: first.source,
            },
            parts: self.parts,
        })
    }
}

/// A part of a block, in the block and on its sheet.
#[cfg(test)]
pub(crate) type Extent = (usize, Range<Units>, Range<Units>);

/// Consecutive sheets: those around the screen, and while the pointer is down also
/// those that were there since the press.
///
/// **Invariants:** it has a sheet. Each begins where the one before it ends. As long
/// as there is a run, the breaks are those that it was taken from.
pub(crate) struct Run {
    sheets: VecDeque<Sheet>,
    /// Where the text goes on behind it.
    end: Option<Start>,
    /// Whether the text begins on its first sheet.
    is_top: bool,
    /// The sheet of the breaks that begins where the run does, and the one that
    /// begins where it ends, as long as they agree there.
    above: Option<u32>,
    below: Option<u32>,
    /// How many sheets a full row has.
    columns: u32,
    /// The column of its first sheet, which stays. `None` if it follows from the
    /// number, since the rows are new.
    column: Option<u32>,
    /// The number of its first sheet, how many places of the first row of the text
    /// are empty, and how many sheets the text has. If the ends do not agree with
    /// the breaks, all three are guesses.
    first: u32,
    pub lead: u32,
    pub count: u32,
    /// How many sheets were read.
    #[cfg(test)]
    pub reads: std::cell::Cell<usize>,
}

impl Run {
    /// Takes some sheets from the breaks.
    ///
    /// **Pre:** all blocks on them are measured, and there is one.
    pub fn new(breaks: &Breaks, pages: Range<u32>, columns: u32) -> Self {
        Self {
            sheets: pages.clone().map(|n| breaks.sheet(n)).collect(),
            end: breaks.start(pages.end),
            is_top: pages.start == 0,
            above: Some(pages.start),
            below: Some(pages.end),
            columns,
            column: Some(pages.start % columns),
            first: pages.start,
            lead: 0,
            count: breaks.count(),
            #[cfg(test)]
            reads: std::cell::Cell::new(0),
        }
    }

    pub fn numbers(&self) -> Range<u32> {
        self.first..self.first + self.sheets.len() as u32
    }

    /// Whether the numbers before its end are those of the breaks.
    pub fn is_sure(&self) -> bool {
        self.above.is_some()
    }

    /// Whether the breaks have the same sheets.
    pub fn agrees(&self) -> bool {
        self.above.is_some() && self.below.is_some()
    }

    /// Whether the text begins, and whether it ends on it.
    pub fn ends(&self) -> [bool; 2] {
        [self.is_top, self.end.is_none()]
    }

    /// Whether a sheet outside of it is the one of the breaks with that number.
    pub fn is_known(&self, number: u32) -> bool {
        self.above.is_some() && (number < self.first || self.below.is_some())
    }

    /// The sheet with this number, if it is one of the run.
    pub fn sheet(&self, number: u32) -> Option<&Sheet> {
        #[cfg(test)]
        self.reads.set(self.reads.get() + 1);
        self.sheets.get(number.checked_sub(self.first)? as usize)
    }

    /// Where a sheet of the run begins, or the text behind it.
    pub fn start(&self, number: u32) -> Option<Start> {
        match self.sheet(number) {
            Some(sheet) => Some(sheet.start),
            None => self.end.filter(|_| number == self.numbers().end),
        }
    }

    /// The place before which a sheet above comes, if the text goes on there.
    pub fn upper(&self) -> Option<Start> {
        self.start(self.first).filter(|_| !self.is_top)
    }

    /// The same below.
    pub fn lower(&self) -> Option<Start> {
        self.end
    }

    /// The sheet and the piece of a block with a row at `y`. A place outside of the
    /// run is on its side of it, and where the breaks have it if they agree.
    pub(super) fn piece(&self, breaks: &Breaks, block: usize, y: Units) -> (u32, Piece) {
        let place = (block, y);
        if self.upper().is_some_and(|start| place < start.place()) {
            let (n, piece) = breaks.piece(block, y);
            return (n.min(self.first - 1), piece);
        }
        if let Some(end) = self.end.filter(|end| place >= end.place()) {
            let (n, piece) = breaks.piece(block, y);
            let (from, _) = breaks.piece(end.block, end.y);
            let after = n.saturating_sub(from);
            return (self.numbers().end.saturating_add(after), piece);
        }
        let numbers = self.numbers();
        // The last one that begins at the place or before it.
        let (mut n, mut end) = (numbers.start, numbers.end);
        while n + 1 < end {
            let middle = n + (end - n) / 2;
            match self.start(middle) {
                Some(start) if start.place() <= place => n = middle,
                _ => end = middle,
            }
        }
        let parts = self.sheet(n).map_or(&[][..], |sheet| &sheet.parts);
        let next = parts.partition_point(|part| part.0 <= block);
        let part = parts[..next].last();
        let piece = match part {
            Some((own, piece)) if *own == block => *piece,
            // A block without a line stands behind the one before it.
            _ => Piece::none(part.map_or(0, |(_, piece)| piece.place(piece.end))),
        };
        (n, piece)
    }

    /// Whether a place is on a sheet of the run.
    pub fn has(&self, block: usize, y: Units) -> bool {
        let is_above = self.upper().is_some_and(|start| (block, y) < start.place());
        let is_below = self.end.is_some_and(|end| (block, y) >= end.place());
        !is_above && !is_below
    }

    /// Adds the sheet above or below as the breaks have it. Whether they agree with
    /// the run there, and all on it is measured.
    pub fn take(&mut self, breaks: &Breaks, heights: &Heights, is_above: bool) -> bool {
        let next = match is_above {
            true => self.above.and_then(|n| n.checked_sub(1)),
            false => self.below.filter(|n| *n < breaks.count()),
        };
        let Some(n) = next.filter(|n| breaks.is_measured(*n, heights)) else {
            return false;
        };
        let sheet = breaks.sheet(n);
        if is_above {
            self.push_above(sheet);
            (self.above, self.is_top) = (Some(n), n == 0);
        } else {
            self.sheets.push_back(sheet);
            (self.below, self.end) = (Some(n + 1), breaks.start(n + 1));
        }
        true
    }

    fn push_above(&mut self, sheet: Sheet) {
        self.sheets.push_front(sheet);
        // One before the first column is in the last one of the row above.
        let before = |column: u32| column.checked_sub(1).unwrap_or(self.columns - 1);
        self.column = self.column.map(before);
    }

    /// Adds the sheet above as it was filled, if there was a line, and says whether
    /// the text begins on the first sheet now.
    pub fn add_above(&mut self, sheet: Option<Sheet>, is_top: bool) {
        if let Some(sheet) = sheet {
            self.push_above(sheet);
        }
        (self.above, self.is_top) = (None, is_top);
    }

    /// Adds the sheet below as it was filled, if there was a line, and says where the
    /// text goes on.
    pub fn add_below(&mut self, sheet: Sheet, end: Option<Start>) {
        if !sheet.parts.is_empty() {
            self.sheets.push_back(sheet);
        }
        (self.below, self.end) = (None, end);
    }

    /// What is on each sheet: the parts of the blocks, and where they are on it.
    #[cfg(test)]
    pub fn extents(&self) -> Vec<Vec<Extent>> {
        let own = |(block, piece): &(usize, Piece)| {
            let place = piece.place(piece.start)..piece.place(piece.end);
            (*block, piece.start..piece.end, place)
        };
        let sheets = self.sheets.iter();
        sheets.map(|s| s.parts.iter().map(own).collect()).collect()
    }

    /// Takes other rows. Its sheets can change their column until [`Self::hold`].
    pub fn arrange(&mut self, columns: u32) {
        if self.columns != columns {
            (self.columns, self.column) = (columns, None);
        }
    }

    /// The columns stay from here on.
    pub fn hold(&mut self) {
        let place = u64::from(self.first) + u64::from(self.lead);
        self.column = Some((place % u64::from(self.columns)) as u32);
    }

    /// Finds the numbers again after a change. The first sheet keeps its column.
    pub fn count(&mut self, breaks: &Breaks) {
        let first = match (self.above, self.upper()) {
            (Some(n), _) => n,
            (None, None) => 0,
            (None, Some(start)) => breaks.around(start)[0],
        };
        let after = match (self.below, self.end) {
            (Some(n), _) => breaks.count() - n,
            (None, None) => 0,
            (None, Some(end)) => breaks.around(end)[1],
        };
        let own = first % self.columns;
        let column = self.column.unwrap_or(own);
        self.lead = match column.checked_sub(own) {
            Some(lead) => lead,
            None => self.columns - (own - column),
        };
        self.first = first.min(u32::MAX - self.sheets.len() as u32);
        self.count = self.numbers().end.saturating_add(after);
    }
}
#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::{
        heights::Stretch,
        pages::breaks::tests::{config, measure},
    };

    /// The lines of each block, or the height of a space.
    type Text = Vec<(Vec<Units>, Units)>;

    fn texts() -> impl Strategy<Value = Text> {
        let lines = prop::collection::vec(1..90_i64, 0..5);
        prop::collection::vec((lines, 1..100_i64), 1..24)
    }

    fn block((lines, space): &(Vec<Units>, Units)) -> (Cuts, Units) {
        match measure(lines) {
            (cuts, 0) => (cuts, *space),
            block => block,
        }
    }

    fn all(text: &Text, room: Units) -> Breaks {
        let height = |own| Stretch {
            height: block(own).1,
            ..Stretch::default()
        };
        let heights: Vec<_> = text.iter().map(height).collect();
        let mut breaks = Breaks::new(room);
        breaks.reorder(text.iter().map(|_| None), &heights);
        for (i, own) in text.iter().enumerate() {
            breaks.change(i, Some(block(own).0));
        }
        breaks.refresh(&Heights::new(heights));
        breaks
    }

    /// The sheet from a place on, and where the next one begins.
    fn fill(text: &Text, room: Units, start: Start) -> (Sheet, Option<Start>) {
        let mut fill = Fill::new(room, start);
        let mut y = start.y;
        for (i, own) in text.iter().enumerate().skip(start.block) {
            let (cuts, height) = block(own);
            let end = fill.add(i, y, &cuts, height);
            if end.is_some() {
                return (fill.sheet, end);
            }
            y = 0;
        }
        (fill.sheet, None)
    }

    fn climb(text: &Text, room: Units, end: Start) -> Option<Sheet> {
        let mut climb = Climb::new(room);
        let mut y = end.y;
        for (i, own) in text[..=end.block].iter().enumerate().rev() {
            let (cuts, height) = block(own);
            if climb.add(i, y, &cuts, height) {
                break;
            }
            y = Units::MAX;
        }
        climb.sheet()
    }

    /// The lines, where a sheet can begin.
    fn starts(text: &Text) -> Vec<Start> {
        let mut starts = Vec::new();
        for (i, own) in text.iter().enumerate() {
            let (cuts, height) = block(own);
            starts.extend(
                cuts.lines(0..Units::MAX, height)
                    .map(|(line, source)| Start {
                        block: i,
                        y: line.start,
                        source,
                    }),
            );
        }
        starts
    }

    proptest! {
        #![proptest_config(config())]

        #[test]
        fn a_sheet_that_is_filled_from_above_is_that_of_the_breaks(
            room in 1..120_i64, text in texts(),
        ) {
            let breaks = all(&text, room);
            for n in 0..breaks.count() {
                let Some(start) = breaks.start(n) else {
                    continue;
                };
                let (sheet, end) = fill(&text, room, start);
                prop_assert_eq!(sheet.parts, breaks.sheet(n).parts);
                prop_assert_eq!(end, breaks.start(n + 1));
            }
        }

        #[test]
        fn a_sheet_that_is_filled_from_below_has_the_most_lines(
            room in 1..120_i64, text in texts(),
        ) {
            let starts = starts(&text);
            for (i, end) in starts.iter().enumerate() {
                let reaches = |start: &&Start| {
                    let next = fill(&text, room, **start).1;
                    next.is_none_or(|next| next.place() >= end.place())
                };
                let first = starts[..i].iter().find(reaches);
                let sheet = climb(&text, room, *end);
                prop_assert_eq!(sheet.as_ref().map(|sheet| sheet.start), first.copied());
                let (Some(first), Some(sheet)) = (first, sheet) else {
                    continue;
                };
                // The same places as from above, up to the end.
                let mut parts = fill(&text, room, *first).0.parts;
                parts.retain(|(block, piece)| (*block, piece.start) < end.place());
                if let Some((block, piece)) = parts.last_mut()
                    && *block == end.block
                {
                    piece.end = piece.end.min(end.y);
                }
                prop_assert_eq!(sheet.parts, parts);
            }
        }
    }
}
