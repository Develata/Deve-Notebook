//! Text to rows of glyphs.
//!
//! A *unit* is a stretch of displayed text that ends hard: a source line, a
//! paragraph that flows, a cell. `shape` turns it into clusters with a width,
//! and `rows` breaks these into rows and brings each row into visual order. A
//! formula or another object is a cluster like any other, whose width is known.

mod rows;
mod shape;
pub(crate) use shape::is_blank;
#[cfg(test)]
pub(crate) mod tests;

use std::ops::Range;

use crate::{
    fonts::{FaceId, Fonts, WantedId},
    source::model::Align,
};

/// The character that stands for an object in the displayed text.
pub(crate) const OBJECT: char = '\u{fffc}';

/// What a stretch of text is, as bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Style(pub u8);

impl Style {
    pub const CODE: Self = Self(1);
    pub const STRIKE: Self = Self(2);
    pub const LINK: Self = Self(4);
    /// Syntax and what is only source.
    pub const FAINT: Self = Self(8);
    pub const ERROR: Self = Self(16);
    pub const STRONG: Self = Self(32);
    pub const SLANTED: Self = Self(64);
    /// A small number above the line.
    pub const RAISED: Self = Self(128);

    pub fn has(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    #[must_use]
    pub fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// A stretch of a unit in one look. It ends where the next one starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Run {
    pub start: u32,
    pub wanted: WantedId,
    pub size: f32,
    /// How far the text stands above the baseline.
    pub raise: f32,
    pub style: Style,
}

/// An object in a unit: where its character is, and how wide it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Extent {
    pub at: u32,
    pub width: f32,
}

/// One unit. Offsets are bytes from its start.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Unit<'a> {
    /// Without a line ending.
    pub text: &'a str,
    /// Ascending. The first one starts at 0.
    pub runs: &'a [Run],
    /// Ascending, each at an [`OBJECT`].
    pub objects: &'a [Extent],
}

/// Where the rows of a unit go.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Space {
    /// What is added to every offset in the result.
    pub at: u32,
    pub left: f64,
    pub width: f32,
    pub align: Align,
    /// The distance of the tab stops. Greater than 0.
    pub tab: f32,
    /// So many bytes at the start stand at the left of the text, as far as they
    /// have room there.
    pub hang: u32,
    pub beside: f32,
    /// So far beyond the text blanks at the end of a row can stand.
    pub behind: f32,
}

/// A glyph in its place. `x` is from the left edge of the text, `y` up from the
/// baseline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glyph {
    pub face: FaceId,
    /// 0 for a character that no face has. It is shown as a box.
    pub id: u16,
    pub weight: u16,
    pub embolden: bool,
    pub slant: bool,
    pub style: Style,
    pub size: f32,
    pub x: f32,
    pub y: f32,
}

/// A grapheme in its place. It ends in the text where the next one of its row
/// starts, or with the row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cell {
    pub start: u32,
    pub left: f32,
    pub right: f32,
    /// Resolved bidi level after wrapping, including trailing blanks.
    pub level: u8,
}

impl Cell {
    pub fn rtl(&self) -> bool {
        self.level % 2 == 1
    }

    /// The very ordering used for placement. All cells of one cluster
    /// share its level, so every reversal keeps them together and their
    /// order inside the cluster reverses exactly for an odd level.
    pub fn visual_order(cells: &[Cell]) -> Vec<usize> {
        let levels: Vec<_> = cells.iter().map(|c| c.level).collect();
        let mut order = Vec::new();
        rows::in_sight(&levels, &mut order);
        order
    }

    /// The edge at its end in the text, or at its start.
    pub fn edge(&self, end: bool) -> f32 {
        if end == self.rtl() {
            self.left
        } else {
            self.right
        }
    }
}

/// An object in its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed {
    /// Its number among those of the unit.
    pub object: u32,
    pub x: f32,
}

/// One row of a unit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    /// What it displays: ascending over all rows. The blanks at its end belong
    /// to it.
    pub text: Range<u32>,
    pub cells: Range<u32>,
    pub glyphs: Range<u32>,
    pub objects: Range<u32>,
    /// Where its content begins and ends, without the blanks at its end.
    pub left: f32,
    pub right: f32,
    /// The direction of the unit.
    pub rtl: bool,
    /// The unit goes on in the next row.
    pub soft: bool,
}

