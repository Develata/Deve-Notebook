//! Ink of formulas that suppress height or depth. These bounds are
//! relative to the placed baseline. They never change line metrics.

use super::{Laid, Thing, Units, units};
use crate::Segment;
use crate::{
    fonts::{Book, OUTLINE_EM},
    math::{Face, Formula, Shape, State},
};
use cosmic_text::skrifa::outline::OutlinePen;
use std::collections::HashMap;
use std::ops::Range;

/// Disjoint vertical intervals in 1/64 units. For a set their origin
/// is the baseline. For a measured block it is the top of the block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Spill(Box<[Range<Units>]>);

impl Spill {
    pub(crate) fn union(mut spans: Vec<Range<Units>>) -> Self {
        spans.sort_unstable_by_key(|span| span.start);
        let mut n = 0;
        for i in 0..spans.len() {
            if spans[i].is_empty() {
                continue;
            }
            if n > 0 && spans[i].start <= spans[n - 1].end {
                spans[n - 1].end = spans[n - 1].end.max(spans[i].end);
            } else {
                spans.swap(n, i);
                n += 1;
            }
        }
        spans.truncate(n);
        Self(spans.into_boxed_slice())
    }

    pub(crate) fn extent(&self) -> Option<Range<Units>> {
        Some(self.0.first()?.start..self.0.last()?.end)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn overlaps(&self, window: Range<Units>) -> bool {
        if window.is_empty() {
            return false;
        }
        let i = self.0.partition_point(|s| s.end <= window.start);
        self.0.get(i).is_some_and(|s| s.start < window.end)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Overhang {
    pub index: u32,
    pub spans: Spill,
    /// A host bitmap or outline may extend beyond all known bounds.
    pub uncertain: bool,
}

impl Laid {
    /// A sheet can own only whole lines and whole table bands. The
    /// tops inside a band need not be sorted (the second cell can start
    /// above the last line of the first), but every break partitions
    /// them. Do not scan all the other sheets of a long block.
    pub(crate) fn owned_overhangs(&self, owned: Range<Units>) -> &[Overhang] {
        if owned.start == 0 && owned.end >= self.height {
            return &self.overhangs;
        }
        let cut = |y| {
            self.overhangs.partition_point(|o| {
                let row = self.sets[o.index as usize].row;
                self.lines[row as usize].top < y
            })
        };
        &self.overhangs[cut(owned.start)..cut(owned.end)]
    }

    /// Outside the laid-out margin only measured ink can keep an owner
    /// alive. A face with colour tables is not evidence of a bitmap
    /// extending to every point of the document.
    pub(crate) fn reaches(&self, window: Range<Units>, near: bool) -> bool {
        self.overhangs.iter().any(|o| {
            let row = self.sets[o.index as usize].row;
            let y = self.lines[row as usize].baseline;
            (near && o.uncertain) || o.spans.overlaps(window.start - y..window.end - y)
        })
    }

    /// Only measured ink reaching outside the block needs an index.
    /// A plain block does not allocate.
    pub(crate) fn spill(&self, companion: Option<&Self>) -> Spill {
        let mut outside = Vec::new();
        self.include(0, self.height, &mut outside);
        if let Some(shot) = companion {
            shot.include(self.room, self.height, &mut outside);
        }
        Spill::union(outside)
    }

    fn include(&self, at: Units, height: Units, outside: &mut Vec<Range<Units>>) {
        for ink in &self.overhangs {
            let set = &self.sets[ink.index as usize];
            let y = at + self.lines[set.row as usize].baseline;
            for span in &ink.spans.0 {
                let placed = (y + span.start)..(y + span.end);
                if placed.start < 0 || placed.end > height {
                    outside.push(placed);
                }
            }
        }
    }

    pub(super) fn find_overhangs(&mut self, book: &Book) {
        // One pass over each distinct outline used by a smash. No
        // persistent glyph cache and no allocation for ordinary blocks.
        let mut seen = HashMap::new();
        let mut measure = |face| *seen.entry(face).or_insert_with(|| glyph(book, face));
        self.overhangs = self
            .sets
            .iter()
            .enumerate()
            .filter_map(|(index, set)| {
                let object = &self.shown.objects[set.object as usize];
                let Thing::Formula(formula) = &object.thing else {
                    return None;
                };
                if !formula.smashed {
                    return None;
                }
                let parts = &self.places[set.places.start as usize..set.places.end as usize];
                let (spans, uncertain) = vertical(&mut measure, formula, set.size, parts);
                let line = self.lines[set.row as usize];
                let outside = spans.extent().is_some_and(|e| {
                    e.start + line.baseline < line.top
                        || e.end + line.baseline > line.top + line.height
                });
                (uncertain || outside).then_some(Overhang {
                    index: index as u32,
                    spans,
                    uncertain,
                })
            })
            .collect();
    }
}

fn vertical(
    measure: &mut impl FnMut(Face) -> GlyphBounds,
    formula: &Formula,
    em: f32,
    places: &[[f32; 2]],
) -> (Spill, bool) {
    let mut spans: Vec<Range<Units>> = Vec::new();
    let mut uncertain = false;
    let mut include = |a: f32, b: f32| {
        let pad = (8.0 * f32::EPSILON * a.abs().max(b.abs()).max(em)).max(1.0 / 64.0);
        let range = (units(a.min(b) - pad) - 1)..(units(a.max(b) + pad) + 1);
        // Coalesce long rows of touching glyphs before sorting.
        if let Some(last) = spans.last_mut()
            && range.start <= last.end
            && last.start <= range.end
        {
            last.start = last.start.min(range.start);
            last.end = last.end.max(range.end);
        } else {
            spans.push(range);
        }
    };
    for ((_, items), [_, dy]) in formula.parts().zip(places) {
        for item in items {
            let y = (dy + item.y) * em;
            match &item.shape {
                Shape::Glyph { face, scale } => {
                    let glyph = measure(*face);
                    uncertain |= glyph.color;
                    if let Some([a, b]) = glyph.extent {
                        include(y + a * (scale * em), y + b * (scale * em));
                    }
                }
                Shape::Rect { height, .. } => include(y, y + height * em),
                Shape::Line { thickness, .. } => {
                    let half = thickness * em * 0.5;
                    include(y - half, y + half);
                }
                Shape::Path { segments, fill } => {
                    if let Some([a, b]) = path(segments) {
                        // Béziers lie in the hull of their controls. A
                        // stroke is 0.05 em with a miter limit of four.
                        let extra = if *fill { 0.0 } else { 0.2 * em };
                        include(y + a * em - extra, y + b * em + extra);
                    }
                }
            }
        }
    }
    if formula.state == State::Marked {
        let end = formula.descent * em;
        include(end - 0.09 * em, end);
    }
    (Spill::union(spans), uncertain)
}

fn path(segments: &[Segment]) -> Option<[f32; 2]> {
    let (mut a, mut b) = (f32::INFINITY, f32::NEG_INFINITY);
    let mut add = |[_, y]: [f32; 2]| {
        a = a.min(y);
        b = b.max(y);
    };
    for &s in segments {
        match s {
            Segment::Move(p) | Segment::Line(p) => add(p),
            Segment::Quad(p, q) => {
                add(p);
                add(q);
            }
            Segment::Cubic(p, q, r) => {
                add(p);
                add(q);
                add(r);
            }
            Segment::Close => {}
        }
    }
    (a <= b).then_some([a, b])
}

#[derive(Clone, Copy, Default)]
struct GlyphBounds {
    extent: Option<[f32; 2]>,
    color: bool,
}

fn glyph(book: &Book, face: Face) -> GlyphBounds {
    let Some((face, weight, id)) = book.resolve(face) else {
        return GlyphBounds::default();
    };
    let mut pen = Hull(f32::INFINITY, f32::NEG_INFINITY);
    let outline = book
        .get(face)
        .and_then(|font| font.outline(id, weight, &mut pen));
    GlyphBounds {
        extent: (outline.is_some() && pen.0 <= pen.1)
            .then_some([-pen.1 / OUTLINE_EM, -pen.0 / OUTLINE_EM]),
        color: book.color_face(face).is_some(),
    }
}

/// The same scale and instance as the renderer. A curve stays within
/// the hull of its controls and endpoints. Font y increases upwards.
struct Hull(f32, f32);
impl Hull {
    fn add(&mut self, y: f32) {
        self.0 = self.0.min(y);
        self.1 = self.1.max(y);
    }
}
impl OutlinePen for Hull {
    fn move_to(&mut self, _: f32, y: f32) {
        self.add(y);
    }
    fn line_to(&mut self, _: f32, y: f32) {
        self.add(y);
    }
    fn quad_to(&mut self, _: f32, b: f32, _: f32, y: f32) {
        self.add(b);
        self.add(y);
    }
    fn curve_to(&mut self, _: f32, b: f32, _: f32, d: f32, _: f32, y: f32) {
        self.add(b);
        self.add(d);
        self.add(y);
    }
    fn close(&mut self) {}
}
