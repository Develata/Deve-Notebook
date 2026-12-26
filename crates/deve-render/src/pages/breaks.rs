//! Breaking in the text areas of sheets placed end to end, without margins.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use crate::{
    block::{Laid, Units},
    heights::{Heights, Stretch},
};

/// The edges that a break can use, from a block laid out at the paper width.
/// Keeping these does not retain glyphs, images or formulas off screen.
#[derive(Default, Debug)]
pub(crate) struct Cuts {
    edges: Vec<(Units, u32)>,
}

impl Cuts {
    pub fn of(laid: &Laid) -> Self {
        let mut edges = Vec::new();
        let source = |row| laid.name(laid.row_around(row)[0]).offset as u32;
        if let Some(grid) = &laid.grid {
            // Setter::table constructs a grid only for positive column
            // counts, with a row even for an empty first cell.
            let columns = grid.edges.len() - 1;
            for (i, band) in grid.bands.iter().enumerate() {
                let row = grid.cells[i * columns].start as usize;
                edges.push((band.start, source(row)));
            }
        } else {
            edges.extend(
                laid.lines
                    .iter()
                    .enumerate()
                    .map(|(row, line)| (line.top, source(row))),
            );
        }
        if let Some(room) = laid.basis.room.filter(|room| room.height > 0) {
            let at = edges.partition_point(|(top, _)| *top < laid.room);
            edges.insert(at, (laid.room, room.after));
        }
        if let Some(first) = edges.first_mut() {
            *first = (0, 0);
        }
        Self { edges }
    }
}

/// A part that fits on one sheet. `at` is relative to the start of the
/// block in the index. The interval is in the block's original coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Piece {
    pub start: Units,
    pub end: Units,
    pub at: Units,
    pub source: u32,
    pub scale: f32,
}

/// Where the first line of a block stays while the pointer is down.
#[derive(Clone, Copy, Debug)]
struct Pin {
    /// In the text area of its sheet.
    at: Units,
    /// Its sheet is this one of a row of `columns`.
    column: u32,
    columns: u32,
}

#[derive(Default)]
struct Block {
    cuts: Option<Cuts>,
    pieces: Vec<Piece>,
    /// The amount used on the last sheet before this block.
    input: Units,
    /// The advance in the index, including space left at page breaks.
    advance: Units,
    /// How many sheets before it are blank, so that it keeps its column.
    blank: u32,
}

impl Block {
    /// `pin` is where the first line stays. What is missing before it is left
    /// free, so the sheet before can be too short, and none is too full.
    fn place(&mut self, used: Units, height: Units, room: Units, pin: Option<Units>) {
        self.input = used;
        self.blank = 0;
        self.pieces.clear();
        let Some(cuts) = &self.cuts else {
            self.advance = height;
            return;
        };
        if cuts.edges.is_empty() {
            // A paragraph gap has no ink and cannot force a blank sheet.
            self.advance = if used == 0 {
                0
            } else {
                height.min(room - used)
            };
            return;
        }
        let mut cursor = used;
        for (i, &(start, source)) in cuts.edges.iter().enumerate() {
            let end = cuts.edges.get(i + 1).map_or(height, |pair| pair.0);
            let h = end - start;
            if h <= 0 {
                continue;
            }
            let available = room - cursor % room;
            if available < h && available < room {
                cursor += available;
            }
            if self.pieces.is_empty()
                && let Some(pin) = pin
            {
                cursor += (pin - cursor).rem_euclid(room);
            }
            let size = h.min(room);
            if cursor % room != 0
                && let Some(last) = self.pieces.last_mut()
            {
                last.end = end;
            } else {
                let scale = size as f32 / h as f32;
                self.pieces.push(Piece {
                    start,
                    end,
                    at: cursor - used,
                    source,
                    scale,
                });
            }
            cursor += size;
        }
        self.advance = cursor - used;
    }
}

/// The entries have the order of the view's slots. A change of absolute
/// page number alone does not invalidate the pieces of a block.
pub(crate) struct Breaks {
    room: Units,
    blocks: Vec<Block>,
    index: Heights,
    dirty: BTreeSet<usize>,
    /// While the pointer is down, the blocks that were laid out since then.
    pins: BTreeMap<usize, Pin>,
    #[cfg(test)]
    pub(crate) work: usize,
}

impl Breaks {
    pub fn new(room: Units) -> Self {
        Self {
            room,
            blocks: Vec::new(),
            index: Heights::new(Vec::new()),
            dirty: BTreeSet::new(),
            pins: BTreeMap::new(),
            #[cfg(test)]
            work: 0,
        }
    }

