//! Arrangement of the sheets. No cut depends on this geometry.

use std::ops::Range;

use super::{
    Map, Paper, Part,
    breaks::{Breaks, Cuts, Piece},
    run::{Run, Sheet, Start},
};
use crate::{
    Point, Rect, Size,
    block::{Units, length},
    heights::{Heights, Stretch},
};

pub(crate) struct Sheets {
    pub paper: Paper,
    pub breaks: Breaks,
    /// What is on screen and near it, from the end of an update on. While the pointer
    /// is down it stays. `None` if the viewport was empty. All else is where the breaks
    /// have it.
    ///
    /// **Invariant:** as long as there is a run, the breaks do not change.
    run: Option<Run>,
    pub offset: [f64; 2],
    pub exact: bool,
    /// The number table, as of update. Reading ahead must not change an answer.
    pub numbered: bool,
    pub viewport: Size,
    /// How many screens on each side are laid out: so many that the line
    /// nearest to a point on screen is among them.
    pub reach: f64,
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
            reach: 1.0,
            #[cfg(test)]
            visits: 0,
            #[cfg(test)]
            passes: 0,
            breaks: Breaks::new(paper.height()),
            run: None,
            offset: [0.0, 0.0],
            exact: false,
            numbered: false,
        }
    }

    // ---- What is on the sheets ----

    /// Takes another cut of a block. The run is of other breaks then.
    pub fn change(&mut self, block: usize, cuts: Option<Cuts>) {
        self.run = None;
        self.breaks.change(block, cuts);
    }

    /// As [`Breaks::reorder`].
    pub fn reorder(&mut self, from: impl Iterator<Item = Option<usize>>, heights: &[Stretch]) {
        self.run = None;
        self.breaks.reorder(from, heights);
    }

    /// Takes other columns, another zoom, gap or viewport. The sheets stay.
    ///
    /// **Pre:** `paper` has the same text area.
    pub fn arrange(&mut self, paper: Paper, viewport: Size) {
        (self.paper, self.viewport) = (paper, viewport);
        if let Some(run) = &mut self.run {
            run.arrange(paper.columns);
            run.count(&self.breaks);
        }
    }

    pub fn run(&self) -> Option<&Run> {
        self.run.as_ref()
    }

    /// Lets the run go. Whether the breaks have other sheets than it had.
    pub fn release(&mut self) -> bool {
        self.run.take().is_some_and(|run| !run.agrees())
    }

    /// The sheets near the screen stay from here on, if there are some.
    ///
    /// **Pre:** all on them is measured.
    pub fn hold(&mut self) {
        let near = self.near();
        if let Some(run) = &mut self.run {
            run.hold();
        } else if !near.is_empty() {
            self.run = Some(Run::new(&self.breaks, near, self.paper.columns));
        }
    }

    /// Adds to the run at one end. What was on it stays where it is on screen, but
    /// the content above it can be another one: the answer is how much more.
    ///
    /// **Pre:** there is a run.
    pub fn grow(&mut self, is_above: bool, add: impl FnOnce(&mut Run, &Breaks)) -> f64 {
        let old = self.numbers();
        let before = self.origin(old.start)[1];
        if let Some(run) = &mut self.run {
            add(run, &self.breaks);
            run.count(&self.breaks);
        }
        let new = self.numbers();
        let added = if is_above { new.len() - old.len() } else { 0 };
        let more = self.origin(new.start + added as u32)[1] - before;
        self.offset[1] += more;
        more
    }

    /// The sheets of the run.
    pub fn numbers(&self) -> Range<u32> {
        self.run.as_ref().map_or(0..0, Run::numbers)
    }

    /// Whether the numbers of the sheets are those of the breaks, up to the end of
    /// the run.
    pub fn is_sure(&self) -> bool {
        self.run.as_ref().is_none_or(Run::is_sure)
    }

    /// Whether it is known where a sheet is: it is in the run, or the breaks have it
    /// and all on it is measured.
    pub fn is_broken(&self, number: u32, heights: &Heights) -> bool {
        let is_known = |run: &Run| run.is_known(number);
        self.numbers().contains(&number)
            || self.run.as_ref().is_none_or(is_known) && self.breaks.is_measured(number, heights)
    }

    /// Where a sheet begins.
    fn start(&self, number: u32) -> Option<Start> {
        let own = self.run.as_ref().and_then(|run| run.start(number));
        own.or_else(|| self.breaks.start(number))
    }

    /// The source from the start of this sheet to the start of the next.
    pub fn source(&self, page: u32, offset: impl Fn(usize) -> usize, len: usize) -> Range<usize> {
        let at = |number| match number {
            0 => 0,
            _ if number == self.count() => len,
            _ => self
                .start(number)
                .map_or(len, |start| offset(start.block) + start.source as usize),
        };
        let start = at(page);
        start..at(page + 1).max(start)
    }

    pub fn parts(&self, n: u32, export: bool) -> impl Iterator<Item = Part> + use<'_> {
        let own: Option<&Sheet> = self.run.as_ref().and_then(|run| run.sheet(n));
        let other = own.is_none().then(|| self.breaks.parts(n));
        let own = own
            .into_iter()
            .flat_map(|sheet| sheet.parts.iter().copied());
        let parts = own.chain(other.into_iter().flatten());
        parts.map(move |(block, part)| Part {
            block,
            map: self.transform(n, part, export),
        })
    }

    pub fn map(&self, block: usize, y: Units) -> Map {
        let (n, part) = match &self.run {
            Some(run) => run.piece(&self.breaks, block, y),
            None => self.breaks.piece(block, y),
        };
        self.transform(n, part, false)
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

    // ---- Where the sheets are ----

    pub fn count(&self) -> u32 {
        self.run
            .as_ref()
            .map_or_else(|| self.breaks.count(), |run| run.count)
    }

    /// The place of a sheet: rows from left to right and top to bottom. The first
    /// ones are empty if the first sheet stands further to the right.
    fn place(&self, n: u32) -> u64 {
        u64::from(n) + self.run.as_ref().map_or(0, |run| u64::from(run.lead))
    }

    fn row(&self, n: u32) -> u64 {
        self.place(n) / u64::from(self.paper.columns)
    }

    /// The numbers of these places.
    fn at(&self, places: Range<u64>) -> Range<u32> {
        let at = |place: u64| place.saturating_sub(self.place(0));
        let count = u64::from(self.count());
        at(places.start).min(count) as u32..at(places.end).min(count) as u32
    }

    fn pitch(&self) -> [f64; 2] {
        let p = self.paper;
        [p.size.width(), p.size.height()].map(|n| f64::from(n * p.zoom) + f64::from(p.gap.get()))
    }

    fn size(&self) -> [f64; 2] {
        let [dx, dy] = self.pitch();
        let gap = f64::from(self.paper.gap.get());
        let columns = self.place(self.count()).min(self.paper.columns.into());
        let rows = self.row(self.count() - 1) + 1;
        [dx * columns as f64 - gap, dy * rows as f64 - gap]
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
        let column = self.place(n) % u64::from(self.paper.columns);
        [self.indent() + dx * column as f64, dy * self.row(n) as f64]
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

    /// Whether a viewport that begins at `y` is behind the first row that is missing
    /// at an end of the run, or above it. As all rows within one screen are there,
    /// only a movement by two screens leads there.
    ///
    /// **Pre:** there is a run.
    pub fn is_beyond(&self, y: f64) -> bool {
        let numbers = self.numbers();
        let [_, dy] = self.pitch();
        let above = self.origin(numbers.start)[1] - f64::from(self.paper.gap.get());
        let below = self.origin(numbers.end - 1)[1] + dy;
        let [is_top, is_bottom] = self.run.as_ref().map_or([true; 2], Run::ends);
        !is_top && y + f64::from(self.viewport.height()) <= above || !is_bottom && y >= below
    }

    pub fn is_empty(&self) -> bool {
        self.viewport.width() <= 0.0 || self.viewport.height() <= 0.0
    }

    /// The sheets of the rows that meet the viewport and `extra` screens on either
    /// side of it.
    fn rows(&self, extra: f64) -> Range<u32> {
        if self.is_empty() {
            return 0..0;
        }
        let [_, dy] = self.pitch();
        let sheet = f64::from(self.paper.size.height() * self.paper.zoom);
        let height = f64::from(self.viewport.height());
        let top = (self.offset[1] - height * extra).max(0.0);
        let bottom = self.offset[1] + height * (1.0 + extra);
        let first = (top / dy) as u64;
        // It can begin in the gap below that row.
        let first = first + u64::from(top - first as f64 * dy >= sheet);
        let end = ((bottom / dy).ceil() as u64).max(first);
        let columns = u64::from(self.paper.columns);
        self.at(first.saturating_mul(columns)..end.saturating_mul(columns))
    }

    /// The sheets that are laid out: whole rows, since what is found out about one
    /// in a row can move all behind it.
    pub fn near(&self) -> Range<u32> {
        self.rows(self.reach)
    }

    /// Whether there are sheets that are not laid out, if any shall be.
    pub fn has_more(&self) -> bool {
        !self.is_empty() && self.near() != (0..self.count())
    }

    /// The sheets that meet the viewport, in reading order. Index each axis
    /// first so that a far column does not require a walk over earlier ones.
    pub fn visible(&self) -> impl Iterator<Item = u32> + use<'_> {
        let rows = self.rows(0.0);
        let [dx, _] = self.pitch();
        let columns = u64::from(self.paper.columns);
        let width = f64::from(self.viewport.width());
        let first = (self.offset[0] / dx) as u64;
        let end = (((self.offset[0] + width) / dx).ceil() as u64).min(columns);
        let rows = match rows.is_empty() {
            true => 0..0,
            false => self.row(rows.start)..self.row(rows.end - 1) + 1,
        };
        let sheets = rows.flat_map(move |row| self.at(row * columns + first..row * columns + end));
        sheets.filter(move |&n| {
            let sheet = self.rect(n);
            sheet.x + sheet.width > 0.0 && sheet.x < self.viewport.width()
        })
    }
}
