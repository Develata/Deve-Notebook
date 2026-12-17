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
#[derive(Clone, Copy, Debug)]
pub enum Anchor {
    Caret(f32),
    Source { byte: usize, y: f32 },
}

pub struct Editor {
    late_math: Vec<usize>,
    feedback_anchor: Option<Anchor>,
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
    partial: bool,
}
impl Editor {
    pub fn new(s: &str, live: bool, pos: usize) -> Self {
        let mut text = Text::new(1, Box::new(Memory(0, Rope::from_str(s))));
        text.sel = Selection::at(boundary_after(s, text.rope.char_to_byte(pos)));
        let mut e = Self {
            late_math: vec![],
            feedback_anchor: None,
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
            partial: false,
        };
        e.rebuild(None);
        e.layout(Some(Anchor::Caret(VIEW / 2.)), false);
        e
    }
    pub fn at(&self, byte: usize) -> usize {
        self.slots
            .partition_point(|s| s.base <= byte)
            .saturating_sub(1)
    }
    fn reconcile(&mut self, blocks: Vec<(usize, Block)>) -> Range<usize> {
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
        prefix..n - suffix
    }
    fn rebuild(&mut self, deadline: Option<Instant>) {
        self.parses += 1;
        let t = Instant::now();
        let result = index::parse(&self.text.raw, deadline);
        self.cost.parse += t.elapsed();
        let t = Instant::now();
        let before = self.cost.height;
        if let Some(blocks) = result {
            let changed = self.reconcile(blocks);
            self.indexed = self.text.rev;
            self.partial = false;
            if self.live && deadline.is_some_and(|d| t >= d) && !changed.is_empty() {
                for slot in &mut self.slots[changed] {
                    slot.late = true;
                }
                self.pending = Some(self.rev);
            }
        } else {
            // Cooperative cancellation. Keep the surrounding slots (including their
            // measured heights) and patch only the splice until the full parse.
            let (old, end) = &self.text.splice;
            let i = self.at(old.start);
            let j = self.at(old.end);
            let start = self.slots[i].base;
            let stop = end + (self.slots[j].range().end - old.end);
            let slot = &mut self.slots[i];
            slot.block = Block::source(&self.text.raw[start..stop]);
            slot.late = true;
            slot.invalidate();
            if j > i {
                // Only slots consumed by the replacement disappear. Rebuild the
                // Fenwick tree from the retained measurements, never estimates.
                self.slots.drain(i + 1..=j);
                let start = Instant::now();
                self.heights = Heights::new(self.slots.iter().map(|s| s.height));
                self.cost.height += start.elapsed();
            }
            for slot in &mut self.slots[i + 1..] {
                slot.base = slot.base - old.end + end;
            }
            self.pending = Some(self.rev);
            self.indexed = self.text.rev;
            self.partial = true;
        }
        self.cost.index += t.elapsed().saturating_sub(self.cost.height - before);
    }
    fn clear_feedback(&mut self) {
        if self.pending.take().is_some() {
            for s in &mut self.slots {
                s.late = false;
                s.reserved_first = 0.;
            }
        }
        self.feedback_anchor = None;
        self.late_math.clear();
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
            let source = s.raster_error
                || s.late
                || !self.live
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
                companion: !s.raster_error
                    && !s.late
                    && source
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
        let mut g = Geometry::build(
            &s.block,
            &s.mode,
            &mut self.fonts,
            &mut self.math,
            &mut self.cost,
        );
        let t = Instant::now();
        if s.raster_error {
            g.projection.errors += 1;
        }
        if s.late
            && let Some(row) = g.rows.first_mut()
            && let Some(line) = row.lines.first_mut()
        {
            // Keep the top of a partially clipped tall object visible in source mode.
            row.height = row.height.max(s.reserved_first);
            line.height = line.height.max(s.reserved_first);
        }
        if g.projection.math_time > self.budget && !g.projection.run.objects.is_empty() {
            self.late_math.push(i);
        }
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
        self.position_row(i, d, self.affinity)
    }
    fn position_row(&self, i: usize, d: usize, bias: Affinity) -> Option<(usize, usize, Rect)> {
        let g = self.slots[i].geo.as_ref()?;
        let mut fallback = None;
        for (j, row) in g.rows.iter().enumerate().filter(|(_, r)| !r.derived) {
            for l in &row.lines {
                if let Some(x) = l.caret(d, bias == Affinity::After) {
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
                        if bias == Affinity::After {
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
    pub(crate) fn first_text(&self) -> Option<Anchor> {
        self.visible
            .iter()
            .filter_map(|f| {
                let slot = &self.slots[f.block];
                let g = slot.geo.as_ref()?;
                let row = &g.rows[f.row];
                if row.derived {
                    return None;
                }
                let (y, line) = row
                    .lines
                    .iter()
                    .filter_map(|l| {
                        let y = f.y + l.top * f.scale;
                        (!l.cells.is_empty() && y + l.height * f.scale > 0. && y < VIEW)
                            .then_some((y, l))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))?;
                let byte = slot.base + g.projection.map(line.start, false, Affinity::After)?;
                Some((y, byte))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(y, byte)| Anchor::Source { byte, y })
    }
    pub(crate) fn anchor_row(&mut self, anchor: Anchor) -> Option<(usize, usize, f32, f32)> {
        let (i, j, r, y) = match anchor {
            Anchor::Caret(y) => {
                self.ensure(self.target().0);
                let (i, j, r) = self.caret_row()?;
                (i, j, r, y)
            }
            Anchor::Source { byte, y } => {
                let i = self.at(byte);
                self.ensure(i);
                let s = &self.slots[i];
                let d = s
                    .geo
                    .as_ref()?
                    .projection
                    .map(byte - s.base, true, Affinity::After)?;
                let (_, j, r) = self.position_row(i, d, Affinity::After)?;
                (i, j, r, y)
            }
        };
        Some((i, j, r.y, y))
    }
    pub fn layout(&mut self, anchor: Option<Anchor>, scrolling: bool) {
        let t = Instant::now();
        self.modes();
        self.cost.project += t.elapsed();
        if let Some(v) = self.pages {
            return self.paginate(v, anchor);
        }
        let n = self.slots.len();
        let pinned = anchor
            .and_then(|a| self.anchor_row(a))
            .map(|(i, j, top, y)| (i, self.slots[i].measures[..j].iter().sum::<f32>() + top - y));
        if let Some((i, offset)) = pinned {
            self.scroll = self.heights.prefix(i) + offset;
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
        let (i, offset) = pinned.unwrap_or((first, offset));
        let desired = self.heights.prefix(i) + offset;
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
    pub fn apply(&mut self, input: Input) -> (Option<Anchor>, bool) {
        self.cost = Cost::default();
        let mut anchor = self.caret().map(|r| Anchor::Caret(r.y));
        let top = matches!(
            input,
            Input::Type(_) | Input::Backspace | Input::Undo | Input::Commit(_)
        )
        .then(|| self.first_text())
        .flatten();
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
                if self.text.select(s) {
                    anchor = Some(Anchor::Caret(VIEW / 2.))
                }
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
                    anchor = Some(Anchor::Caret(
                        self.visible
                            .iter()
                            .find(|f| {
                                y >= f.y && y < f.y + self.slots[f.block].measures[f.row] * f.scale
                            })
                            .map_or(y, |f| f.y),
                    ));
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
        if self.rev.doc != self.text.rev
            && let Some(Anchor::Source { byte, y }) = top
        {
            let (old, end) = &self.text.splice;
            let byte = if byte < old.start {
                byte
            } else if byte >= old.end {
                byte - old.end + end
            } else {
                old.start
            };
            anchor = Some(Anchor::Source { byte, y });
        }
        self.rev.doc = self.text.rev;
        (anchor, scroll)
    }
    pub fn update(&mut self, anchor: Option<Anchor>, scroll: bool, received: Instant) {
        self.clear_feedback();
        if self.indexed != self.text.rev {
            self.rebuild(Some(received + self.budget))
        } else if self.partial {
            self.rebuild(None)
        }
        self.layout(anchor, scroll);
        if self.pending.is_some() {
            self.feedback_anchor = anchor;
        }
        if !self.late_math.is_empty() {
            let late = std::mem::take(&mut self.late_math);
            self.show_source(&late)
        }
    }
    pub fn show_source(&mut self, blocks: &[usize]) {
        if blocks.is_empty() {
            return;
        }
        let anchor = self.first_text();
        if self.pending.is_none() {
            self.feedback_anchor = anchor;
        }
        for &i in blocks {
            let slot = &mut self.slots[i];
            slot.reserved_first = slot.measures.first().copied().unwrap_or(0.);
            slot.late = true;
        }
        self.pending = Some(self.rev);
        self.layout(anchor, false);
    }
    pub fn finish(&mut self, token: Revision) -> bool {
        if self.rev != token || self.pending != Some(token) {
            return false;
        }
        let anchor = self.feedback_anchor.or_else(|| self.first_text());
        self.clear_feedback();
        if self.partial {
            self.rebuild(None);
        }
        self.layout(anchor, false);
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
