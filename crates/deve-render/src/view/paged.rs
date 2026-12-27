//! Placing a paged viewport. The ordinary layout, anchor, read-ahead and
//! invalidation belong to the view in either flow.

use super::{Hold, Stay, View};
use crate::{
    Align, Document, Jump, JumpState, Mode, Pages, Point, Resources, Scroll, ScrollState, Size,
    block::{Guess, Line, Units, length, units},
    heights::Stretch,
    pages::{Climb, Cuts, Fill, Map, Part, Sheet, Sheets, Start},
};

impl View {
    /// Blank lines in Source and Live need cuts despite their known
    /// total height. In Preview a blank block is already a known gap.
    pub(super) fn guess(&self, guess: Guess) -> Guess {
        let preview = self
            .settings
            .as_ref()
            .is_some_and(|(s, _)| s.mode == Mode::Preview);
        match guess {
            Guess::Exact(h) if h > 0 && self.sheets.is_some() && !preview => Guess::About(h),
            _ => guess,
        }
    }

    /// The coordinates shared by the questions and the painter.
    pub(crate) fn row_map(&self, block: usize, y: Units) -> Map {
        match &self.sheets {
            Some(sheets) => sheets.map(block, y),
            None => Map::scroll(
                self.left(),
                self.heights.before(block).height - self.top,
                self.screen(),
            ),
        }
    }

    pub(crate) fn prefix_exact(&self, end: usize) -> bool {
        let is_known = |s: &Sheets| s.numbered && s.is_sure();
        self.heights.before(end).is_exact() && self.sheets.as_ref().is_some_and(is_known)
    }

    pub(super) fn scroll_state(&self, total: Stretch, unread: usize) -> ScrollState {
        let exact = total.is_exact() && unread == 0 && !self.has_other_numbers();
        match &self.sheets {
            Some(s) => ScrollState {
                content: s.content(),
                offset: s.offset(),
                exact,
                pages: Some(Pages {
                    count: s.count(),
                    exact,
                }),
                jump: self.jump,
            },
            None => ScrollState {
                content: Size::of(self.viewport.width(), length(total.height)),
                offset: Point::new(0.0, length(self.top)).unwrap_or_default(),
                exact,
                pages: None,
                jump: None,
            },
        }
    }

    /// The page that an update goes to, also one that was asked for before and is not
    /// exact yet.
    fn goal(&self, scroll: Scroll) -> Option<u32> {
        match scroll {
            Scroll::Page(page) => Some(page),
            Scroll::Keep => {
                let pending = |jump: &Jump| jump.state == JumpState::Pending;
                self.jump.filter(pending).map(|jump| jump.page)
            }
            _ => None,
        }
    }

    /// A press ends a jump that has not arrived, also if there is nothing to hold: it
    /// would move the text later that was pressed on.
    pub(super) fn end_jump(&mut self, is_down: bool) {
        if is_down {
            self.jump.take_if(|jump| jump.state == JumpState::Pending);
        }
    }

    /// Whether the sheets stay as they are, with others at the ends.
    pub(super) fn is_held(&self) -> bool {
        let has_run = |s: &Sheets| s.run().is_some();
        self.press.is_some() && self.sheets.as_ref().is_some_and(has_run)
    }

    /// Lets the sheets be broken again. If that gives others, the heights that waited
    /// are the news.
    pub(super) fn release(&mut self) {
        if let Some(sheets) = &mut self.sheets {
            sheets.release();
        }
    }

