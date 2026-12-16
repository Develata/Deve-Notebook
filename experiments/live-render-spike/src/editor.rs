use crate::{
    block::*,
    height::Heights,
    host::*,
    index::{self, Block},
    mapping::*,
    math::MathEngine,
};
use cosmic_text::{FontSystem, SwashCache};
use ropey::Rope;
use std::{
    ops::Range,
    time::{Duration, Instant},
};
pub const VIEW: f32 = 600.;
pub const W: u32 = 800;
pub const H: u32 = 600;
pub const CORPUS: &str = include_str!("../../ui-spike/corpus/doc-100k.md");
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Revision {
    pub doc: u64,
    pub projection: u64,
    pub composition: u64,
    pub scroll: u64,
}
#[derive(Debug, Clone)]
pub enum Input {
    Type(String),
    Backspace,
    Arrow(bool),
    Select(Selection),
    Click(f32, f32),
    Scroll(f32),
    Arrange(crate::pages::Arrangement),
    Preedit(String, Option<Range<usize>>),
    Commit(String),
    Cancel,
    Undo,
    Review(Option<Range<usize>>),
}
#[derive(Debug, Clone, Copy)]
pub struct Fragment {
    pub block: usize,
    pub row: usize,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}
#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub h: f32,
}
pub struct Editor {
    pub pages: Option<crate::pages::Arrangement>,
    pub text: Text,
    pub live: bool,
    pub slots: Vec<Slot>,
    pub heights: Heights,
    pub scroll: f32,
    pub visible: Vec<Fragment>,
    pub fonts: FontSystem,
    pub math: MathEngine,
    pub glyphs: SwashCache,
    pub rev: Revision,
    pub cost: Cost,
    pub parses: usize,
    pub pending: Option<Revision>,
    pub review: Option<Range<usize>>,
    pub attribution: bool,
    pub budget: Duration,
    pub clipped: usize,
    pub affinity: Affinity,
    indexed: u64,
}
impl Editor {
    pub fn new(s: &str, live: bool, pos: usize) -> Self {
        let mut text = Text::new(1, Box::new(Memory(0, Rope::from_str(s))));
        text.sel = Selection::at(text.rope.char_to_byte(pos));
        let mut e = Self {
            pages: None,
            text,
            live,
            slots: vec![],
            heights: Heights::default(),
            scroll: 0.,
            visible: vec![],
            fonts: crate::layout::font_system(),
            math: MathEngine::new(),
            glyphs: SwashCache::new(),
            rev: Revision::default(),
            cost: Cost::default(),
            parses: 0,
            pending: None,
            review: None,
            attribution: false,
            budget: Duration::from_micros(16700),
            clipped: 0,
            affinity: Affinity::After,
            indexed: u64::MAX,
        };
        e.rebuild(None);
        e.layout(Some(VIEW / 2.), false);
        e
    }
    pub fn at(&self, byte: usize) -> usize {
        self.slots
            .partition_point(|s| s.base <= byte)
            .saturating_sub(1)
    }
    fn reconcile(&mut self, blocks: Vec<(usize, Block)>) {
        let old = &mut self.slots;
        let prefix = old
            .iter()
            .zip(&blocks)
            .take_while(|(s, (_, b))| s.block == *b)
            .count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(blocks[prefix..].iter().rev())
            .take_while(|(s, (_, b))| s.block == *b)
            .count();
        let n = blocks.len();
        let same = n == old.len();
        for i in 0..suffix {
            let j = old.len() - i - 1;
            old[j].base = blocks[n - i - 1].0;
        }
        let stop = old.len() - suffix;
        let changed = blocks
            .into_iter()
            .skip(prefix)
            .take(n - prefix - suffix)
            .map(|(base, b)| Slot::new(base, b));
        if same {
            for (i, mut slot) in changed.enumerate() {
                slot.height = old[prefix + i].height;
                old[prefix + i] = slot;
            }
        } else {
            old.splice(prefix..stop, changed);
            let t = Instant::now();
            self.heights = Heights::new(old.iter().map(|s| s.height));
            self.cost.height += t.elapsed();
        }
    }
    fn rebuild(&mut self, deadline: Option<Instant>) {
        self.parses += 1;
        let t = Instant::now();
        let result = index::parse(&self.text.raw, deadline);
        self.cost.parse += t.elapsed();
        let t = Instant::now();
        let before = self.cost.height;
        if let Some(blocks) = result {
            self.reconcile(blocks);
            self.indexed = self.text.rev
        } else {
            self.fallback()
        }
        self.cost.index += t.elapsed().saturating_sub(self.cost.height - before);
    }
    fn fallback(&mut self) {
        self.pending = Some(self.rev);
        self.indexed = u64::MAX;
        self.reconcile(index::plain(&self.text.raw));
    }
    fn modes(&mut self) {
        let sel = self.text.mark.as_ref().map_or(self.text.sel, |m| m.target);
        let range = sel.range();
        let first = self.at(range.start);
        let last = self.at(range.end);
        // Keep the block index immutable during composition.
        let joined = if first != last && self.text.mark.as_ref().is_some_and(|m| !m.text.is_empty())
        {
            Some(self.text.raw[self.slots[first].base..self.slots[last].range().end].to_owned())
        } else {
            None
        };
        let mut skip = false;
        for (i, s) in self.slots.iter_mut().enumerate() {
            let edge = range.is_empty()
                && self.text.mark.is_none()
                && self.review.is_none()
                && self.affinity == Affinity::After
                && (s.base..=s.range().end).contains(&sel.active)
                && backspace_target(&s.block.tokens, sel.active - s.base).is_some();
            let source = !self.live
                || !edge
                    && reveal(
                        s.base,
                        s.block.raw.len(),
                        sel.active,
                        &range,
                        self.review.as_ref(),
                    );
            let mark = if i == first
                && let Some(m) = &self.text.mark
                && !m.text.is_empty()
            {
                skip = true;
                Some(Token(
                    range.start - s.base..range.end - s.base,
                    Action::Mark(m.text.clone()),
                ))
            } else {
                None
            };
            let mode = Mode {
                joined: if i == first { joined.clone() } else { None },
                source,
                companion: source
                    && self.live
                    && i == first
                    && range.is_empty()
                    && self.text.mark.is_none()
                    && (s.block.display() || !s.block.rows.is_empty()),
                mark,
                skip: skip && i > first && i <= last,
            };
            if s.mode != mode {
                s.mode = mode;
                s.invalidate()
            }
        }
    }
    pub fn ensure(&mut self, i: usize) {
        let s = &mut self.slots[i];
        if s.geo.is_some() {
            return;
        }
        let g = Geometry::build(
            &s.block,
            &s.mode,
            &mut self.fonts,
            &mut self.math,
            &mut self.cost,
        );
        let t = Instant::now();
        s.measures = g.rows.iter().map(|r| r.height).collect();
        let h = s.measures.iter().sum();
        self.heights.update(i, h - s.height);
        s.height = h;
        s.geo = Some(g);
        self.cost.height += t.elapsed()
    }
    pub(crate) fn target(&self) -> (usize, usize) {
        let at = self
            .text
            .mark
            .as_ref()
            .map_or(self.text.sel.active, |m| m.target.range().start);
        let i = self.at(at);
        let s = &self.slots[i];
        let local = at - s.base;
        if let Some(m) = &self.text.mark
            && !m.text.is_empty()
        {
            return (i, local + m.cursor.as_ref().map_or(m.text.len(), |r| r.end));
        }
        (
            i,
            s.geo
                .as_ref()
                .and_then(|g| g.projection.map(local, true, self.affinity))
                .unwrap_or(local),
        )
    }
    pub(crate) fn caret_row(&self) -> Option<(usize, usize, Rect)> {
        let (i, d) = self.target();
        let g = self.slots[i].geo.as_ref()?;
        let mut fallback = None;
        for (j, row) in g.rows.iter().enumerate().filter(|(_, r)| !r.derived) {
            for l in &row.lines {
                if let Some(x) = l.caret(d, self.affinity == Affinity::After) {
                    let item = (
                        i,
                        j,
                        Rect {
                            x,
                            y: l.top,
                            h: l.height,
                        },
                    );
                    fallback = Some(item);
                    if l.cells.iter().any(|c| {
                        if self.affinity == Affinity::After {
                            c.bytes.start == d
                        } else {
                            c.bytes.end == d
                        }
                    }) {
                        return Some(item);
                    }
                }
            }
        }
        fallback
    }
    pub fn caret(&self) -> Option<Rect> {
        let (i, j, r) = self.caret_row()?;
        let f = self.visible.iter().find(|f| f.block == i && f.row == j)?;
        Some(Rect {
            x: f.x + r.x * f.scale,
            y: f.y + r.y * f.scale,
            h: r.h * f.scale,
        })
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let f = self.visible.iter().find(|f| {
            y >= f.y
                && y < f.y + self.slots[f.block].measures[f.row] * f.scale
                && x >= f.x
                && x <= f.x + WIDTH * f.scale
        })?;
        let s = &self.slots[f.block];
        let g = s.geo.as_ref()?;
        let row = &g.rows[f.row];
        if row.derived {
            return None;
        }
        let (x, y) = ((x - f.x) / f.scale, (y - f.y) / f.scale);
        let line = row.lines.iter().min_by(|a, b| {
            let dist = |l: &crate::layout::Line| {
                let dy = (l.top - y).max(y - l.top - l.height).max(0.);
                let dx = if row.columns > 0 {
                    (l.inset - x)
                        .max(x - l.inset - WIDTH / row.columns as f32)
                        .max(0.)
                } else {
                    0.
                };
                dy + dx
            };
            dist(a).total_cmp(&dist(b))
        })?;
        let mut hit = g.projection.hit(line, x);
        hit.byte += s.base;
        Some(hit)
    }
    pub fn layout(&mut self, anchor: Option<f32>, scrolling: bool) {
        let t = Instant::now();
        self.modes();
        self.cost.project += t.elapsed();
        if let Some(v) = self.pages {
            return self.paginate(v, anchor);
        }
        let n = self.slots.len();
        if let Some(y) = anchor {
            let i = self.target().0;
            self.ensure(i);
            if let Some((_, j, r)) = self.caret_row() {
                self.scroll =
                    self.heights.prefix(i) + self.slots[i].measures[..j].iter().sum::<f32>() + r.y
                        - y;
            }
        }
        self.scroll = self
            .scroll
            .clamp(0., (self.heights.prefix(n) - VIEW).max(0.));
        let first = self.heights.locate(self.scroll);
        let offset = self.scroll - self.heights.prefix(first);
        let start = self.heights.locate((self.scroll - VIEW).max(0.));
        let mut stop = start;
        while stop < n {
            self.ensure(stop);
            stop += 1;
            if stop > first
                && self.heights.prefix(stop) - self.heights.prefix(first) > offset + VIEW * 2.
            {
                break;
            }
        }
        let t = Instant::now();
        let desired = if let (Some(y), Some((i, j, r))) = (anchor, self.caret_row()) {
            self.heights.prefix(i) + self.slots[i].measures[..j].iter().sum::<f32>() + r.y - y
        } else {
            self.heights.prefix(first) + offset
        };
        self.scroll = desired.clamp(0., (self.heights.prefix(n) - VIEW).max(0.));
        if (desired - self.scroll).abs() > 0.5 && !scrolling {
            self.clipped += 1
        }
        self.visible.clear();
        for (i, s) in self.slots.iter_mut().enumerate() {
            if i < start || i >= stop {
                s.geo = None;
                continue;
            }
            let mut y = self.heights.prefix(i) - self.scroll;
            for (j, h) in s.measures.iter().enumerate() {
                if y + *h > 0. && y < VIEW {
                    self.visible.push(Fragment {
                        block: i,
                        row: j,
                        x: 60.,
                        y,
                        scale: 1.,
                    })
                }
                y += h
            }
        }
        self.cost.height += t.elapsed();
    }
    pub fn apply(&mut self, input: Input) -> (Option<f32>, bool) {
        self.cost = Cost::default();
        let mut anchor = self.caret().map(|r| r.y);
        let mut scroll = false;
        self.rev.projection += 1;
        let old = self.text.mark.is_some();
        match input {
            Input::Type(s) => {
                self.text.replace(&s);
            }
            Input::Undo => {
                self.text.undo();
            }
            Input::Preedit(t, c) => {
                self.text.preedit(&t, c);
            }
            Input::Commit(t) => {
                if let Some(m) = &self.text.mark {
                    self.text.commit(m.ticket, &t);
                }
            }
            Input::Cancel => self.text.cancel(),
            Input::Review(d) => self.review = d,
            Input::Arrange(v) => {
                assert!(v.columns > 0 && v.zoom > 0. && v.zoom.is_finite());
                self.pages = Some(v)
            }
            Input::Scroll(d) => {
                self.scroll += d;
                scroll = true;
                anchor = None;
                self.rev.scroll += 1
            }
            Input::Select(s) => {
                self.text.select(s);
                anchor = Some(VIEW / 2.)
            }
            Input::Arrow(right) => {
                let a = self.text.step(right);
                self.text.select(Selection::at(a));
                self.affinity = if right {
                    Affinity::After
                } else {
                    Affinity::Before
                }
            }
            Input::Click(x, y) => {
                if let Some(hit) = self.hit(x, y) {
                    self.affinity = if hit.target == Kind::Replacement {
                        Affinity::Before
                    } else {
                        hit.bias
                    };
                    self.text.select(Selection::at(hit.byte));
                    anchor = Some(
                        self.visible
                            .iter()
                            .find(|f| {
                                y >= f.y && y < f.y + self.slots[f.block].measures[f.row] * f.scale
                            })
                            .map_or(y, |f| f.y),
                    );
                }
            }
            Input::Backspace => {
                let a = self.text.sel.active;
                let s = &self.slots[self.at(a)];
                if self.text.sel.range().is_empty()
                    && self.live
                    && !s.mode.source
                    && backspace_target(&s.block.tokens, a - s.base).is_some()
                {
                    self.affinity = Affinity::Before
                } else if a > 0 || !self.text.sel.range().is_empty() {
                    if self.text.sel.range().is_empty() {
                        self.text.sel.anchor = self.text.step(false);
                    }
                    self.text.replace("");
                }
            }
        }
        if old || self.text.mark.is_some() {
            self.rev.composition += 1
        }
        self.rev.doc = self.text.rev;
        (anchor, scroll)
    }
    pub fn update(&mut self, anchor: Option<f32>, scroll: bool, received: Instant) {
        let deadline = received + self.budget;
        self.pending = None;
        if self.indexed != self.text.rev {
            self.rebuild(Some(deadline))
        }
        self.layout(anchor, scroll);
        if self.live
            && self.pending.is_none()
            && Instant::now() > deadline
            && (self.cost.math > Duration::ZERO || self.cost.parse > Duration::ZERO)
        {
            self.fallback();
            self.layout(anchor, scroll)
        }
    }
    pub fn finish(&mut self, token: Revision) -> bool {
        if self.rev != token || self.pending != Some(token) {
            return false;
        }
        let y = self.caret().map(|r| r.y);
        self.pending = None;
        self.rebuild(None);
        self.layout(y, false);
        true
    }
    pub fn handle(&mut self, input: Input) {
        let t = Instant::now();
        let (a, s) = self.apply(input);
        self.update(a, s, t);
        if let Some(token) = self.pending {
            self.finish(token);
        }
    }
}
impl Editor {
    pub fn show_source(&mut self) {
        let y = self.caret().map(|r| r.y);
        self.fallback();
        self.layout(y, false)
    }
}
