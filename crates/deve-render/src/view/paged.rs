//! Placing a paged viewport. The ordinary layout, anchor, read-ahead and
//! invalidation belong to the view in either flow.

use super::{Hold, Stay, View};
use crate::{
    Align, Document, Jump, JumpState, Mode, Pages, Point, Resources, Scroll, ScrollState, Size,
    block::{Guess, Units, length, units},
    heights::Stretch,
    pages::{Map, Part},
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
        self.heights.before(end).is_exact() && self.sheets.as_ref().is_some_and(|s| s.numbered)
    }

    pub(super) fn scroll_state(&self, total: Stretch, unread: usize) -> ScrollState {
        let exact = total.is_exact() && unread == 0 && !self.has_other_numbers();
        match &self.sheets {
            Some(s) => ScrollState {
                content: s.content(),
                offset: s.offset(),
                exact,
                pages: Some(Pages {
                    count: s.breaks.count(),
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

    /// The page that an update goes to. One that was asked for before and is not
    /// exact yet waits while the pointer is down. Nothing else says so.
    fn goal(&self, scroll: Scroll) -> Option<u32> {
        match scroll {
            Scroll::Page(page) => Some(page),
            Scroll::Keep if self.press.is_none() => {
                let pending = |jump: &Jump| jump.state == JumpState::Pending;
                self.jump.filter(pending).map(|jump| jump.page)
            }
            _ => None,
        }
    }

    pub(super) fn place_pages(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        scroll: Scroll,
        stay: Stay,
        without_anchor: bool,
    ) {
        let previous = self.jump;
        let goal = self.goal(scroll);
        if scroll != Scroll::Keep {
            self.jump = None;
        }
        let sheets = self.sheets.as_mut().expect("paged flow");
        sheets.reach = 1.0;
        let old = sheets.offset;
        let anchor = match scroll {
            Scroll::To { at, align } => Stay {
                at,
                hold: Hold::Align(align),
                left: None,
            },
            _ => stay,
        };
        let target = if !self.slots.is_empty()
            && goal.is_none()
            && (!without_anchor || matches!(scroll, Scroll::To { .. }))
        {
            let (block, y, h) = self.line_of(doc, res, anchor.at);
            let x = self
                .spot(anchor.at)
                .ok()
                .and_then(|spot| self.laid(spot.block).map(|laid| laid.x_of(spot.stop)))
                .unwrap_or_default();
            Some((block, y, h, x))
        } else {
            None
        };
        let screen = self.screen();
        let width = self.viewport.width();
        // A repetition measures at least one more block. When a guess
        // changed the sheet at the top, ask for its new neighbours too.
        loop {
            let numbered = self.unread() == 0 && !self.has_other_numbers();
            let exact = self.heights.total().is_exact() && numbered;
            let s = self.sheets.as_mut().expect("paged flow");
            s.breaks.refresh(&self.heights);
            s.exact = exact;
            s.numbered = numbered;
            let [mut x, mut y] = old;
            if let Some(page) = goal {
                let n = page.min(s.breaks.count() - 1);
                let state = if page != n {
                    if exact {
                        JumpState::NoSuchPage
                    } else {
                        JumpState::Pending
                    }
                } else if n == 0
                    || numbered && self.heights.before(s.breaks.through(n - 1)).is_exact()
                {
                    // The start suffices. An image further down this page
                    // can still change its end, as reported by Layout::page.
                    JumpState::Arrived
                } else {
                    JumpState::Pending
                };
                self.jump = Some(Jump { page, state });
                let origin = s.origin(n);
                x = origin[0];
                y = origin[1];
            } else if let Some((block, top, h, local)) = target {
                let map = s.map(block, top);
                let line = units(length(h) * map.scale).max(1);
                let now = units(map.at(top));
                let hold = match anchor.hold {
                    Hold::Align(Align::Nearest) if now >= 0 && now + line <= screen => now,
                    Hold::Align(Align::Nearest) if now > 0 => screen - line,
                    other => other.top(line, screen),
                };
                y = s.offset[1] + (now - hold) as f64 / 64.0;
                if let (Scroll::Around(point), Hold::Part { x: local, .. }) = (scroll, anchor.hold)
                {
                    x = s.offset[0] + f64::from(map.left(local) - point.x());
                } else if matches!(scroll, Scroll::To { .. }) {
                    let at = map.left(local);
                    x = s.offset[0] + f64::from(at - at.clamp(0.0, (width - 1.0).max(0.0)));
                } else if let Some(left) = anchor.left {
                    x = s.offset[0] + f64::from(map.x - left);
                }
            }
            if let Scroll::By(delta) = scroll {
                x += f64::from(delta.x());
                y += f64::from(delta.y());
            }
            s.pan([x, y]);
            #[cfg(test)]
            {
                s.passes += 1;
            }
            if self.measure_windows(doc, res) {
                continue;
            }
            // Only the settled window needs its glyphs back. Earlier
            // iterations may have measured blocks now outside of it.
            let s = self.sheets.as_mut().expect("paged flow");
            if self.press.is_some() {
                s.pin();
            }
            let blocks = s.needed();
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
            if self.has_near_line() {
                break;
            }
            self.sheets.as_mut().expect("paged flow").reach *= 2.0;
        }
        let sheets = self.sheets.as_ref().expect("paged flow");
        self.top = units(sheets.offset().y());
        self.is_news |= old != sheets.offset || previous != self.jump;
    }

    /// Whether what is laid out reaches one screen further than the nearest line,
    /// so that this one answers a hit, or is the whole text.
    fn has_near_line(&self) -> bool {
        let s = self.sheets.as_ref().expect("paged flow");
        let extra = (s.reach - 1.0) as f32 * s.viewport.height();
        let mut near = s.near().flat_map(|n| s.parts(n, false));
        near.any(|part| self.has_line(part, extra)) || !s.has_more()
    }

    /// Whether a line of this part of a block is laid out, and at most this far
    /// above or below the screen.
    fn has_line(&self, Part { block, map }: Part, extra: f32) -> bool {
        let lines = self.laid(block).map_or(&[][..], |laid| &laid.lines);
        lines.iter().any(|line| {
            (map.start..map.end).contains(&line.top)
                && map.at(line.top) < self.viewport.height() + extra
                && map.at(line.top + line.height) > -extra
        })
    }

    /// Fill each run of sheets from its first unseen block using the
    /// heights just found, before reflowing the rest of the document.
    /// In particular a long link target can shrink from an estimate of
    /// many sheets to one line, repeatedly within a single window.
    fn measure_windows(&mut self, doc: &Document, res: &mut Resources) -> bool {
        if self.heights.total().guesses == 0 {
            return false;
        }
        let mut measured = false;
        let windows = self.sheets.as_ref().expect("paged flow").windows();
        for pages in windows {
            let s = self.sheets.as_ref().expect("paged flow");
            let Some((mut block, mut span)) = s.breaks.estimate(pages, &self.heights) else {
                continue;
            };
            while block < self.slots.len() && !span.is_empty() {
                if self.heights.get(block).guesses > 0 {
                    self.lay(doc, res, block);
                    measured = true;
                }
                let s = self.sheets.as_mut().expect("paged flow");
                #[cfg(test)]
                {
                    s.visits += 1;
                }
                span.start = s.breaks.next(block, span.start, self.heights.get(block));
                block += 1;
            }
        }
        measured
    }
}