    /// Arranges the sheets around what the update goes to, and lays out those near
    /// the screen. Each repetition measures a block or adds a sheet that was missing
    /// there. What is held only gets more sheets, if the update does not go to a
    /// place far from them.
    pub(super) fn place_pages(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        scroll: Scroll,
        stay: Stay,
        without_anchor: bool,
    ) {
        let goal = self.goal(scroll);
        let anchor = match scroll {
            Scroll::To { at, align } => Stay {
                at,
                above: 0,
                hold: Hold::Align(align),
                left: None,
            },
            _ => stay,
        };
        let has_anchor = !without_anchor || matches!(scroll, Scroll::To { .. });
        let target = if !self.slots.is_empty() && goal.is_none() && has_anchor {
            let (block, y, height) = self.line_of(doc, res, anchor.at, anchor.above);
            let spot = self.spot(anchor.at).ok();
            let x = spot.and_then(|spot| Some(self.laid(spot.block)?.x_of(spot.stop)));
            Some(Target {
                block,
                y,
                height,
                x: x.unwrap_or_default(),
            })
        } else {
            None
        };
        let sheets = self.sheets.as_mut().expect("paged flow");
        sheets.reach = 1.0;
        let old = sheets.offset;
        loop {
            let numbered = self.unread() == 0 && !self.has_other_numbers();
            let s = self.sheets.as_mut().expect("paged flow");
            s.breaks.refresh(&self.heights);
            s.exact = self.heights.total().is_exact() && numbered;
            s.numbered = numbered;
            let to = match (goal, &target) {
                (Some(page), _) => self.go_to(page),
                (None, Some(target)) => self.keep(target, &anchor, scroll),
                // There is no line near the screen, so there is none at all.
                (None, None) => old,
            };
            let to = match scroll {
                Scroll::By(delta) => [to[0] + f64::from(delta.x()), to[1] + f64::from(delta.y())],
                _ => to,
            };
            let is_held = self.is_held();
            if is_held && self.is_far(scroll, goal, target.as_ref(), to[1]) {
                self.release();
                self.take_aside(&res.externals);
                continue;
            }
            let s = self.sheets.as_mut().expect("paged flow");
            s.pan(to);
            #[cfg(test)]
            {
                s.passes += 1;
            }
            if is_held {
                if self.extend(doc, res) {
                    continue;
                }
            } else if self.measure(doc, res) {
                continue;
            }
            self.lay_near(doc, res);
            if self.has_near_line() {
                break;
            }
            self.sheets.as_mut().expect("paged flow").reach *= 2.0;
        }
        let sheets = self.sheets.as_mut().expect("paged flow");
        sheets.hold();
        self.top = units(sheets.offset().y());
        self.is_news |= old != sheets.offset;
    }

    /// Where the viewport has to be for the top of a page, and what that says of the
    /// jump to it.
    fn go_to(&mut self, page: u32) -> [f64; 2] {
        let s = self.sheets.as_ref().expect("paged flow");
        let n = page.min(s.count() - 1);
        let state = match page == n {
            // The start suffices. An image further down this page can
            // still change its end, as reported by Layout::page.
            true if n == 0 || self.prefix_exact(s.breaks.through(n - 1)) => JumpState::Arrived,
            false if s.exact => JumpState::NoSuchPage,
            _ => JumpState::Pending,
        };
        self.jump = Some(Jump { page, state });
        s.origin(n)
    }

    /// Where the viewport has to be so that the line that stays does.
    fn keep(&self, target: &Target, anchor: &Stay, scroll: Scroll) -> [f64; 2] {
        let s = self.sheets.as_ref().expect("paged flow");
        let (screen, width) = (self.screen(), self.viewport.width());
        let map = s.map(target.block, target.y);
        let line = units(length(target.height) * map.scale).max(1);
        let now = units(map.at(target.y));
        let hold = match anchor.hold {
            Hold::Align(Align::Nearest) if now >= 0 && now + line <= screen => now,
            Hold::Align(Align::Nearest) if now > 0 => screen - line,
            other => other.top(line, screen),
        };
        let x = match (scroll, anchor.hold, anchor.left) {
            (Scroll::Around(point), Hold::Part { x, .. }, _) => map.left(x) - point.x(),
            (Scroll::To { .. }, ..) => {
                let at = map.left(target.x);
                at - at.clamp(0.0, (width - 1.0).max(0.0))
            }
            (_, _, Some(left)) => map.x - left,
            _ => 0.0,
        };
        let [left, top] = s.offset;
        [left + f64::from(x), top + (now - hold) as f64 / 64.0]
    }

