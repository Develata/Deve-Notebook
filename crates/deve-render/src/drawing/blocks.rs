//! Ink from the rows, frames and objects the queries see.

use crate::{
    Color, PreviewState, Rect, Segment,
    block::{Drawn, Laid, Set, Units, length, units},
    externals::{Look, Seen},
    preview::Picture,
    shown::{Base, Thing},
    source::model::Alert,
    table::Grid,
    text::{self, Style},
};

use super::{Draw, ExternalRect, Glyph, GlyphRun, Pen, rect};

/// The outline of an empty box, and how thick its line is.
fn frame(x: f32, y: f32, w: f32, h: f32) -> ([Segment; 5], f32) {
    let outline = [
        Segment::Move([x, y]),
        Segment::Line([x + w, y]),
        Segment::Line([x + w, y + h]),
        Segment::Line([x, y + h]),
        Segment::Close,
    ];
    (outline, w.min(h) * 0.1)
}

/// What a painter draws for a glyph of a row.
pub(crate) enum Ink {
    Glyph(Glyph),
    /// The box for a character that no face has, and how thick its line is.
    Missing([Segment; 5], f32),
}

impl text::Glyph {
    /// Of a row whose left edge and baseline are at `origin`.
    pub(crate) fn ink(&self, origin: [f32; 2]) -> Ink {
        let (x, y) = (origin[0] + self.x, origin[1] - self.y);
        if self.id == 0 {
            let size = self.size;
            let (x, y) = (x + 0.04 * size, y - 0.7 * size);
            let (outline, stroke) = frame(x, y, size * 0.5, size * 0.7);
            return Ink::Missing(outline, stroke);
        }
        Ink::Glyph(Glyph { id: self.id, x, y })
    }

    /// Its look, for a run without glyphs yet.
    pub(crate) fn run(&self, color: Color) -> GlyphRun {
        GlyphRun {
            face: self.face,
            size: self.size,
            weight: self.weight,
            embolden: self.embolden,
            slant: self.slant,
            color,
            glyphs: 0..0,
        }
    }
}

