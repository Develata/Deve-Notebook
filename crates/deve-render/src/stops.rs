//! The places for a caret in one block that is laid out.
//!
//! A *stop* is a boundary between two graphemes of the displayed text that does
//! not lie inside of a replacement. It is given as an offset in that text. Where
//! two rows, or two units, meet in one stop, the side says which of them is
//! meant.

use std::ops::Range;

use crate::{
    block::Laid,
    changes::{Affinity, Pos},
    text::{Cell, Row},
};

/// A stop, and on which side of it something is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stop {
    pub at: u32,
    pub side: Affinity,
}

/// The last of `ranges` that `stop` touches, or the one before if they meet
/// there and its side is `Before`. One of them touches it.
fn touched<T>(ranges: &[T], range: impl Fn(&T) -> &Range<u32>, stop: Stop) -> usize {
    let next = ranges.partition_point(|r| range(r).start <= stop.at);
    let last = next.saturating_sub(1);
    let meets = last > 0
        && range(&ranges[last]).start == stop.at
        && range(&ranges[last - 1]).end == stop.at;
    match meets && stop.side == Affinity::Before {
        true => last - 1,
        false => last,
    }
}

impl Laid {
    /// The row that a stop is in.
    pub fn row_of(&self, stop: Stop) -> usize {
        touched(&self.sheet.rows, |r| &r.text, stop)
    }

    /// The row that is so many above the one that a stop is in, but not above the
    /// replacement that ends at the stop.
    pub fn row_above(&self, stop: Stop, above: usize) -> usize {
        let row = self.row_of(stop);
        if above == 0 {
            return row;
        }
        let start = self.before(stop.at);
        let first = start.map_or(0, |start| self.row_of(start));
        row.saturating_sub(above).max(first.min(row))
    }

    /// The unit that a stop is in.
    pub fn unit_of(&self, stop: Stop) -> usize {
        touched(&self.shown.units, |u| &u.shown, stop)
    }

    pub fn first(&self) -> Option<Stop> {
        self.shown.units.first().map(|_| Stop {
            at: 0,
            side: Affinity::After,
        })
    }

    pub fn last(&self) -> Option<Stop> {
        self.shown.units.last().map(|unit| Stop {
            at: unit.shown.end,
            side: Affinity::Before,
        })
    }

    /// The first and the last stop of a row. If the row cuts a replacement, one
    /// of them can lie in another row, and both can be one.
    pub fn row_ends(&self, row: usize) -> [Stop; 2] {
        let text = &self.sheet.rows[row].text;
        let ends = [(text.start, Affinity::After), (text.end, Affinity::Before)];
        ends.map(|(edge, inwards)| {
            let at = self.nearest(edge, inwards);
            // At the other end of the row, the other side is the one in it.
            let side = match (inwards, at != edge) {
                (Affinity::After, true) if at == text.end => Affinity::Before,
                (Affinity::Before, true) if at == text.start => Affinity::After,
                _ => inwards,
            };
            Stop { at, side }
        })
    }

    /// The stops around all that a row shows, also a part of. If it cuts a
    /// replacement, they are in other rows.
    pub fn row_around(&self, row: usize) -> [Stop; 2] {
        let text = &self.sheet.rows[row].text;
        let start = Stop {
            at: self.nearest(text.start, Affinity::Before),
            side: Affinity::After,
        };
        let end = Stop {
            at: self.nearest(text.end, Affinity::After),
            side: Affinity::Before,
        };
        [start, end]
    }

    /// The last stop of the unit that a stop is in, or the first one.
    pub fn end(&self, stop: Stop, is_last: bool) -> Stop {
        let unit = &self.shown.units[self.unit_of(stop)].shown;
        match is_last {
            true => Stop {
                at: unit.end,
                side: Affinity::Before,
            },
            false => Stop {
                at: unit.start,
                side: Affinity::After,
            },
        }
    }

    /// The names of the stops around a part of the text of a unit: of the last one
    /// at or before its start, and of the first one at or after its end.
    pub fn around(&self, unit: usize, part: &Range<u32>) -> [Pos; 2] {
        let start = self.nearest(part.start, Affinity::Before);
        let end = self.nearest(part.end, Affinity::After);
        [
            self.shown.name(unit, start, Affinity::After),
            self.shown.name(unit, end, Affinity::Before),
        ]
    }

    /// Its name in the source, from the start of the block.
    pub fn name(&self, stop: Stop) -> Pos {
        self.shown.name(self.unit_of(stop), stop.at, stop.side)
    }