    /// Whether nothing of the held sheets would be on screen, or not the place that
    /// was asked for, if the viewport began at `y`.
    fn is_far(&self, scroll: Scroll, goal: Option<u32>, target: Option<&Target>, y: f64) -> bool {
        let s = self.sheets.as_ref().expect("paged flow");
        match (goal, target, scroll) {
            (Some(page), ..) => !s.numbers().contains(&page.min(s.count() - 1)),
            (_, Some(target), Scroll::To { .. }) => {
                !s.run().is_some_and(|run| run.has(target.block, target.y))
            }
            _ => s.is_beyond(y),
        }
    }

    /// Whether what is laid out has the nearest line for every point on the screen, by
    /// the rule of [`Self::hit`]: that of a sheet on screen if one has a line, and else
    /// that of all.
    ///
    /// The rows that are not laid out are further away than `reach` screens. So a line
    /// is enough that no point on the screen is further from than that. O(log lines)
    /// for each part of a block, and O(lines near the screen).
    fn has_near_line(&self) -> bool {
        let s = self.sheets.as_ref().expect("paged flow");
        if !s.has_more() {
            return true;
        }
        let mut seen = s.visible().flat_map(|n| s.parts(n, false));
        if seen.any(|part| self.lines_on(part).next().is_some()) {
            return true;
        }
        let (width, height) = (s.viewport.width(), s.viewport.height());
        let reach = s.reach * f64::from(height);
        // How far an edge of the screen can be beyond a line.
        let beyond = |start: f32, end: f32, screen: f32| {
            let most = start.max(screen - end).max(0.0);
            f64::from(most)
        };
        let mut near = s.near().flat_map(|n| s.parts(n, false));
        near.any(|part| {
            let map = part.map;
            let x = beyond(map.x, map.left(s.paper.width()), width);
            self.lines_on(part).any(|line| {
                let (top, bottom) = (map.at(line.top), map.at(line.top + line.height));
                x.hypot(beyond(top, bottom, height)) <= reach
            })
        })
    }

    /// The lines of a part of a block, if it is laid out.
    fn lines_on(&self, Part { block, map }: Part) -> impl Iterator<Item = &Line> {
        let laid = self.laid(block).into_iter();
        let lines = laid.flat_map(move |laid| {
            let rows = laid.rows_in(map.start..map.end);
            rows.map(|row| &laid.lines[row])
        });
        lines.filter(move |line| {
            #[cfg(test)]
            {
                let looks = &self.sheets.as_ref().expect("paged flow").looks;
                looks.set(looks.get() + 1);
            }
            (map.start..map.end).contains(&line.top)
        })
    }

    /// Lays out what is near the screen, once its breaks are settled. Earlier
    /// repetitions may have measured blocks that are now outside of it.
    fn lay_near(&mut self, doc: &Document, res: &mut Resources) {
        let s = self.sheets.as_mut().expect("paged flow");
        let near = s.near().flat_map(|n| s.parts(n, false));
        let mut blocks: Vec<_> = near.map(|part| part.block).collect();
        blocks.dedup();
        #[cfg(test)]
        {
            s.visits += blocks.len();
        }
        self.near.clear();
        for block in blocks {
            let id = self.slots[block].id;
            self.near.insert(id);
            if !self.laid.contains_key(&id) {
                self.lay(doc, res, block);
            }
        }
    }

