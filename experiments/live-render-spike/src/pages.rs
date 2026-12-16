//! Fixed logical paper. Only flow() can create breakpoints.
use crate::{block::*, editor::*};
use std::time::Instant;
pub const PAPER: f32 = 900.;
pub const STRIDE: f32 = PAPER + 64.;
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct State {
    pub page: usize,
    pub used: f32,
}
#[derive(Debug, Default, PartialEq, Clone)]
pub struct Breaks {
    pub incoming: State,
    pub rows: Vec<State>,
    pub outgoing: State,
}
impl Breaks {
    pub fn flow(incoming: State, heights: &[f32]) -> Self {
        let mut out = Self {
            incoming,
            ..Default::default()
        };
        let mut cursor = incoming;
        for &h in heights {
            let height = h.clamp(1., PAPER);
            if cursor.used + height > PAPER {
                cursor.page += 1;
                cursor.used = 0.;
            }
            out.rows.push(cursor);
            cursor.used += height;
        }
        out.outgoing = cursor;
        out
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arrangement {
    pub columns: usize,
    pub zoom: f32,
    pub pan: f32,
}
impl Default for Arrangement {
    fn default() -> Self {
        Self {
            columns: 1,
            zoom: 1.,
            pan: 0.,
        }
    }
}
impl Arrangement {
    pub fn origin(&self, page: usize) -> (f32, f32) {
        let x = (page % self.columns) as f32 * (WIDTH + 64.);
        let y = (page / self.columns) as f32 * STRIDE;
        (self.pan + 60. + x * self.zoom, (y + 32.) * self.zoom)
    }
}
impl Editor {
    pub fn arrange(&mut self, view: Option<Arrangement>) {
        if let Some(v) = view {
            assert!(v.columns > 0 && v.zoom > 0. && v.zoom.is_finite())
        }
        let y = self.caret().map(|r| r.y);
        self.cost = Cost::default();
        self.rev.projection += 1;
        self.pages = view;
        self.layout(y, false);
    }
    pub fn jump(&mut self, page: usize) {
        if let Some(v) = self.pages {
            self.scroll = v.origin(page).1 - 32. * v.zoom;
            self.rev.scroll += 1;
            self.layout(None, true)
        }
    }
    pub(crate) fn paginate(&mut self, v: Arrangement, anchor: Option<f32>) {
        let mut cursor = State::default();
        // Slot identity follows equality-checked suffixes across splices. A clean
        // run with matching incoming state reuses its rows, including continuation.
        for i in 0..self.slots.len() {
            if self.slots[i]
                .breaks
                .as_ref()
                .is_some_and(|b| b.incoming == cursor)
            {
                cursor = self.slots[i].breaks.as_ref().unwrap().outgoing;
                continue;
            }
            if self.slots[i].measures.is_empty() && !self.slots[i].mode.skip {
                self.ensure(i);
                if self.slots.len() > 150 {
                    self.slots[i].geo = None
                }
            }
            let t = Instant::now();
            let slot = &mut self.slots[i];
            let breaks = Breaks::flow(cursor, &slot.measures);
            cursor = breaks.outgoing;
            slot.breaks = Some(breaks);
            self.cost.reflow += 1;
            self.cost.page += t.elapsed()
        }
        if let Some(y) = anchor {
            self.ensure(self.target().0);
            if let Some((i, j, r)) = self.caret_row() {
                let b = &self.slots[i];
                let pos = b.breaks.as_ref().unwrap().rows[j];
                self.scroll = v.origin(pos.page).1
                    + (pos.used + r.y * (PAPER / b.measures[j]).min(1.)) * v.zoom
                    - y
            }
        }
        let t = Instant::now();
        let max = (v.origin(cursor.page).1 + (PAPER + 32.) * v.zoom - VIEW).max(0.);
        if self.scroll < 0. || self.scroll > max {
            self.clipped += 1
        }
        self.scroll = self.scroll.clamp(0., max);
        self.visible.clear();
        let mut wanted = Vec::new();
        for (i, s) in self.slots.iter_mut().enumerate() {
            let b = s.breaks.as_ref().unwrap();
            let mut keep = false;
            for (j, pos) in b.rows.iter().enumerate() {
                let (x, base) = v.origin(pos.page);
                let y = base + pos.used * v.zoom - self.scroll;
                let scale = (PAPER / s.measures[j]).min(1.) * v.zoom;
                let bottom = y + s.measures[j] * scale;
                if x >= W as f32 || x + WIDTH * scale <= 0. {
                    continue;
                }
                keep |= bottom > -VIEW && y < VIEW * 2.;
                if bottom > 0. && y < VIEW {
                    self.visible.push(Fragment {
                        block: i,
                        row: j,
                        x,
                        y,
                        scale,
                    })
                }
            }
            if keep { wanted.push(i) } else { s.geo = None }
        }
        self.cost.page += t.elapsed();
        for i in wanted {
            self.ensure(i)
        }
    }
}
