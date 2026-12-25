//! The columns of a table, and the way from a place on screen to a row of text.
//!
//! In every other block the rows of text stand one below the other. In a table
//! they stand in its cells, and a point has to find the cell first. The methods
//! of [`Laid`] here are all that knows the difference.

use std::ops::Range;

use crate::{
    block::{Laid, Units},
    text::Needs,
};

/// Where the cells of a table are.
///
/// **Invariants:** `cells` has one entry for each column and each of `bands`, and
/// together they cover the rows of text in ascending order. The first cell of a
/// band has at least one row.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Grid {
    /// From left to right, one more than there are columns.
    pub edges: Vec<f32>,
    /// The rows of the table. Each begins where the one before it ends.
    pub bands: Vec<Range<Units>>,
    /// The rows of text in each cell. None in one that the source does not have.
    pub cells: Vec<Range<u32>>,
}

impl Grid {
    fn columns(&self) -> usize {
        self.edges.len() - 1
    }

    fn band(&self, band: usize) -> &[Range<u32>] {
        &self.cells[band * self.columns()..][..self.columns()]
    }

    /// The rows of text in the cell at `x`, or in the next one at its left that
    /// has some.
    fn cell(&self, band: usize, x: f32) -> Range<usize> {
        let inner = &self.edges[1..self.columns()];
        let column = inner.partition_point(|edge| *edge <= x);
        let mut cells = self.band(band)[..=column].iter().rev();
        let cell = cells.find(|rows| !rows.is_empty());
        let cell = cell.cloned().unwrap_or_default();
        cell.start as usize..cell.end as usize
    }
}

impl Laid {
    /// The row of text at a point, or the nearest one by its height. There is
    /// one. O(log rows).
    pub fn row_at(&self, x: f32, y: Units) -> usize {
        let rows = match &self.grid {
            None => 0..self.lines.len(),
            Some(grid) => {
                let next = grid.bands.partition_point(|band| band.start <= y);
                grid.cell(next.saturating_sub(1), x)
            }
        };
        let above = self.lines[rows.clone()].partition_point(|line| line.top <= y);
        rows.start + above.saturating_sub(1)
    }

    /// The row of text that a caret at `x` comes to from `row`, if it does not
    /// leave the block. O(log cells + columns).
    pub fn next_row(&self, row: usize, x: f32, is_down: bool) -> Option<usize> {
        let next = |row: usize, rows: Range<usize>| {
            let next = if is_down {
                Some(row + 1)
            } else {
                row.checked_sub(1)
            };
            next.filter(|next| rows.contains(next))
        };
        let Some(grid) = &self.grid else {
            return next(row, 0..self.lines.len());
        };
        let cell = grid.cells.partition_point(|rows| rows.end as usize <= row);
        let own = &grid.cells[cell];
        let within = next(row, own.start as usize..own.end as usize);
        within.or_else(|| {
            let band = next(cell / grid.columns(), 0..grid.bands.len())?;
            let rows = grid.cell(band, x);
            Some(if is_down { rows.start } else { rows.end - 1 })
        })
    }

    /// The first row of text that a caret at `x` meets from above, or from below.
    /// There is one.
    pub fn outer_row(&self, x: f32, from_above: bool) -> usize {
        let rows = match &self.grid {
            None => 0..self.lines.len(),
            Some(grid) if from_above => grid.cell(0, x),
            Some(grid) => grid.cell(grid.bands.len() - 1, x),
        };
        if from_above { rows.start } else { rows.end - 1 }
    }

    /// The rows of text of which a part lies in `part`, in the order of the text.
    /// O(log rows), and in a table also O(rows in the bands there).
    pub fn rows_in(&self, part: Range<Units>) -> impl Iterator<Item = usize> + use<'_> {
        let is_in = move |top: Units, end: Units| top < part.end && end > part.start;
        let lines = &self.lines;
        let rows = match &self.grid {
            None => {
                let from = lines.partition_point(|l| l.top + l.height <= part.start);
                from..lines.partition_point(|l| l.top < part.end).max(from)
            }
            Some(grid) => {
                let from = grid.bands.partition_point(|band| band.end <= part.start);
                let to = grid.bands.partition_point(|band| band.start < part.end);
                let edge = |band: usize| match grid.cells.get(band * grid.columns()) {
                    Some(rows) => rows.start as usize,
                    None => lines.len(),
                };
                edge(from)..edge(to.max(from))
            }
        };
        rows.filter(move |row| is_in(lines[*row].top, lines[*row].top + lines[*row].height))
    }
}

