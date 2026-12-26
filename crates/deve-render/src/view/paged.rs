//! Placing a paged viewport. The ordinary layout, anchor, read-ahead and
//! invalidation belong to the view in either flow.

use super::{Hold, Stay, View};
use crate::{
    Align, Document, Jump, JumpState, Mode, Pages, Point, Resources, Scroll, ScrollState, Size,
    block::{Guess, Units, length, units},
    heights::Stretch,
    pages::Map,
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
                jump: s.jump,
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

    pub(super) fn place_pages(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        scroll: Scroll,
        stay: Stay,
        without_anchor: bool,
    ) {
        let sheets = self.sheets.as_ref().expect("paged flow");
        let (old, previous) = (sheets.offset, sheets.jump);
        // One that is pending goes on when the pointer is up.
        let waiting = previous.filter(|_| scroll == Scroll::Keep && self.press.is_some());
        let jump = match scroll {
            Scroll::Page(n) => Some(n),
            Scroll::Keep if waiting.is_none() => previous.map(|j| j.page),
            _ => None,
        };
        let anchor = match scroll {
            Scroll::To { at, align } => Stay {
                at,
                hold: Hold::Align(align),
                left: None,
            },
            _ => stay,
        };
        let target = if !self.slots.is_empty()
            && jump.is_none()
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
            s.jump = waiting;
            let [mut x, mut y] = old;
            if let Some(page) = jump {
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
                s.jump = Some(Jump { page, state });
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
            break;
        }
        let sheets = self.sheets.as_ref().expect("paged flow");
        self.top = units(sheets.offset().y());
        self.is_news |= old != sheets.offset || previous != sheets.jump;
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