    /// Keep the first line of a block where it is, on its sheet and in its
    /// column of `columns`, whatever is found out about the blocks before it.
    /// The other lines follow from it, as long as the block is the same.
    ///
    /// **Pre:** nothing changed since the last [`Self::refresh`].
    pub fn pin(&mut self, block: usize, columns: u32) {
        let Some(first) = self.blocks[block].pieces.first() else {
            return;
        };
        let at = self.index.before(block).height + first.at;
        // A single row can grow, and the viewport follows it sideways.
        let columns = if self.count() > columns { columns } else { 1 };
        let pin = Pin {
            at: at % self.room,
            column: (at / self.room % Units::from(columns)) as u32,
            columns,
        };
        self.pins.insert(block, pin);
    }

    /// Let everything flow again.
    pub fn release(&mut self) {
        self.dirty.extend(std::mem::take(&mut self.pins).keys());
    }

    /// Carry measurements with their unchanged blocks. Rebuilding the
    /// order takes one pass over the slots even in a scrolling view. Use
    /// that pass to compare the incoming space, without one tree update
    /// per slot. An edit can insert or remove whole pages unchanged below.
    /// Another text cannot wait, so nothing stays pinned.
    pub fn reorder(&mut self, from: impl Iterator<Item = Option<usize>>, heights: &[Stretch]) {
        self.release();
        let mut old = std::mem::take(&mut self.blocks);
        let dirty = std::mem::take(&mut self.dirty);
        let mut used = 0;
        self.blocks.reserve(heights.len());
        for (i, previous) in from.enumerate() {
            let block = previous
                .map(|j| std::mem::take(&mut old[j]))
                .unwrap_or_default();
            let changed = previous.is_none_or(|j| dirty.contains(&j)) || block.input != used;
            self.blocks.push(block);
            if changed {
                self.place(i, used, heights[i]);
            }
            used = (used + self.blocks[i].advance) % self.room;
        }
        self.index = Heights::new(
            self.blocks
                .iter()
                .map(|block| Stretch {
                    height: block.advance,
                    ..Stretch::default()
                })
                .collect(),
        );
    }

    fn place(&mut self, i: usize, used: Units, h: Stretch) {
        let block = &mut self.blocks[i];
        // Only spacing can have a positive known height without
        // measurements. It has no lines to carry to a new sheet.
        if block.cuts.is_none() && h.guesses == 0 && h.height > 0 {
            block.cuts = Some(Cuts::default());
        }
        let pin = self.pins.get(&i).map(|pin| pin.at);
        block.place(used, h.height, self.room, pin);
        #[cfg(test)]
        {
            self.work += 1;
        }
    }

    pub fn change(&mut self, block: usize, cuts: Option<Cuts>) {
        self.blocks[block].cuts = cuts;
        self.dirty.insert(block);
    }

    /// First estimate in a run of neighbouring sheets and its position
    /// in the old index. Skip a measured prefix, however long.
    pub fn estimate(&self, pages: Range<u32>, heights: &Heights) -> Option<(usize, Range<Units>)> {
        let from = Units::from(pages.start) * self.room;
        let end = Units::from(pages.end) * self.room;
        let first = self.index.at(from)?;
        let i = heights.guess(heights.before(first).guesses)?;
        let at = self.index.before(i).height;
        (at < end).then_some((i, at..end))
    }

    /// Continue measuring this window from an actual cut. Leave the
    /// index intact for locating the other windows. Refresh reconciles
    /// every provisional placement before consulting any pieces again.
    pub fn next(&mut self, i: usize, at: Units, h: Stretch) -> Units {
        let used = at % self.room;
        if self.dirty.contains(&i) || self.blocks[i].input != used {
            self.place(i, used, h);
            self.dirty.insert(i);
        }
        at + self.blocks[i].advance
    }

    pub fn refresh(&mut self, heights: &Heights) {
        while let Some(mut i) = self.dirty.pop_first() {
            let mut used = self.index.before(i).height % self.room;
            loop {
                self.place(i, used, heights.get(i));
                let advance = self.blocks[i].advance;
                self.index.set(i, advance, false);
                used = (used + advance) % self.room;
                i += 1;
                if i == self.blocks.len() || !self.dirty.remove(&i) && self.blocks[i].input == used
                {
                    break;
                }
            }
        }
        // Whole sheets change nothing of the flow behind them.
        for (&i, pin) in &self.pins {
            let block = &mut self.blocks[i];
            let Some(first) = block.pieces.first() else {
                continue;
            };
            let sheet = (self.index.before(i).height + first.at) / self.room;
            let sheet = sheet - Units::from(block.blank);
            let blank = (Units::from(pin.column) - sheet).rem_euclid(Units::from(pin.columns));
            let more = (blank - Units::from(block.blank)) * self.room;
            if more != 0 {
                block.blank = blank as u32;
                block.pieces.iter_mut().for_each(|piece| piece.at += more);
                block.advance += more;
                self.index.set(i, block.advance, false);
            }
        }
    }