/// Rows with what is in them.
///
/// **Invariants:** the rows of a unit follow each other and cover its text, and
/// the cells of a row cover its text in ascending order. A row has no cell only
/// if its unit is empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Sheet {
    pub rows: Vec<Row>,
    pub cells: Vec<Cell>,
    pub glyphs: Vec<Glyph>,
    pub objects: Vec<Placed>,
}

/// How wide a unit has to be.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Needs {
    /// For its longest word. An object is a word.
    pub least: f32,
    /// To be one row, without the blanks at its end.
    pub most: f32,
}

/// A unit whose parts have a width.
#[derive(Clone, Debug)]
pub(crate) struct Shaped(shape::Shaped);

/// O(n) for a unit of n bytes, with one lookup of a face for each character.
pub(crate) fn shape(fonts: &mut Fonts, unit: &Unit<'_>) -> Shaped {
    Shaped(shape::shape(fonts, unit))
}

impl Shaped {
    /// Without what hangs. A row that is as wide as one of the two has room for
    /// it. O(clusters).
    pub fn needs(&self, hang: u32, tab: f32) -> Needs {
        rows::needs(&self.0, hang, tab)
    }

    /// Gives an object, by its number in the unit, another width. O(clusters).
    pub fn resize(&mut self, object: u32, width: f32) {
        let mut clusters = self.0.clusters.iter_mut();
        if let Some(cluster) = clusters.find(|c| c.kind == shape::Kind::Object(object)) {
            cluster.width = width;
        }
    }

    /// Adds the rows of the unit to `out`. There is at least one.
    ///
    /// Every row takes at least one cluster. So one that is wider than the text,
    /// as in a text without width, stands out of it.
    ///
    /// A text from right to left does not hang. O(clusters), with the number of
    /// levels of direction as a factor.
    pub fn place(mut self, room: &Space, out: &mut Sheet) {
        let shaped = &mut self.0;
        let beside = match shaped.rtl {
            true => 0.0,
            false => (rows::up_to(shaped, room.hang, room.tab) as f32).min(room.beside),
        };
        let rows = rows::fill(shaped, room.width, beside, room.tab);
        rows::place(shaped, &rows, beside, room, out);
    }

    /// Adds the unit to `out` as one row that begins at 0, and gives the width of
    /// all of it and the width of the row, both rounded up. Blanks at the end count.
    ///
    /// What is wider than `width` is cut between two clusters, and `mark` stands
    /// behind it, as a row of its own in `out`. If there is no room for the mark
    /// either, there is no row. No cell stands out of `width`. O(clusters), as for
    /// [`Shaped::place`].
    pub fn place_in_one(
        mut self,
        width: f32,
        tab: f32,
        mark: impl FnOnce() -> Self,
        out: &mut Sheet,
    ) -> [f32; 2] {
        let from = |left| Space {
            at: 0,
            left,
            width: f32::INFINITY,
            align: Align::Left,
            tab,
            hang: 0,
            beside: 0.0,
            behind: 0.0,
        };
        // Not less, so that all of it has room in the width that is given here.
        let up = |sum: f64| match sum as f32 {
            near if f64::from(near) < sum => near.next_up(),
            near => near,
        };
        let width = f64::from(width);
        let shaped = &mut self.0;
        let all = rows::before(shaped, 0.0, f64::INFINITY, tab);
        let whole = up(all.width);
        if all.width <= width {
            rows::place(shaped, &[all], 0.0, &from(0.0), out);
            return [whole, whole];
        }
        let mark = mark();
        let end = rows::up_to(&mark.0, u32::MAX, tab);
        if end > width {
            return [whole, 0.0];
        }
        let part = rows::before(shaped, end, width, tab);
        let drawn = up(part.width + end);
        // The mark has the direction of the unit, and nothing has a lower level.
        // So it stands at the outer end, whatever is before it.
        let (left, behind) = match shaped.rtl {
            true => (end, 0.0),
            false => (0.0, part.width),
        };
        rows::place(shaped, &[part], 0.0, &from(left), out);
        mark.place(&from(behind), out);
        [whole, drawn]
    }
}
