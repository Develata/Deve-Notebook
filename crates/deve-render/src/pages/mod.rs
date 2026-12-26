//! The choice of paper, and the map from a part of a block to the screen.

mod breaks;
mod run;
mod sheets;

use crate::{
    Length, Point, Rect, Size,
    block::{Units, length, units},
};
use std::ops::Range;

pub(crate) use breaks::Cuts;
#[cfg(test)]
pub(crate) use run::Extent;
pub(crate) use run::{Climb, Fill, Sheet, Start};
pub(crate) use sheets::Sheets;

/// How to arrange a document, in any of the three modes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Flow {
    /// One column that follows the viewport width.
    #[default]
    Scroll,
    /// Fixed sheets in rows, from left to right and top to bottom.
    Pages(Paper),
}

/// The space around the text on one unzoomed sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Margins {
    /// Above.
    pub top: Length,
    /// Below.
    pub bottom: Length,
    /// At the left.
    pub left: Length,
    /// At the right.
    pub right: Length,
}

/// Fixed paper and its arrangement. Only the size and margins affect breaking.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    size: Size,
    margins: Margins,
    columns: u32,
    gap: Length,
    zoom: f32,
}

impl Paper {
    /// Paper with room for text and at least one column. The height of
    /// its text area must reach 1/64, the unit of layout. Zoom is a positive
    /// [`Length`]. The gap is measured on the screen.
    #[must_use]
    pub fn new(size: Size, margins: Margins, columns: u32, gap: Length, zoom: f32) -> Option<Self> {
        let paper = Self {
            size,
            margins,
            columns,
            gap,
            zoom: Length::new(zoom)?.get(),
        };
        let width = paper.width();
        let height = paper.height();
        (columns > 0
            && width > 0.0
            && height > 0
            && zoom > 0.0
            && width * zoom > 0.0
            && length(height) * zoom > 0.0)
            .then_some(paper)
    }

    pub(crate) fn width(self) -> f32 {
        self.size.width() - self.margins.left.get() - self.margins.right.get()
    }

    pub(crate) fn height(self) -> Units {
        // A partial unit cannot fit. Rounding up would let ink intrude
        // into the lower margin, especially visible when magnified.
        let h = self.size.height() - self.margins.top.get() - self.margins.bottom.get();
        (h * 64.0).floor() as Units
    }

    /// Size of a sheet, including the margins.
    #[must_use]
    pub fn size(self) -> Size {
        self.size
    }
    /// Margins of a sheet.
    #[must_use]
    pub fn margins(self) -> Margins {
        self.margins
    }
    /// Number of sheets in a full row.
    #[must_use]
    pub fn columns(self) -> u32 {
        self.columns
    }
    /// Distance between sheets, also between rows.
    #[must_use]
    pub fn gap(self) -> Length {
        self.gap
    }
    /// How much the paper is enlarged on screen.
    #[must_use]
    pub fn zoom(self) -> f32 {
        self.zoom
    }
}

/// A page in a [`crate::Layout`]. Its number belongs to that layout alone.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// From 0.
    pub number: u32,
    /// The part of the source on this page.
    pub range: Range<usize>,
    /// The full sheet, in viewport coordinates.
    pub rect: Rect,
    /// Whether the breaks through the end of this page are exact.
    pub exact: bool,
}

/// The page count at an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pages {
    /// At least one, also before the text is measured.
    pub count: u32,
    /// Whether every page break is known.
    pub exact: bool,
}

/// Where a request to go to a page stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jump {
    /// The requested page, from 0.
    pub page: u32,
    /// What the view could show.
    pub state: JumpState,
}

/// The result of a [`crate::Scroll::Page`] request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumpState {
    /// Still working out the place of the page.
    Pending,
    /// Its place is known.
    Arrived,
    /// The document ends earlier. The view shows the last page.
    NoSuchPage,
}

/// The interval `start..end` in a block, and where to draw it. Keep the y
/// in layout units until the subtraction, also in a very high document.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Map {
    pub start: Units,
    pub end: Units,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    /// The sheet that it is on, where all that it shows ends.
    pub sheet: Option<Rect>,
}

impl Map {
    pub fn scroll(left: f32, top: Units, screen: Units) -> Self {
        Self {
            start: -top,
            end: screen - top,
            x: left,
            y: 0.0,
            scale: 1.0,
            sheet: None,
        }
    }

    pub fn at(self, y: Units) -> f32 {
        self.y + length(y - self.start) * self.scale
    }
    pub fn left(self, x: f32) -> f32 {
        self.x + x * self.scale
    }
    pub fn local(self, point: Point) -> (f32, Units) {
        (
            (point.x() - self.x) / self.scale,
            self.start + units((point.y() - self.y) / self.scale),
        )
    }
    pub fn rect(self, x: f32, y: Units, width: f32, height: Units) -> Rect {
        self.cut(Rect {
            x: self.left(x),
            y: self.at(y),
            width: width * self.scale,
            height: length(height) * self.scale,
        })
    }
    /// What the sheet has of a rectangle. A letter can be wider than the paper.
    pub fn cut(self, rect: Rect) -> Rect {
        self.sheet.map_or(rect, |sheet| rect.within(sheet))
    }
    pub fn in_view(self, height: Units) -> Range<Units> {
        let a = self.start + units(-self.y / self.scale);
        let b = self.start + units((length(height) - self.y) / self.scale);
        a.clamp(self.start, self.end)..b.clamp(self.start, self.end)
    }
}

/// A part of one block on a sheet, identified in the order of the text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Part {
    pub block: usize,
    pub map: Map,
}
