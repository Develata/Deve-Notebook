//! Geometry is in logical units. All offsets here are projected UTF-8 bytes.
use crate::math::*;
use cosmic_text::{Attrs, AttrsList, FontSystem, Hinting, LayoutGlyph, ShapeLine, Shaping, Wrap};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

pub fn font_system() -> FontSystem {
    use cosmic_text::skrifa::prelude::*;
    // Inspect the same unscaled metrics as cosmic-text, without caching every font.
    // Rebuild the fallback index after filtering the in-process database.
    let (locale, mut db) = FontSystem::new().into_locale_and_db();
    let rejected: Vec<_> = db
        .faces()
        .filter(|f| {
            db.with_face_data(f.id, |data, index| {
                FontRef::from_index(data, index).is_ok_and(|font| {
                    let m = font.metrics(Size::unscaled(), LocationRef::default());
                    m.units_per_em != 0 && m.ascent.is_finite() && m.descent.is_finite()
                })
            }) != Some(true)
        })
        .map(|f| f.id)
        .collect();
    for id in rejected {
        db.remove_face(id);
    }
    FontSystem::new_with_locale_and_db(locale, db)
}
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub at: usize,
    pub tex: Arc<str>,
    pub kind: MathKind,
    pub size: f32,
    pub width: f32,
    pub up: f32,
    pub down: f32,
}
impl Object {
    pub fn measure(
        math: &mut MathEngine,
        at: usize,
        tex: Arc<str>,
        kind: MathKind,
        size: f32,
        width: f32,
    ) -> Result<Self, MathError> {
        let ([w, a, d], _) = math.logical(tex.clone(), kind)?;
        let size = size.min(width / w);
        math.measure(tex.clone(), kind, size)?;
        Ok(Self {
            at,
            tex,
            kind,
            size,
            width: w * size,
            up: a * size,
            down: d * size,
        })
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub bytes: Range<usize>,
    pub left: f32,
    pub right: f32,
    pub rtl: bool,
}
impl Cell {
    pub fn edge(&self, end: bool) -> f32 {
        if end ^ self.rtl {
            self.right
        } else {
            self.left
        }
    }
    pub fn hit(&self, x: f32) -> usize {
        if (x > (self.left + self.right) * 0.5) ^ self.rtl {
            self.bytes.end
        } else {
            self.bytes.start
        }
    }
}
#[derive(Debug, Default)]
pub struct Line {
    pub start: usize,
    pub placeholder: bool,
    pub height: f32,
    pub baseline: f32,
    pub glyphs: Vec<LayoutGlyph>,
    pub cells: Vec<Cell>,
    pub inset: f32,
    pub top: f32,
}
impl Line {
    pub(crate) fn placeholder(bytes: Range<usize>, size: f32) -> Self {
        Self {
            start: bytes.start,
            height: (size * 1.4).ceil(),
            baseline: size,
            placeholder: true,
            cells: vec![Cell {
                bytes,
                left: 0.,
                right: size,
                rtl: false,
            }],
            ..Self::default()
        }
    }
    pub fn hit(&self, x: f32) -> usize {
        let x = x - self.inset;
        self.cells
            .iter()
            .min_by(|a, b| {
                let distance = |c: &Cell| (c.left - x).max(x - c.right);
                distance(a).total_cmp(&distance(b))
            })
            .map_or(self.start, |c| c.hit(x))
    }
    pub fn caret(&self, at: usize, after: bool) -> Option<f32> {
        let edge = |end: bool| {
            self.cells
                .iter()
                .find(|c| {
                    if end {
                        c.bytes.end == at
                    } else {
                        c.bytes.start == at
                    }
                })
                .map(|c| c.edge(end) + self.inset)
        };
        edge(!after)
            .or_else(|| edge(after))
            .or_else(|| (self.cells.is_empty() && at == self.start).then_some(self.inset))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Bold,
    Italic,
    Link,
    Code,
}
#[derive(Debug, Default)]
pub struct Inline {
    pub text: String,
    pub objects: Vec<Object>,
    pub styles: Vec<(Range<usize>, Style)>,
}
impl Inline {
    pub fn shape(
        &self,
        fonts: &mut FontSystem,
        bytes: Range<usize>,
        size: f32,
        width: f32,
    ) -> Option<Vec<Line>> {
        let offset = bytes.start;
        let source = &self.text[bytes.clone()];
        #[cfg(test)]
        if source == "[test:shape-error]" {
            return None;
        }
        // Bidi class B inside a logical line can trigger ShapeLine's mixed-paragraph
        // assertion. Substitute equal-byte-width spaces for shaping only.
        let normalized;
        let text = if source.contains(['\n', '\r', '\u{85}', '\u{2029}', '\x1c', '\x1d', '\x1e']) {
            normalized = source
                .replace('\u{85}', "\u{a0}")
                .replace('\u{2029}', "\u{2002}")
                .replace(['\n', '\r', '\x1c', '\x1d', '\x1e'], " ");
            &normalized[..]
        } else {
            source
        };
        let base = Attrs::new();
        let mut attrs = AttrsList::new(&base);
        for (r, style) in &self.styles {
            let a = r.start.max(offset);
            let b = r.end.min(bytes.end);
            if a >= b {
                continue;
            }
            let styled = match style {
                Style::Bold => Attrs::new().weight(cosmic_text::Weight::BOLD),
                Style::Italic => Attrs::new().style(cosmic_text::Style::Italic),
                Style::Link => Attrs::new().color(cosmic_text::Color::rgb(15, 88, 170)),
                Style::Code => Attrs::new().family(cosmic_text::Family::Monospace),
            };
            attrs.add_span(a - offset..b - offset, &styled);
        }
        let mut count = 0;
        for (id, o) in self
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| bytes.contains(&o.at))
        {
            let i = o.at - offset;
            attrs.add_span(i..i + 3, &Attrs::new().metadata(id + 1));
            count += 1;
        }
        let mut shaped = ShapeLine::new(fonts, text, &attrs, Shaping::Advanced, 4);
        for g in shaped
            .spans
            .iter_mut()
            .flat_map(|s| &mut s.words)
            .flat_map(|w| &mut w.glyphs)
        {
            if g.metadata != 0 {
                let o = &self.objects[g.metadata - 1];
                if g.start + offset != o.at || g.end != g.start + 3 {
                    return None;
                }
                g.x_advance = o.width / size;
                g.ascent = o.up / size;
                g.descent = o.down / size;
                count = usize::checked_sub(count, 1)?;
            }
            if ![g.x_advance, g.ascent, g.descent, g.x_offset, g.y_offset]
                .into_iter()
                .all(f32::is_finite)
            {
                return None;
            }
        }
        if count != 0 {
            return None;
        }
        let bounds: Vec<_> = source
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([source.len()])
            .collect();
        let mut lines = Vec::new();
        for mut l in shaped.layout(
            size,
            Some(width),
            Wrap::WordOrGlyph,
            None,
            None,
            Hinting::Disabled,
        ) {
            let mut cells: Vec<Cell> = vec![];
            for g in &mut l.glyphs {
                let a = bounds.partition_point(|&i| i <= g.start).saturating_sub(1);
                let b = bounds.partition_point(|&i| i < g.end);
                let rtl = g.level.is_rtl();
                for i in a..b {
                    let j = if rtl { b - i - 1 } else { i - a };
                    let w = g.w / (b - a) as f32;
                    let x = g.x + w * j as f32;
                    let r = offset + bounds[i]..offset + bounds[i + 1];
                    if let Some(c) = cells.last_mut().filter(|c| c.bytes == r) {
                        c.left = c.left.min(x);
                        c.right = c.right.max(x + w);
                    } else {
                        cells.push(Cell {
                            bytes: r,
                            left: x,
                            right: x + w,
                            rtl,
                        })
                    }
                }
                g.start += offset;
                g.end += offset;
            }
            let baseline = l.max_ascent.max(size) + 2.;
            lines.push(Line {
                start: cells.iter().map(|c| c.bytes.start).min().unwrap_or(offset),
                height: baseline + l.max_descent.max(size * 0.32) + 2.,
                baseline,
                glyphs: l.glyphs,
                cells,
                ..Default::default()
            });
        }
        Some(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_metrics() {
        let mut fonts = FontSystem::new();
        let mut math = MathEngine::new();
        for (prefix, suffix, width) in [
            ("中a", "אבג nihao e\u{301}👩‍💻", 96.),
            ("مرحبا", " אבג", 100.),
            ("ffi ", "漢字", 320.),
            ("", "", 28.),
        ] {
            let mut run = Inline {
                text: prefix.into(),
                ..Default::default()
            };
            for tex in [r"\frac{1}{x}", r"\sum_{i=1}^{999}i"] {
                run.objects.push(
                    Object::measure(
                        &mut math,
                        run.text.len(),
                        tex.into(),
                        MathKind::Inline,
                        18.,
                        width,
                    )
                    .unwrap(),
                );
                run.text.push('\u{fffc}');
            }
            run.text.push_str(suffix);
            let lines = run
                .shape(&mut fonts, 0..run.text.len(), 18., width)
                .unwrap();
            let mut seen = vec![];
            for l in &lines {
                for g in &l.glyphs {
                    if g.metadata > 0 {
                        let o = &run.objects[g.metadata - 1];
                        assert!(
                            (g.w - o.width).abs() < 0.01
                                && l.baseline >= o.up
                                && l.height >= l.baseline + o.down
                        );
                        assert!(g.x >= -0.01 && g.x + g.w <= width + 0.01, "{g:?}");
                        seen.push(o.at);
                    }
                }
                for c in &l.cells {
                    if c.right - c.left > 0.1 {
                        for end in [false, true] {
                            let x = c.edge(end) * 0.9 + c.edge(!end) * 0.1;
                            let at = l.hit(x);
                            assert_eq!(at, if end { c.bytes.end } else { c.bytes.start });
                            assert!((l.caret(at, !end).unwrap() - c.edge(end)).abs() < 0.1);
                        }
                    }
                }
            }
            seen.sort();
            assert_eq!(seen, vec![prefix.len(), prefix.len() + 3]);
            if width == 28. {
                assert!(lines.len() >= 2)
            }
            if prefix == "مرحبا" {
                assert!(
                    lines
                        .iter()
                        .flat_map(|l| &l.cells)
                        .any(|c| c.rtl && c.hit(c.left) == c.bytes.end)
                );
            }
        }
    }
    #[test]
    fn environment() {
        let mut m = MathEngine::new();
        m.env.definitions = r"\def\foo{x}".into();
        let a = m.logical(r"\foo".into(), MathKind::Inline).unwrap();
        m.env.definitions = r"\def\foo{xxx}".into();
        let b = m.logical(r"\foo".into(), MathKind::Inline).unwrap();
        assert!(a.0[0] < b.0[0]);
        m.env.number = 7;
        let (_, n) = m
            .logical(
                r"\begin{align}x&=1\\y&=2\end{align}".into(),
                MathKind::Display,
            )
            .unwrap();
        assert_eq!(n, 9);
    }
}
