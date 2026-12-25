//! Text to rows of glyphs.
//!
//! A *unit* is a stretch of displayed text that ends hard: a source line, a
//! paragraph that flows, a cell. `shape` turns it into clusters with a width,
//! and `rows` breaks these into rows and brings each row into visual order. A
//! formula or another object is a cluster like any other, whose width is known.

mod rows;
mod shape;
#[cfg(test)]
pub(crate) mod tests;

use std::ops::Range;

use crate::fonts::{FaceId, Fonts, WantedId};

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
    /// What is added to every offset in the result.
    pub at: u32,
    /// What is added to every place in the result.
    pub left: f32,
    /// Without a line ending.
    pub text: &'a str,
    /// Ascending. The first one starts at 0.
    pub runs: &'a [Run],
    /// Ascending, each at an [`OBJECT`].
    pub objects: &'a [Extent],
    /// The distance of the tab stops. Greater than 0.
    pub tab: f32,
    /// So many bytes at the start stand at the left of `left`, as far as they
    /// have room.
    pub hang: u32,
    pub room: f32,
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
    /// It is read from right to left.
    pub rtl: bool,
}

impl Cell {
    /// The edge at its end in the text, or at its start.
    pub fn edge(&self, end: bool) -> f32 {
        if end == self.rtl {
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

/// Adds the rows of `unit` in a text of `width` to `out`. There is at least one.
///
/// O(n) for a unit of n bytes, with the number of levels of direction as a
/// factor, and one lookup of a face for each character.
///
/// Every row takes at least one cluster. So one that is wider than the text, as
/// in a text without width, stands out of it.
///
/// A text from right to left does not hang.
pub(crate) fn lay_out(fonts: &mut Fonts, unit: &Unit<'_>, width: f32, out: &mut Sheet) {
    let mut shaped = shape::shape(fonts, unit);
    let beside = match shaped.rtl {
        true => 0.0,
        false => rows::up_to(&shaped, unit.hang, unit.tab).min(unit.room),
    };
    let rows = rows::fill(&mut shaped, width, beside, unit.tab);
    rows::place(&shaped, &rows, width, beside, unit, out);
}