impl Pen<'_> {
    pub(super) fn block(&mut self, laid: &Laid, left: f32, top: Units) {
        let local = |y| units((y - self.origin[1]) / self.scale) - top;
        let rows = local(0.0).max(0)..local(self.out.viewport.height()).min(laid.height);
        self.part(laid, left, top, rows, 0..laid.height);
    }

    /// What `visible` has of the block. A formula with a smash can have ink
    /// anywhere, so it is painted whenever its line is one of `owned`. The clip
    /// says how much of it is seen.
    pub(super) fn part(
        &mut self,
        laid: &Laid,
        left: f32,
        top: Units,
        visible: std::ops::Range<Units>,
        owned: std::ops::Range<Units>,
    ) {
        self.frames(laid, left, top, visible.clone());
        let place = |set: &Set| laid.lines[set.row as usize];
        let smashed = laid.smashed.iter().map(|i| &laid.sets[*i as usize]);
        let mut others = smashed
            .filter(|set| {
                let line = place(set);
                let is_in = line.top < visible.end && line.top + line.height > visible.start;
                !is_in && owned.contains(&line.top)
            })
            .peekable();
        for row in laid.rows_in(visible.clone()) {
            while let Some(set) = others.next_if(|set| (set.row as usize) < row) {
                self.object(laid, set, left, length(top + place(set).baseline));
            }
            self.row(laid, row, left, top);
        }
        for set in others {
            self.object(laid, set, left, length(top + place(set).baseline));
        }
    }

    fn frames(&mut self, laid: &Laid, left: f32, top: Units, visible: std::ops::Range<Units>) {
        let palette = self.settings.palette;
        let em = self.settings.metrics.text.size;
        for frame in &laid.frames {
            if frame.top >= visible.end || frame.top + frame.height <= visible.start {
                continue;
            }
            let (start, end) = match frame.drawn {
                Drawn::Code | Drawn::Quote(_) => (
                    frame.top.max(visible.start),
                    (frame.top + frame.height).min(visible.end),
                ),
                _ => (frame.top, frame.top + frame.height),
            };
            let (x, y) = (left + frame.x, length(top + start));
            let (w, h) = (frame.width, length(end - start));
            match frame.drawn {
                Drawn::Code => self.background(rect(x, y, w, h), palette.panel),
                Drawn::Quote(alert) => {
                    let color = match alert {
                        None => palette.rule,
                        Some(Alert::Note) => palette.alerts[0],
                        Some(Alert::Tip) => palette.alerts[1],
                        Some(Alert::Important) => palette.alerts[2],
                        Some(Alert::Warning) => palette.alerts[3],
                        Some(Alert::Caution) => palette.alerts[4],
                    };
                    self.fill(rect(x, y, (em * 0.18).min(w), h), color);
                }
                Drawn::Rule => {
                    let thickness = (em * 0.08).min(h);
                    self.fill(
                        rect(x, y + (h - thickness) / 2.0, w, thickness),
                        palette.rule,
                    );
                }
                Drawn::Bullet => {
                    let r = (em * 0.16).min(w * 0.5);
                    let (x, y) = (x + w * 0.5, y + h * 0.5);
                    let k = r * 0.552_284_8;
                    self.path(
                        [
                            Segment::Move([x, y - r]),
                            Segment::Cubic([x + k, y - r], [x + r, y - k], [x + r, y]),
                            Segment::Cubic([x + r, y + k], [x + k, y + r], [x, y + r]),
                            Segment::Cubic([x - k, y + r], [x - r, y + k], [x - r, y]),
                            Segment::Cubic([x - r, y - k], [x - k, y - r], [x, y - r]),
                            Segment::Close,
                        ],
                        palette.accent,
                        None,
                        false,
                    );
                }
            }
        }
        if let Some(grid) = &laid.grid {
            self.grid(grid, left, top, visible.clone());
        }
    }

    fn row(&mut self, laid: &Laid, row: usize, left: f32, top: Units) {
        let line = laid.lines[row];
        let baseline = length(top + line.baseline);
        let font = laid.shown.base;
        if row == 0 {
            self.text(&laid.number.glyphs, left, baseline, Base::Text);
        }
        let data = &laid.sheet.rows[row];
        let glyphs = &laid.sheet.glyphs[data.glyphs.start as usize..data.glyphs.end as usize];
        self.text(glyphs, left, baseline, font);
        // A set and the corresponding object in the sheet have the same index.
        for set in &laid.sets[data.objects.start as usize..data.objects.end as usize] {
            self.object(laid, set, left, baseline);
        }
        self.decorations(laid, row, left, baseline);
    }

    fn grid(&mut self, grid: &Grid, left: f32, top: Units, visible: std::ops::Range<Units>) {
        let p = self.settings.palette;
        let thickness = self.settings.metrics.text.size * 0.06;
        let (Some(first), Some(last)) = (grid.edges.first(), grid.edges.last()) else {
            return;
        };
        let x = left + first;
        let width = last - first;
        let first = grid.bands.partition_point(|b| b.end <= visible.start);
        let last = grid.bands.partition_point(|b| b.start < visible.end);
        if first >= last {
            return;
        }
        let start = top + grid.bands[first].start;
        let end = top + grid.bands[last - 1].end;
        if first == 0 {
            self.background(
                rect(
                    x,
                    length(start),
                    width,
                    length(grid.bands[0].end - grid.bands[0].start),
                ),
                p.panel,
            );
        }
        for &at in &grid.edges {
            self.fill(
                rect(
                    left + at - thickness / 2.0,
                    length(start),
                    thickness,
                    length(end - start),
                ),
                p.rule,
            );
        }
        let lines = grid.bands[first..last].iter().map(|b| top + b.start);
        for y in lines.chain([end]) {
            self.fill(
                rect(x, length(y) - thickness / 2.0, width, thickness),
                p.rule,
            );
        }
    }

    fn ink(&self, style: Style, base: Base) -> Color {
        let p = self.settings.palette;
        if style.has(Style::ERROR) {
            p.error
        } else if style.has(Style::FAINT) {
            p.faint
        } else if style.has(Style::LINK) {
            p.link
        } else if style.has(Style::CODE) || base == Base::Code {
            p.code
        } else {
            p.text
        }
    }

    fn text(&mut self, glyphs: &[text::Glyph], left: f32, baseline: f32, base: Base) {
        for g in glyphs {
            let color = self.ink(g.style, base);
            match g.ink([left, baseline]) {
                Ink::Missing(outline, stroke) => self.path(outline, color, Some(stroke), false),
                Ink::Glyph(glyph) => self.glyph(glyph, g.run(color)),
            }
        }
    }

    fn decorations(&mut self, laid: &Laid, row: usize, left: f32, baseline: f32) {
        let line = laid.lines[row];
        let looks = &laid.shown.looks;
        let text = &laid.sheet.rows[row].text;
        let first = looks
            .partition_point(|look| look.start <= text.start)
            .saturating_sub(1);
        let ascent = length(line.ascent);
        for (i, look) in looks.iter().enumerate().skip(first) {
            if look.start >= text.end {
                break;
            }
            let style = look.style;
            let panel = style.has(Style::CODE) && laid.shown.base != Base::Code;
            if !panel && !style.has(Style::STRIKE) {
                continue;
            }
            let end = looks.get(i + 1).map_or(text.end, |next| next.start);
            laid.spans(row, &(look.start..end), &mut self.out.spans);
            for j in 0..self.out.spans.len() {
                let (a, b) = self.out.spans[j];
                let (x, width) = (left + a, b - a);
                if panel {
                    let height = length(line.ascent + line.descent);
                    self.background(
                        rect(x, baseline - ascent, width, height),
                        self.settings.palette.panel,
                    );
                }
                if style.has(Style::STRIKE) {
                    self.fill(
                        rect(x, baseline - ascent * 0.4, width, ascent * 0.08),
                        self.ink(style, laid.shown.base),
                    );
                }
            }
        }
    }

    fn box_at(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        let (outline, stroke) = frame(x, y, w, h);
        self.path(outline, color, Some(stroke), false);
    }

    fn object(&mut self, laid: &Laid, set: &Set, left: f32, baseline: f32) {
        let (x, em) = (left + set.x, set.size);
        let object = &laid.shown.objects[set.object as usize];
        match &object.thing {
            Thing::Formula(formula) => {
                let looks = &laid.shown.looks;
                let after = looks.partition_point(|look| look.start <= object.shown.start);
                let style = looks[..after].last().map_or(Style::default(), |l| l.style);
                let ink = self.ink(style, laid.shown.base);
                let parts = &laid.places[set.places.start as usize..set.places.end as usize];
                self.formula(formula, parts, [x, baseline], em, ink);
            }
            Thing::Image(seen) | Thing::Diagram(seen) => self.external(seen, x, baseline, em),
            Thing::TaskBox { checked } => {
                let color = self.settings.palette.accent;
                let (y, size) = (baseline - 0.8 * em, 0.8 * em);
                self.box_at(x, y, size, size, color);
                if *checked {
                    let at = |a, b| [x + a * size, y + b * size];
                    self.path(
                        [
                            Segment::Move(at(0.18, 0.48)),
                            Segment::Line(at(0.425, 0.75)),
                            Segment::Line(at(0.84, 0.2)),
                        ],
                        color,
                        Some(0.12 * size),
                        false,
                    );
                }
            }
            Thing::Footnote => {}
        }
    }

    fn external(&mut self, seen: &Seen, x: f32, baseline: f32, scale: f32) {
        let (size, ready) = match seen.look {
            Look::Open => (self.settings.metrics.placeholder, false),
            Look::Ready(size) => (size, true),
            Look::Blocked | Look::Failed => return,
        };
        let height = size.height() * scale;
        let rect = rect(x, baseline - height, size.width() * scale, height);
        if !ready {
            self.background(rect, self.settings.palette.placeholder);
        }
        self.out
            .content
            .push(Draw::External(self.out.externals.len()));
        self.out.externals.push(ExternalRect {
            id: seen.id,
            rect: self.placed(rect),
            ready,
            opacity: self.opacity,
        });
    }

    pub(super) fn preview(&mut self, picture: &Picture, area: Rect, left: f32, floating: bool) {
        let p = self.settings.palette;
        // The only overlay is a single formula. The row decoration pass
        // assumes that code panels can go to the background layer.
        self.overlay = floating;
        if floating {
            self.fill(area, p.floating);
        }
        self.opacity = if picture.state() == Some(PreviewState::Dimmed) {
            p.dimmed
        } else {
            255
        };
        let Some(shot) = picture.shot() else {
            let size = area.height.min(area.width) * 0.5;
            let x = area.x + area.width * 0.5;
            let y = area.y + area.height * 0.5;
            let r = size * 0.5;
            self.path(
                [
                    Segment::Move([x - r, y - r]),
                    Segment::Line([x + r, y + r]),
                    Segment::Move([x - r, y + r]),
                    Segment::Line([x + r, y - r]),
                ],
                p.error,
                Some(size * 0.15),
                false,
            );
            return;
        };
        let laid = &shot.laid;
        let origin = if floating {
            let Some(row) = laid.sheet.rows.first() else {
                return;
            };
            area.x + (area.width - (row.right - row.left)) * 0.5 - row.left
        } else {
            left
        };
        self.block(laid, origin, units(area.y));
    }
}
