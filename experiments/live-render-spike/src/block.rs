use crate::{
    index::{self, Block},
    layout::*,
    mapping::*,
    math::*,
};
use cosmic_text::FontSystem;
use std::{
    ops::Range,
    time::{Duration, Instant},
};
pub const WIDTH: f32 = 680.;
#[derive(Default, Debug)]
pub struct Row {
    pub lines: Vec<Line>,
    pub height: f32,
    pub columns: usize,
    pub derived: bool,
}
#[derive(Debug)]
pub struct Geometry {
    pub projection: Projection,
    pub rows: Vec<Row>,
}
#[derive(Default, Debug, PartialEq, Clone)]
pub struct Mode {
    pub joined: Option<String>,
    pub source: bool,
    pub companion: bool,
    pub mark: Option<Token>,
    pub skip: bool,
}
#[derive(Default, Debug)]
pub struct Cost {
    pub parse: Duration,
    pub index: Duration,
    pub project: Duration,
    pub shape: Duration,
    pub math: Duration,
    pub height: Duration,
    pub page: Duration,
    pub built: usize,
    pub reflow: usize,
}
impl Geometry {
    pub fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.rows.capacity() * size_of::<Row>()
            + self.projection.run.text.capacity()
            + self.projection.pieces.capacity() * size_of::<Piece>()
            + self.projection.run.objects.capacity() * size_of::<Object>()
            + self
                .rows
                .iter()
                .map(|r| {
                    r.lines.capacity() * size_of::<Line>()
                        + r.lines
                            .iter()
                            .map(|l| {
                                l.cells.capacity() * size_of::<Cell>()
                                    + l.glyphs.capacity() * size_of::<cosmic_text::LayoutGlyph>()
                            })
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
    pub fn build(
        b: &Block,
        mode: &Mode,
        fonts: &mut FontSystem,
        math: &mut MathEngine,
        cost: &mut Cost,
    ) -> Self {
        cost.built += 1;
        if mode.skip {
            return Self {
                projection: Projection::default(),
                rows: vec![],
            };
        }
        let start = Instant::now();
        let mut rows = vec![];
        let size = b.size();
        let tokens = if mode.source {
            mode.mark.as_slice()
        } else {
            &b.tokens
        };
        let mut p = Projection::build(
            mode.joined.as_deref().unwrap_or(&b.raw),
            tokens,
            math,
            size,
            WIDTH,
        );
        let mut table = !mode.source && !b.rows.is_empty();
        let mut companion = None;
        if mode.companion {
            let end = b.raw.len();
            if b.display()
                && let Some(Token(_, Action::Math(tex, k))) = b
                    .tokens
                    .iter()
                    .find(|t| matches!(t.1, Action::Math(_, MathKind::Display)))
            {
                let i = p.run.text.len();
                let t = Instant::now();
                let result = Object::measure(math, i, tex.clone(), *k, size, WIDTH);
                p.math_time += t.elapsed();
                if let Ok(o) = result {
                    p.run.objects.push(o);
                    p.push(end..end, "\u{fffc}", Kind::Companion);
                    companion = Some(i..i + 3);
                }
            } else if !b.rows.is_empty() {
                table = true
            }
        }
        if !mode.source {
            for (r, k) in &b.styles {
                if let (Some(a), Some(z)) = (
                    p.map(r.start, true, Affinity::After),
                    p.map(r.end, true, Affinity::Before),
                ) && a < z
                {
                    p.run.styles.push((a..z, *k))
                }
            }
        }
        if p.run.objects.is_empty() && p.errors == 0 {
            cost.project += start.elapsed()
        } else {
            cost.math += start.elapsed()
        }
        let start = Instant::now();
        let mut failed = false;
        if !table || mode.source {
            let stop = companion.as_ref().map_or(p.run.text.len(), |r| r.start);
            let text = &p.run.text[..stop];
            let mut starts = index::starts(text);
            if starts.len() > 1 && starts.last() == Some(&stop) && b.raw.ends_with(['\n', '\r']) {
                starts.pop();
            }
            for (i, &a) in starts.iter().enumerate() {
                let z = starts.get(i + 1).copied().unwrap_or(stop);
                let len = text[a..z].trim_end_matches(['\r', '\n']).len();
                if let Some(lines) = p
                    .run
                    .shape(fonts, a..a + len, size, WIDTH)
                    .filter(|l| !l.is_empty())
                {
                    for l in lines {
                        rows.push(Row {
                            height: l.height.ceil(),
                            lines: vec![l],
                            ..Default::default()
                        })
                    }
                } else if mode.source && !mode.companion {
                    p.errors += 1;
                    let line = Line::placeholder(a..a + len, size);
                    rows.push(Row {
                        height: line.height,
                        lines: vec![line],
                        ..Default::default()
                    });
                } else {
                    failed = true
                }
            }
        }
        if let Some(r) = companion {
            if let Some(lines) = p.run.shape(fonts, r, size, WIDTH).filter(|l| !l.is_empty()) {
                rows.push(Row {
                    height: lines.iter().map(|l| l.height.ceil()).sum(),
                    lines,
                    derived: true,
                    ..Default::default()
                });
            } else {
                failed = true;
            }
        }
        if table {
            let cols = b.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            let w = WIDTH / cols as f32;
            for row in &b.rows {
                let mut group = Row {
                    columns: cols,
                    height: 24.,
                    derived: mode.source,
                    ..Default::default()
                };
                for (j, r) in row.iter().enumerate() {
                    let a = p.map(r.start, true, Affinity::After).unwrap_or(0);
                    let z = p.map(r.end, true, Affinity::Before).unwrap_or(a);
                    if a > z {
                        failed = true;
                        break;
                    }
                    let mut top = 3.;
                    if let Some(lines) = p
                        .run
                        .shape(fonts, a..z, size, (w - 8.).max(1.))
                        .filter(|l| !l.is_empty())
                    {
                        for mut l in lines {
                            l.inset = j as f32 * w + 4.;
                            l.top = top;
                            top += l.height;
                            group.lines.push(l)
                        }
                        group.height = group.height.max((top + 3.).ceil())
                    } else {
                        failed = true
                    }
                }
                rows.push(group)
            }
        }
        cost.shape += start.elapsed();
        if (failed || rows.is_empty()) && (!mode.source || mode.companion) {
            let mut g = Self::build(
                b,
                &Mode {
                    source: true,
                    companion: false,
                    ..mode.clone()
                },
                fonts,
                math,
                cost,
            );
            g.projection.errors += 1;
            return g;
        }
        Self {
            projection: p,
            rows,
        }
    }
}
pub struct Slot {
    pub late: bool,
    pub(crate) raster_error: bool,
    pub(crate) reserved_first: f32,
    pub breaks: Option<crate::pages::Breaks>,
    pub base: usize,
    pub block: Block,
    pub mode: Mode,
    pub geo: Option<Geometry>,
    pub height: f32,
    pub measures: Vec<f32>,
}
impl Slot {
    pub fn new(base: usize, block: Block) -> Self {
        let height =
            (block.raw.lines().count().max(1) + block.raw.chars().count() / 60) as f32 * 27.;
        Self {
            late: false,
            raster_error: false,
            reserved_first: 0.,
            breaks: None,
            base,
            block,
            geo: None,
            height,
            mode: Mode::default(),
            measures: vec![],
        }
    }
    pub fn range(&self) -> Range<usize> {
        self.base..self.base + self.block.raw.len()
    }
    pub fn invalidate(&mut self) {
        self.geo = None;
        self.measures.clear();
        self.breaks = None
    }
}
