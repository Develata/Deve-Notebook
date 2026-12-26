//! The places of the pieces come from layout. Their items are in em.

use super::{Glyph, GlyphRun, Pen, rect};
use crate::{
    Color, Segment,
    math::{Formula, Ink, Shape, State},
};

impl Pen<'_> {
    pub(super) fn formula(
        &mut self,
        formula: &Formula,
        places: &[[f32; 2]],
        [left, baseline]: [f32; 2],
        em: f32,
        ink: Color,
    ) {
        let p = self.settings.palette;
        debug_assert_eq!(places.len(), formula.pieces.len());
        for ((_, items), [dx, dy]) in formula.parts().zip(places) {
            for item in items {
                let x = left + (dx + item.x) * em;
                let y = baseline + (dy + item.y) * em;
                let color = match item.ink {
                    Ink::Text => ink,
                    Ink::Error => p.error,
                    Ink::Link => p.link,
                    Ink::Fixed(c) => c,
                };
                match &item.shape {
                    Shape::Glyph { face, scale } => {
                        if let Some((face, weight, id)) = self.book.resolve(*face) {
                            self.glyph(
                                Glyph { id, x, y },
                                GlyphRun {
                                    face,
                                    size: scale * em,
                                    weight,
                                    color,
                                    embolden: false,
                                    slant: false,
                                    glyphs: 0..0,
                                },
                            );
                        }
                    }
                    Shape::Line {
                        width,
                        thickness,
                        dashed,
                    } => {
                        let w = width * em;
                        let h = thickness * em;
                        if *dashed {
                            self.path(
                                [Segment::Move([x, y]), Segment::Line([x + w, y])],
                                color,
                                Some(h),
                                true,
                            );
                        } else {
                            self.fill(rect(x, y - h * 0.5, w, h), color);
                        }
                    }
                    Shape::Rect { width, height } => {
                        self.fill(rect(x, y, width * em, height * em), color)
                    }
                    Shape::Path { segments, fill } => {
                        let path = segments.iter().map(|s| s.placed(x, y, em));
                        self.path(path, color, (!fill).then_some(0.05 * em), false);
                    }
                }
            }
        }
        if formula.state == State::Marked {
            let first = places
                .iter()
                .map(|v| v[0])
                .reduce(f32::min)
                .unwrap_or_default();
            let x = left + first * em;
            let y = baseline + formula.descent * em;
            self.fill(rect(x, y - 0.09 * em, 0.4 * em, 0.09 * em), p.error);
        }
    }
}

impl Segment {
    pub(super) fn placed(self, x: f32, y: f32, em: f32) -> Self {
        let at = |[a, b]: [f32; 2]| [x + a * em, y + b * em];
        match self {
            Self::Move(p) => Self::Move(at(p)),
            Self::Line(p) => Self::Line(at(p)),
            Self::Quad(a, p) => Self::Quad(at(a), at(p)),
            Self::Cubic(a, b, p) => Self::Cubic(at(a), at(b), at(p)),
            Self::Close => Self::Close,
        }
    }
}