    /// The stop for a place in the source of the block: with `Before` the
    /// nearest one at or before it, and with `After` at or after it.
    pub fn stop(&self, at: Pos) -> Stop {
        let shown = self.shown.place(at.offset as u32, at.affinity);
        Stop {
            at: self.nearest(shown, at.affinity),
            side: at.affinity,
        }
    }

    fn is_boundary(&self, at: u32) -> bool {
        let cells = &self.sheet.cells;
        cells.binary_search_by_key(&at, |c| c.start).is_ok()
            || (self.shown.units)
                .binary_search_by_key(&at, |u| u.shown.end)
                .is_ok()
    }

    fn is_stop(&self, at: u32) -> bool {
        self.is_boundary(at) && self.shown.whole_around(at).is_none()
    }

    fn nearest(&self, mut at: u32, side: Affinity) -> u32 {
        while !self.is_stop(at) {
            let next = match side {
                Affinity::Before => self.boundary_before(at),
                Affinity::After => self.boundary_after(at),
            };
            // The first and the last boundary are stops.
            let Some(next) = next else { break };
            at = next;
        }
        at
    }

    fn boundary_after(&self, at: u32) -> Option<u32> {
        let cells = &self.sheet.cells;
        let cell = cells.get(cells.partition_point(|c| c.start <= at));
        let units = &self.shown.units;
        let unit = units.get(units.partition_point(|u| u.shown.end <= at));
        let unit = unit.map(|u| match u.shown.start > at {
            true => u.shown.start,
            false => u.shown.end,
        });
        cell.map(|c| c.start).into_iter().chain(unit).min()
    }

    fn boundary_before(&self, at: u32) -> Option<u32> {
        let cells = &self.sheet.cells;
        let cell = cells.partition_point(|c| c.start < at).checked_sub(1);
        let units = &self.shown.units;
        let unit = units.partition_point(|u| u.shown.start < at).checked_sub(1);
        let unit = unit.map(|u| match units[u].shown.end < at {
            true => units[u].shown.end,
            false => units[u].shown.start,
        });
        cell.map(|c| cells[c].start).into_iter().chain(unit).max()
    }

    /// The next stop in the text.
    pub fn after(&self, at: u32) -> Option<Stop> {
        let next = self.boundary_after(at)?;
        Some(Stop {
            at: self.nearest(next, Affinity::After),
            side: Affinity::Before,
        })
    }

    /// The last stop before it in the text.
    pub fn before(&self, at: u32) -> Option<Stop> {
        let next = self.boundary_before(at)?;
        Some(Stop {
            at: self.nearest(next, Affinity::Before),
            side: Affinity::After,
        })
    }

    pub fn cells(&self, row: usize) -> &[Cell] {
        let cells = &self.sheet.rows[row].cells;
        &self.sheet.cells[cells.start as usize..cells.end as usize]
    }

    /// The spans of the cells that begin in `shown` in one row, in visual
    /// order. A mark, a selection and the background of code all need the
    /// same joins, also where the text changes direction.
    pub fn spans(&self, row: usize, shown: &Range<u32>, parts: &mut Vec<(f32, f32)>) {
        let cells = self.cells(row);
        let from = cells.partition_point(|c| c.start < shown.start);
        let to = cells.partition_point(|c| c.start < shown.end);
        let selected = cells[from..to.max(from)].iter();
        parts.clear();
        parts.extend(selected.map(|cell| (cell.left, cell.right)));
        parts.sort_by(|a, b| a.0.total_cmp(&b.0));
        parts.dedup_by(|next, last| {
            let meets = next.0 <= last.1;
            if meets {
                last.1 = last.1.max(next.1);
            }
            meets
        });
    }

    /// Where cell `cell` of a row ends in the text.
    pub fn cell_end(&self, row: usize, cell: usize) -> u32 {
        let next = self.cells(row).get(cell + 1);
        next.map_or(self.sheet.rows[row].text.end, |c| c.start)
    }

    /// The cell that a stop is at, and whether at the end of it in the text.
    /// `None` in an empty row.
    fn cell_of(&self, row: usize, stop: Stop) -> Option<(usize, bool)> {
        let Row { text, .. } = &self.sheet.rows[row];
        if text.is_empty() {
            return None;
        }
        let is_end = match stop.side {
            Affinity::Before => stop.at > text.start,
            Affinity::After => stop.at >= text.end,
        };
        let cells = self.cells(row);
        let next = match is_end {
            true => cells.partition_point(|c| c.start < stop.at),
            false => cells.partition_point(|c| c.start <= stop.at),
        };
        Some((next.saturating_sub(1), is_end))
    }