/// The widths of columns that need `needs`, in a table that has `room` for them.
/// O(n log n).
///
/// Together they are not wider than `room`, but for rounding. If the longest words
/// fit, no column is narrower than its longest one, and the columns that are wider
/// than that and do not get all they want have one width. If they do not fit, the
/// same goes for the words.
pub(crate) fn columns(needs: &[Needs], room: f32) -> Vec<f32> {
    let least: f32 = needs.iter().map(|n| n.least).sum();
    let ends = |n: &Needs| match least < room {
        true => (n.least, n.most),
        false => (0.0, n.least),
    };
    let ends: Vec<_> = needs.iter().map(ends).collect();
    let level = level(&ends, room);
    let widths = ends
        .iter()
        .map(|(least, most)| level.min(*most).max(*least));
    widths.collect()
}

/// The greatest number with which the lengths, each cut to it but not below its
/// first end, are `room` together. If they need less, one that cuts none. The first
/// ends need less than `room` together, or are 0.
fn level(ends: &[(f32, f32)], room: f32) -> f32 {
    // From one of these to the next the sum grows evenly.
    let edges = ends
        .iter()
        .flat_map(|(least, most)| [(*least, 1.0), (*most, -1.0)]);
    let mut edges: Vec<(f32, f32)> = edges.collect();
    edges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut sum: f32 = ends.iter().map(|e| e.0).sum();
    let (mut at, mut growing) = (0.0, 0.0);
    for (edge, change) in edges {
        let next = sum + growing * (edge - at);
        if next > room && growing > 0.0 {
            return at + (room - sum).max(0.0) / growing;
        }
        (sum, at) = (next, edge);
        growing += change;
    }
    f32::INFINITY
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::source::tests::runner;

    fn widths(needs: &[(f32, f32)], room: f32) -> Vec<f32> {
        let needs = needs.iter().map(|(least, most)| Needs {
            least: *least,
            most: *most,
        });
        columns(&needs.collect::<Vec<_>>(), room)
    }

    #[test]
    fn the_widest_columns_give_way() {
        let needs = [(10.0, 20.0), (10.0, 90.0), (30.0, 50.0)];
        assert_eq!(widths(&needs, 160.0), [20.0, 90.0, 50.0]);
        assert_eq!(widths(&needs, 500.0), [20.0, 90.0, 50.0]);
        assert_eq!(widths(&needs, 150.0), [20.0, 80.0, 50.0]);
        assert_eq!(widths(&needs, 100.0), [20.0, 40.0, 40.0]);
        // The third one keeps its word.
        assert_eq!(widths(&needs, 74.0), [20.0, 24.0, 30.0]);
        assert_eq!(widths(&needs, 60.0), [15.0, 15.0, 30.0]);
        // Now the words do not fit.
        assert_eq!(widths(&needs, 50.0), [10.0, 10.0, 30.0]);
        assert_eq!(widths(&needs, 40.0), [10.0, 10.0, 20.0]);
        assert_eq!(widths(&needs, 15.0), [5.0; 3]);
        assert_eq!(widths(&needs, 0.0), [0.0; 3]);
        assert_eq!(widths(&[(0.0, 0.0)], 0.0), [0.0]);
    }

    /// Against a search for the level by halving.
    #[test]
    fn the_level_is_the_one() {
        let need = (0u16..200, 0u16..400);
        let input = (prop::collection::vec(need, 1..8), 0u16..900);
        let run = runner(0x6a_0055, 2_000).run(&input, |(needs, room)| {
            let room = f32::from(room);
            let needs = needs
                .iter()
                .map(|(least, more)| (f32::from(*least), f32::from(least + more)));
            let needs: Vec<_> = needs.collect();
            let words: f32 = needs.iter().map(|n| n.0).sum();
            let ends: Vec<_> = match words < room {
                true => needs.clone(),
                false => needs.iter().map(|n| (0.0, n.0)).collect(),
            };
            let at = |level: f32| -> Vec<f32> {
                let ends = ends.iter();
                ends.map(|(least, most)| level.min(*most).max(*least))
                    .collect()
            };
            let (mut low, mut high) = (0.0, 1_000.0);
            for _ in 0..60 {
                let middle = f32::midpoint(low, high);
                match at(middle).iter().sum::<f32>() <= room {
                    true => low = middle,
                    false => high = middle,
                }
            }
            let found = widths(&needs, room);
            for (a, b) in found.iter().zip(at(low)) {
                prop_assert!(
                    (a - b).abs() < 0.01,
                    "{:?} {:?} {:?}",
                    needs,
                    found,
                    at(low)
                );
            }
            Ok(())
        });
        run.unwrap();
    }
}