    pub fn is_gap(&self, block: usize) -> bool {
        self.blocks[block]
            .cuts
            .as_ref()
            .is_some_and(|cuts| cuts.edges.is_empty())
    }

    pub fn count(&self) -> u32 {
        let height = self.index.total().height;
        (1 + (height - 1).max(0) / self.room).min(Units::from(u32::MAX)) as u32
    }

    /// Blocks that occupy a page, including any gap before the next block.
    pub fn blocks(&self, page: u32) -> impl Iterator<Item = usize> + use<'_> {
        let from = Units::from(page) * self.room;
        let end = from + self.room;
        let first = self.index.at(from);
        std::iter::successors(first, |i| self.index.below(*i))
            .take_while(move |i| self.index.before(*i).height < end)
    }

    /// To lay out a window, a measured block that starts after the
    /// bottom edge matters only for its break. Its glyphs may stay out.
    pub fn needed(&self, page: u32) -> impl Iterator<Item = usize> + use<'_> {
        let end = (Units::from(page) + 1) * self.room;
        self.blocks(page).filter(move |&i| {
            let block = &self.blocks[i];
            block.cuts.is_none()
                || block
                    .pieces
                    .first()
                    .is_some_and(|p| self.index.before(i).height + p.at < end)
        })
    }

    /// Measured pieces on a page. The position of each is relative to
    /// the top of its sheet's text area.
    pub(super) fn parts(&self, page: u32) -> impl Iterator<Item = (usize, Piece)> + use<'_> {
        let start = Units::from(page) * self.room;
        self.blocks(page).filter_map(move |i| {
            let top = self.index.before(i).height;
            let pieces = &self.blocks[i].pieces;
            let at = pieces.partition_point(|p| p.at + top < start);
            let mut piece = *pieces.get(at)?;
            piece.at += top - start;
            (piece.at < self.room).then_some((i, piece))
        })
    }

    /// Which page a row belongs to, and its piece on that page. When the
    /// block is prepared under an old estimate, the position is provisional.
    pub(super) fn piece(&self, block: usize, y: Units) -> (u32, Piece) {
        let own = &self.blocks[block];
        let i = own.pieces.partition_point(|p| p.end <= y);
        let mut piece = own
            .pieces
            .get(i)
            .or(own.pieces.last())
            .copied()
            .unwrap_or(Piece {
                start: 0,
                end: Units::MAX,
                source: 0,
                scale: 1.0,
                at: 0,
            });
        let at = self.index.before(block).height + piece.at;
        piece.at = at % self.room;
        ((at / self.room).min(Units::from(u32::MAX)) as u32, piece)
    }

    /// The source from the start of this sheet to the start of the next.
    pub fn source(&self, page: u32, offset: impl Fn(usize) -> usize, len: usize) -> Range<usize> {
        let at = |number| {
            let Some(i) = self.index.at(Units::from(number) * self.room) else {
                return len;
            };
            // A later page may already have a layout while the intervening
            // page does not. Never skip the first estimated block on it.
            let within = if self.blocks[i].cuts.is_some() {
                self.parts(number)
                    .next()
                    .map_or(0, |(_, p)| p.source as usize)
            } else {
                0
            };
            offset(i) + within
        };
        let start = if page == 0 { 0 } else { at(page) };
        let end = if page + 1 == self.count() {
            len
        } else {
            at(page + 1)
        };
        start..end.max(start)
    }

    /// End of the prefix a page depends on. A gap just before the next
    /// block also depends on the first line of that block.
    pub fn through(&self, page: u32) -> usize {
        let last = (Units::from(page) + 1) * self.room - 1;
        self.index.at(last).map_or(self.blocks.len(), |i| i + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::{prelude::*, test_runner::RngSeed};

    fn config() -> ProptestConfig {
        ProptestConfig {
            cases: 500,
            rng_seed: RngSeed::Fixed(0x6a_0070),
            failure_persistence: None,
            ..ProptestConfig::default()
        }
    }

    fn measure(lines: &[Units]) -> (Cuts, Units) {
        let mut height = 0;
        let mut cuts = Cuts::default();
        for (i, h) in lines.iter().enumerate() {
            cuts.edges.push((height, i as u32));
            height += h;
        }
        (cuts, height)
    }

    fn split(lines: &[Vec<Units>], room: Units) -> (Breaks, Heights) {
        let mut breaks = Breaks::new(room);
        let own = vec![Stretch::default(); lines.len()];
        breaks.reorder(lines.iter().map(|_| None), &own);
        let mut heights = Heights::new(own);
        for (i, block) in lines.iter().enumerate() {
            let (cuts, height) = measure(block);
            breaks.change(i, Some(cuts));
            heights.set(i, height, false);
        }
        breaks.refresh(&heights);
        (breaks, heights)
    }

    /// A slow reference with no pieces, tree, saved breaks or reflow.
    /// Keep just the page number and space left on that page.
    fn compare(lines: &[Vec<Units>], room: Units, breaks: &Breaks) {
        let (mut page, mut left) = (0, room);
        for (i, block) in lines.iter().enumerate() {
            let mut y = 0;
            for &h in block {
                if h > left && left < room {
                    page += 1;
                    left = room;
                }
                let (n, piece) = breaks.piece(i, y);
                assert_eq!(n, page);
                assert_eq!(piece.at + y - piece.start, room - left);
                assert_eq!(
                    piece.scale,
                    if h > room {
                        room as f32 / h as f32
                    } else {
                        1.0
                    }
                );
                assert!(piece.end >= y + h);
                assert!(breaks.parts(n).any(|part| part == (i, piece)));
                left = (left - h).max(0);
                y += h;
            }
        }
        assert_eq!(breaks.count(), page + 1);
    }

    proptest! {
        #![proptest_config(config())]

        #[test]
        fn both_a_first_break_and_a_reflow_follow_the_plain_walk(
            room in 1..120_i64, mut lines in prop::collection::vec(prop::collection::vec(1..155_i64,0..14),1..25),
            at in 0..25usize, replacement in prop::collection::vec(1..155_i64,0..15)
        ) {
            let (mut breaks,mut heights)=split(&lines,room);
            compare(&lines,room,&breaks);
            let i=at%lines.len();
            let (cuts,height)=measure(&replacement);
            lines[i]=replacement;
            breaks.change(i,Some(cuts));
            heights.set(i,height,false);
            breaks.refresh(&heights);
            compare(&lines,room,&breaks);
            lines.remove(i);
            let keep=|| (0..heights.len()).filter(|&j|j!=i);
            let reordered:Vec<_>=keep().map(|j|heights.get(j)).collect();
            breaks.reorder(keep().map(Some),&reordered);
            breaks.refresh(&Heights::new(reordered));
            compare(&lines,room,&breaks);
        }
    }

    // Each synthetic block owns 32 bytes. Each non-empty line starts
    // one byte later than its predecessor. Blanks have height but no ink.
    fn ownership(samples: &[(Vec<Units>, Units)], room: Units, breaks: &Breaks) {
        let mut pages = vec![Vec::new()];
        let mut starts = vec![0];
        let mut used = 0;
        for (i, (lines, gap)) in samples.iter().enumerate() {
            if lines.is_empty() {
                assert!(breaks.is_gap(i));
                if used != 0 {
                    used = room.min(used + gap);
                }
                continue;
            }
            for (j, &h) in lines.iter().enumerate() {
                if used > 0 && used + h > room {
                    starts.push(i * 32 + j);
                    pages.push(Vec::new());
                    used = 0;
                }
                if j == 0 || used == 0 {
                    pages.last_mut().unwrap().push((i, j, used));
                }
                used += h.min(room);
            }
        }
        let len = samples.len() * 32;
        starts.push(len);
        assert_eq!(breaks.count() as usize, pages.len());
        for (n, expect) in pages.into_iter().enumerate() {
            let range = breaks.source(n as u32, |i| i * 32, len);
            assert_eq!(range, starts[n]..starts[n + 1]);
            let actual = breaks
                .parts(n as u32)
                .map(|(i, p)| (i, p.source as usize, p.at))
                .collect::<Vec<_>>();
            assert_eq!(actual, expect);
        }
    }

    proptest! {
        #![proptest_config(config())]

        #[test]
        fn positive_gaps_own_no_pieces_after_insert_and_reorder(
            room in 1..64_i64,
            mut samples in prop::collection::vec(
                (prop::collection::vec(1..90_i64, 0..5), 1..100_i64), 1..32),
            at in 0..32usize,
        ) {
            let mut breaks = Breaks::new(room);
            let mut entries = samples.iter().map(|(lines, gap)| Stretch {
                height: if lines.is_empty() { *gap } else { lines.iter().sum() },
                ..Stretch::default()
            }).collect::<Vec<_>>();
            breaks.reorder(samples.iter().map(|_| None), &entries);
            for (i, (lines, _)) in samples.iter().enumerate() {
                if !lines.is_empty() {
                    breaks.change(i, Some(measure(lines).0));
                }
            }
            breaks.refresh(&Heights::new(entries.clone()));
            ownership(&samples, room, &breaks);

            let i = at % (entries.len() + 1);
            samples.insert(i, (vec![], room + 1));
            entries.insert(i, Stretch { height: room + 1, ..Stretch::default() });
            let old = (0..i).map(Some).chain([None]).chain((i..entries.len() - 1).map(Some));
            breaks.reorder(old, &entries);
            ownership(&samples, room, &breaks);

            samples.reverse();
            entries.reverse();
            breaks.reorder((0..entries.len()).rev().map(Some), &entries);
            ownership(&samples, room, &breaks);
        }
    }

    /// Every piece of these blocks: its sheet, and what is on it.
    fn places(breaks: &Breaks, blocks: &Range<usize>) -> Vec<(Units, Piece)> {
        let mut all = Vec::new();
        for i in blocks.clone() {
            let top = breaks.index.before(i).height;
            for piece in &breaks.blocks[i].pieces {
                let at = top + piece.at;
                let on = Piece {
                    at: at % breaks.room,
                    ..*piece
                };
                all.push((at / breaks.room, on));
            }
        }
        all
    }

    proptest! {
        #![proptest_config(config())]

        #[test]
        fn pinned_blocks_stay_while_the_ones_before_change(
            room in 1..120_i64, columns in 1..4_u32,
            mut lines in prop::collection::vec(prop::collection::vec(1..155_i64, 0..9), 2..25),
            (from, long) in (1..24usize, 1..6usize),
            changes in prop::collection::vec(
                (0..24usize, prop::collection::vec(1..155_i64, 0..15)), 1..6),
        ) {
            let (mut breaks, mut heights) = split(&lines, room);
            let from = 1 + from % (lines.len() - 1);
            let held = from..lines.len().min(from + long);
            let before = places(&breaks, &held);
            let has_rows = breaks.count() > columns;
            for i in held.clone() {
                breaks.pin(i, columns);
            }
            for (at, new) in changes {
                let i = at % from;
                let (cuts, height) = measure(&new);
                lines[i] = new;
                breaks.change(i, Some(cuts));
                heights.set(i, height, false);
                breaks.refresh(&heights);
                let after = places(&breaks, &held);
                let by = after.first().map_or(0, |new| new.0 - before[0].0);
                let moved: Vec<_> = before.iter().map(|(n, piece)| (n + by, *piece)).collect();
                prop_assert_eq!(&after, &moved);
                if has_rows {
                    prop_assert_eq!(by % Units::from(columns), 0);
                }
                // What stands before them is all there, and never on them.
                let all = places(&breaks, &(0..held.end));
                let at = |(n, piece): &(Units, Piece)| (*n, piece.at);
                prop_assert!(all.windows(2).all(|two| at(&two[0]) < at(&two[1])));
                let end = breaks.index.before(from).height;
                let blank = after.first().map_or(0, |new| new.0 - end / room);
                prop_assert!((0..=Units::from(columns)).contains(&blank));
            }
            breaks.release();
            breaks.refresh(&heights);
            compare(&lines, room, &breaks);
        }
    }

    #[test]
    fn the_same_space_left_stops_reflow_even_if_the_page_number_changed() {
        let mut lines = vec![vec![5, 5]; 80];
        let (mut breaks, mut heights) = split(&lines, 10);
        let before = breaks.work;
        lines[8] = vec![6, 4, 6, 4];
        let (cuts, height) = measure(&lines[8]);
        heights.set(8, height, false);
        breaks.change(8, Some(cuts));
        breaks.refresh(&heights);
        assert_eq!(breaks.work - before, 1);
        assert_eq!(breaks.count(), 81);
        compare(&lines, 10, &breaks);
        // Removing two complete pages changes no input of a surviving block.
        let before = breaks.work;
        lines.remove(8);
        let keep = || (0..heights.len()).filter(|&i| i != 8);
        let rest: Vec<_> = keep().map(|i| heights.get(i)).collect();
        breaks.reorder(keep().map(Some), &rest);
        breaks.refresh(&Heights::new(rest));
        assert_eq!(breaks.work, before);
        compare(&lines, 10, &breaks);
    }
}