    /// Where a caret stands, from the left edge of the text area.
    pub fn x_of(&self, stop: Stop) -> f32 {
        let row = self.row_of(stop);
        match self.cell_of(row, stop) {
            Some((cell, is_end)) => self.cells(row)[cell].edge(is_end),
            None => self.sheet.rows[row].left,
        }
    }

    /// The nearest stop to `x` in a row, and the cell there.
    ///
    /// It is on the side of the cell that is hit. O(cells of the row).
    pub fn hit(&self, row: usize, x: f32) -> (Stop, Option<usize>) {
        let cells = self.cells(row);
        // Far from the row, the distances to all cells would be the same number.
        let left = cells.iter().map(|c| c.left).fold(f32::INFINITY, f32::min);
        let right = cells.iter().map(|c| c.right).fold(left, f32::max);
        let x = x.max(left).min(right);
        let away = |cell: &Cell| (cell.left - x).max(x - cell.right).max(0.0);
        // Of a letter and a sign without width at its edge, the letter.
        let order = |a: &Cell, b: &Cell| {
            let wide = |c: &Cell| c.left - c.right;
            away(a)
                .total_cmp(&away(b))
                .then(wide(a).total_cmp(&wide(b)))
        };
        let Some((i, cell)) = cells.iter().enumerate().min_by(|a, b| order(a.1, b.1)) else {
            let stop = Stop {
                at: self.sheet.rows[row].text.start,
                side: Affinity::After,
            };
            return (stop, None);
        };
        // A replacement is one piece, also if it has several cells.
        let end = self.cell_end(row, i);
        let inside = [cell.start, end];
        let whole = inside.iter().find_map(|at| self.shown.whole_around(*at));
        let range = whole.unwrap_or(cell.start..end);
        let parts = cells.iter().filter(|c| range.contains(&c.start));
        let (left, right) = parts.fold((cell.left, cell.right), |(left, right), c| {
            (left.min(c.left), right.max(c.right))
        });
        let is_right = x >= f32::midpoint(left, right);
        // It goes the way that it begins, whatever is inside of it.
        let first = cells.iter().find(|c| range.contains(&c.start));
        let rtl = first.unwrap_or(cell).rtl();
        // One that goes on in another row has only one end in this one.
        let text = &self.sheet.rows[row].text;
        let is_end = match (range.start >= text.start, range.end <= text.end) {
            (true, false) => false,
            (false, true) => true,
            _ => is_right != rtl,
        };
        let stop = match is_end {
            true => Stop {
                at: self.nearest(range.end, Affinity::After),
                side: Affinity::Before,
            },
            false => Stop {
                at: self.nearest(range.start, Affinity::Before),
                side: Affinity::After,
            },
        };
        (stop, Some(i))
    }

    /// The next stop of a row to the right, or to the left. `None` if the caret
    /// leaves the row. Without `from`, it enters the row from the other side.
    ///
    /// Ordering takes O(n) per bidi level and O(n) scratch for n cells.
    pub fn beside(&self, row: usize, from: Option<Stop>, to_right: bool) -> Option<Stop> {
        let cells = self.cells(row);
        // Equal coordinates do not determine the order of zero-width cells.
        let mut order = Cell::visual_order(cells);
        // How many cells are at the left of the caret.
        let place = |stop| {
            let (cell, is_end) = self.cell_of(row, stop)?;
            let at = order.iter().position(|c| *c == cell)?;
            Some(at + usize::from(is_end != cells[cell].rtl()))
        };
        let left = match from {
            Some(stop) => place(stop)?,
            None if to_right => 0,
            None => order.len(),
        };
        let crossed = match to_right {
            true => &order[left..],
            false => {
                order[..left].reverse();
                &order[..left]
            }
        };
        let stops = crossed.iter().map(|&cell| {
            // Behind it in the text, or before it.
            match to_right != cells[cell].rtl() {
                true => Stop {
                    at: self.cell_end(row, cell),
                    side: Affinity::Before,
                },
                false => Stop {
                    at: cells[cell].start,
                    side: Affinity::After,
                },
            }
        });
        let mut stops = stops.filter(|stop| self.is_stop(stop.at));
        stops.next()
    }
}