    /// Fills the sheets near the screen from the first unseen block using the
    /// heights just found, before reflowing the rest of the document.
    /// In particular a long link target can shrink from an estimate of
    /// many sheets to one line, repeatedly within a single window.
    fn measure(&mut self, doc: &Document, res: &mut Resources) -> bool {
        if self.heights.total().guesses == 0 {
            return false;
        }
        let s = self.sheets.as_ref().expect("paged flow");
        let Some((mut block, mut span)) = s.breaks.estimate(s.near(), &self.heights) else {
            return false;
        };
        while block < self.slots.len() && !span.is_empty() {
            if self.heights.get(block).guesses > 0 {
                self.lay(doc, res, block);
            }
            let s = self.sheets.as_mut().expect("paged flow");
            #[cfg(test)]
            {
                s.visits += 1;
            }
            span.start = s.breaks.next(block, span.start, self.heights.get(block));
            block += 1;
        }
        true
    }

    /// Adds a sheet to the held ones, if one near the screen is missing.
    fn extend(&mut self, doc: &Document, res: &mut Resources) -> bool {
        let s = self.sheets.as_mut().expect("paged flow");
        let (near, own) = (s.near(), s.numbers());
        let is_above = near.start < own.start;
        if near.is_empty() || !is_above && near.end <= own.end {
            return false;
        }
        let heights = &self.heights;
        if s.grow(|run, breaks| run.take(breaks, heights, is_above)) {
            return true;
        }
        // The breaks do not know it.
        let run = s.run().expect("it is held");
        if is_above {
            let start = run.upper().expect("a sheet is above");
            let (sheet, is_top) = self.climb(doc, res, start);
            let s = self.sheets.as_mut().expect("paged flow");
            s.grow(|run, _| run.add_above(sheet, is_top));
        } else {
            let start = run.lower().expect("a sheet is below");
            let (sheet, end) = self.fill_sheet(doc, res, start);
            let s = self.sheets.as_mut().expect("paged flow");
            s.grow(|run, _| run.add_below(sheet, end));
        }
        true
    }

    /// Fills a sheet from its upper edge. Beside it the answer is where the text goes
    /// on, if it does.
    fn fill_sheet(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        start: Start,
    ) -> (Sheet, Option<Start>) {
        let room = self.sheets.as_ref().expect("paged flow").paper.height();
        let mut fill = Fill::new(room, start);
        let (mut next, mut y) = (Some(start.block), start.y);
        let mut end = None;
        while let Some(block) = next {
            end = self.with_cuts(doc, res, block, |cuts, height| {
                fill.add(block, y, cuts, height)
            });
            if end.is_some() {
                break;
            }
            (next, y) = (self.heights.below(block), 0);
        }
        (fill.sheet, end)
    }

    /// Fills the sheet that ends at a place from its lower edge. `None` if there is
    /// no line above. Beside it the answer is whether the text begins on it.
    fn climb(&mut self, doc: &Document, res: &mut Resources, end: Start) -> (Option<Sheet>, bool) {
        let room = self.sheets.as_ref().expect("paged flow").paper.height();
        let mut climb = Climb::new(room);
        let (mut next, mut y) = (Some(end.block), end.y);
        while let Some(block) = next {
            let is_full = self.with_cuts(doc, res, block, |cuts, height| {
                climb.add(block, y, cuts, height)
            });
            if is_full {
                return (climb.sheet(), false);
            }
            (next, y) = (self.heights.above(block), Units::MAX);
        }
        (climb.sheet(), true)
    }

    /// Asks the cuts of a block and its height. It is laid out if it was not. Then
    /// that takes O(its lines), and what was found out waits aside.
    fn with_cuts<T>(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        block: usize,
        ask: impl FnOnce(&Cuts, Units) -> T,
    ) -> T {
        #[cfg(test)]
        {
            self.sheets.as_mut().expect("paged flow").visits += 1;
        }
        let own = self.heights.get(block);
        if own.guesses == 0 {
            let sheets = self.sheets.as_ref().expect("paged flow");
            let cuts = sheets.breaks.cuts(block).expect("a height comes with cuts");
            return ask(cuts, own.height);
        }
        let laid = self.lay(doc, res, block);
        ask(&Cuts::of(&laid), laid.height)
    }
}

/// The line that an update goes to.
struct Target {
    block: usize,
    /// Its upper edge in the block.
    y: Units,
    height: Units,
    x: f32,
}
