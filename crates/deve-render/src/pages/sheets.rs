//! Arrangement of the sheets. No cut depends on this geometry.

use super::{Breaks, Jump, Map, Paper, Part, breaks::Piece};
use crate::{
    Point, Rect, Size,
    block::{Units, length},
};

pub(crate) struct Sheets {
    pub paper: Paper,
    pub breaks: Breaks,
    pub offset: [f64; 2],
    pub jump: Option<Jump>,
    pub exact: bool,
    /// The number table, as of update. Reading ahead must not change an answer.
    pub numbered: bool,
    pub viewport: Size,
    #[cfg(test)]
    pub visits: usize,
    #[cfg(test)]
    pub passes: usize,
}

impl Sheets {
    pub fn new(paper: Paper, viewport: Size) -> Self {
        Self {
            paper,
            viewport,
            #[cfg(test)]
            visits: 0,
            #[cfg(test)]
            passes: 0,
            breaks: Breaks::new(paper.height()),
            offset: [0.0, 0.0],
            jump: None,
            exact: false,
            numbered: false,
        }
    }

    fn columns(&self) -> u32 {
        self.paper.columns.min(self.breaks.count())
    }
    fn rows(&self) -> u32 {
        self.breaks.count().div_ceil(self.columns())
    }

    fn pitch(&self) -> [f64; 2] {
        let p = self.paper;
        [p.size.width(), p.size.height()].map(|n| f64::from(n * p.zoom) + f64::from(p.gap.get()))
    }

    fn size(&self) -> [f64; 2] {
        let [dx, dy] = self.pitch();
        let gap = f64::from(self.paper.gap.get());
        [
            dx * f64::from(self.columns()) - gap,
            dy * f64::from(self.rows()) - gap,
        ]
    }

    pub fn content(&self) -> Size {
        let [w, h] = self.size();
        Size::of(w as f32, h as f32)
    }

    pub fn offset(&self) -> Point {
        Point::new(self.offset[0] as f32, self.offset[1] as f32).unwrap_or_default()
    }

    fn indent(&self) -> f64 {
        (f64::from(self.viewport.width()) - self.size()[0]).max(0.0) * 0.5
    }

    pub fn origin(&self, n: u32) -> [f64; 2] {
        let [dx, dy] = self.pitch();
        let cols = self.columns();
        [
            self.indent() + dx * f64::from(n % cols),
            dy * f64::from(n / cols),
        ]
    }

    pub fn pan(&mut self, [x, y]: [f64; 2]) {
        let [w, h] = self.size();
        self.offset = [
            x.clamp(0.0, (w - f64::from(self.viewport.width())).max(0.0)),
            y.clamp(0.0, (h - f64::from(self.viewport.height())).max(0.0)),
        ];
    }

    pub fn rect(&self, n: u32) -> Rect {
        let [x, y] = self.origin(n);
        let p = self.paper;
        Rect {
            x: (x - self.offset[0]) as f32,
            y: (y - self.offset[1]) as f32,
            width: p.size.width() * p.zoom,
            height: p.size.height() * p.zoom,
        }
    }

    /// The pages that meet the viewport, in reading order. Index each axis
    /// first so that a far column does not require a walk over earlier ones.
    pub fn visible(&self) -> impl Iterator<Item = u32> + use<'_> {
        self.window(0.0)
    }

    /// Extend by this many screens on each side for read-ahead.
    fn window(&self, extra: f64) -> impl Iterator<Item = u32> + use<'_> {
        let [dx, dy] = self.pitch();
        let [x, y] = self.offset;
        let cols = self.columns();
        let count = u64::from(self.breaks.count());
        let width = f64::from(self.viewport.width());
        let height = f64::from(self.viewport.height());
        let (left, top) = (-width * extra, -height * extra);
        let (right, bottom) = (width - left, height - top);
        let rows = ((y + top) / dy) as u32..(((y + bottom) / dy).ceil() as u32).min(self.rows());
        let first = ((x + left) / dx) as u32;
        let last = (((x + right) / dx).ceil() as u32).min(cols);
        rows.flat_map(move |r| {
            let start = u64::from(r) * u64::from(cols);
            (start + u64::from(first)..(start + u64::from(last)).min(count)).map(|n| n as u32)
        })
        .filter(move |&n| {
            let b = self.rect(n);
            width > 0.0
                && height > 0.0
                && b.x + b.width > left as f32
                && b.y + b.height > top as f32
                && b.x < right as f32
                && b.y < bottom as f32
        })
    }

    /// In a narrow viewport a gap between rows or columns can fill the
    /// whole screen. Keep the adjacent sheets for hits, even in the empty
    /// space at the end of the last row.
    pub fn near(&self) -> impl Iterator<Item = u32> + use<'_> {
        let visible = self.window(1.0);
        let gap = self.viewport.width() > 0.0
            && self.viewport.height() > 0.0
            && self.window(1.0).next().is_none();
        let [dx, dy] = self.pitch();
        let [x, y] = self.offset;
        let col = (x / dx) as u32;
        let row = (y / dy) as u32;
        let cols = self.columns();
        let count = self.breaks.count();
        let nearby = gap
            .then_some(row)
            .into_iter()
            .flat_map(move |row| row.saturating_sub(1)..=row.saturating_add(1).min(self.rows() - 1))
            .flat_map(move |row| {
                let start = row * cols;
                let last = cols.min(count - start) - 1;
                let first = col.min(last);
                start + first..=start + first.saturating_add(1).min(last)
            });
        visible.chain(nearby)
    }

    /// The blocks of the sheets that are laid out, in the order of the text
    /// for each row.
    pub fn needed(&self) -> Vec<usize> {
        let near = self.near();
        let mut blocks: Vec<_> = near.flat_map(|n| self.breaks.needed(n)).collect();
        blocks.dedup();
        blocks
    }

    /// Keep what is laid out where it is.
    pub fn pin(&mut self) {
        for block in self.needed() {
            self.breaks.pin(block, self.paper.columns);
        }
    }

    /// Consecutive sheets share a measurement pass. With horizontal
    /// pan there can be a separate run in each visible row.
    pub fn windows(&self) -> Vec<std::ops::Range<u32>> {
        let mut runs: Vec<std::ops::Range<u32>> = Vec::new();
        for page in self.near() {
            if let Some(last) = runs.last_mut()
                && last.end == page
            {
                last.end += 1;
            } else {
                runs.push(page..page + 1);
            }
        }
        runs
    }

    fn transform(&self, n: u32, part: Piece, export: bool) -> Map {
        let p = self.paper;
        let (x, y, z) = if export {
            (0.0, 0.0, 1.0)
        } else {
            let sheet = self.rect(n);
            (sheet.x, sheet.y, p.zoom)
        };
        let inset = p.width() * (1.0 - part.scale) * 0.5;
        Map {
            start: part.start,
            end: part.end,
            x: x + (p.margins.left.get() + inset) * z,
            y: y + (p.margins.top.get() + length(part.at)) * z,
            // Keep the inverse defined even if two tiny positive factors
            // would round their product to zero.
            scale: (z * part.scale).max(f32::from_bits(1)),
        }
    }

    pub fn map(&self, block: usize, y: Units) -> Map {
        let (n, part) = self.breaks.piece(block, y);
        self.transform(n, part, false)
    }

    pub fn parts(&self, n: u32, export: bool) -> impl Iterator<Item = Part> + use<'_> {
        self.breaks.parts(n).map(move |(block, part)| Part {
            block,
            map: self.transform(n, part, export),
        })
    }
}
