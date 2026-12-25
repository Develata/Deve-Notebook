//! A cached outline has no colour, size, slant or position. They are applied
//! at the last step. Only a colour image depends on the scale of the surface.

use std::sync::Arc;

use cosmic_text::{
    CacheKey, CacheKeyFlags, SwashCache, SwashContent, Weight, fontdb,
    skrifa::{
        FontRef, GlyphId, MetadataProvider,
        instance::Size,
        outline::{DrawSettings, OutlinePen},
    },
};
use tiny_skia::{
    FillRule, FilterQuality, IntSize, Path, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};

use super::{Canvas, paint};
use crate::{FaceId, Glyph, GlyphRun, Resources, cache::ByteLru, fonts::Fonts};

const EM: f32 = 1024.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    face: FaceId,
    id: u16,
    weight: u16,
    /// Zero for the faces with only outlines.
    pixels: u16,
}

enum Shape {
    Outline(Path),
    Image { pixels: Pixmap, left: i32, top: i32 },
    Empty,
}

impl Shape {
    fn bytes(&self) -> usize {
        let heap = match self {
            Self::Outline(path) => size_of_val(path.points()) + size_of_val(path.verbs()),
            Self::Image { pixels, .. } => pixels.data().len(),
            Self::Empty => 0,
        };
        heap + size_of::<(Key, Arc<Shape>, Shape)>()
    }
}

pub(crate) struct Glyphs {
    entries: ByteLru<Key, Arc<Shape>>,
    scaler: SwashCache,
    #[cfg(test)]
    pub(crate) misses: usize,
}

impl Glyphs {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            entries: ByteLru::new(limit),
            scaler: SwashCache::new(),
            #[cfg(test)]
            misses: 0,
        }
    }

    fn get(&mut self, fonts: &mut Fonts, key: Key, color: Option<fontdb::ID>) -> Arc<Shape> {
        if let Some(shape) = self.entries.get(&key) {
            return shape;
        }
        #[cfg(test)]
        {
            self.misses += 1;
        }
        let shape = Arc::new(self.read(fonts, key, color).unwrap_or(Shape::Empty));
        self.entries.insert(key, Arc::clone(&shape), shape.bytes());
        shape
    }

    fn read(&mut self, fonts: &mut Fonts, key: Key, color: Option<fontdb::ID>) -> Option<Shape> {
        let face = fonts.book.get(key.face)?;
        let font = FontRef::from_index((*face.data).as_ref(), face.index).ok()?;
        let id = GlyphId::new(u32::from(key.id));
        if let Some(face) = color {
            let (cache, _, _) = CacheKey::new(
                face,
                key.id,
                f32::from(key.pixels),
                (0.0, 0.0),
                Weight(key.weight),
                CacheKeyFlags::DISABLE_HINTING,
            );
            // Keep only our budgeted copy. Swash supplies the scratch space.
            let image = self.scaler.get_image_uncached(&mut fonts.system, cache);
            if let Some(mut image) = image.filter(|i| i.content == SwashContent::Color) {
                let p = image.placement;
                let size = IntSize::from_wh(p.width, p.height)?;
                // Swash composites colour outlines over transparent black.
                // Its PNG strikes, on the other hand, have straight alpha.
                if font.color_glyphs().get(id).is_none() {
                    for pixel in image.data.chunks_exact_mut(4) {
                        let alpha = u16::from(pixel[3]);
                        for c in &mut pixel[..3] {
                            *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
                        }
                    }
                }
                let pixels = Pixmap::from_vec(image.data, size)?;
                return Some(Shape::Image {
                    pixels,
                    left: p.left,
                    top: p.top,
                });
            }
        }
        let location = font.axes().location([("wght", f32::from(key.weight))]);
        let draw = DrawSettings::unhinted(Size::new(EM), &location);
        let mut pen = Pen(PathBuilder::new());
        font.outline_glyphs().get(id)?.draw(draw, &mut pen).ok()?;
        Some(Shape::Outline(pen.0.finish()?))
    }
}

impl Canvas<'_> {
    pub(super) fn glyphs(&mut self, run: &GlyphRun, glyphs: &[Glyph], res: &mut Resources) {
        let paint = paint(run.color);
        let mask = self.mask.as_ref();
        let face = run.face;
        let color = res.fonts.color_face(face);
        let em = run.size * self.scale;
        // Limit the resolution of an intermediate bitmap even when zooming.
        let pixels = if color.is_some() {
            em.ceil().clamp(1.0, 512.0) as u16
        } else {
            0
        };
        let slant = if run.slant { -0.25 } else { 0.0 };
        for &Glyph { id, x, y } in glyphs {
            let key = Key {
                face,
                id,
                weight: run.weight,
                pixels,
            };
            let shape = res.glyphs.get(&mut res.fonts, key, color);
            let at = |s| Transform::from_row(s, 0.0, slant * s, s, x * self.scale, y * self.scale);
            match shape.as_ref() {
                Shape::Outline(path) => {
                    let transform = at(em / EM);
                    self.surface
                        .fill_path(path, &paint, FillRule::Winding, transform, mask);
                    if run.embolden {
                        let stroke = Stroke {
                            width: EM / 32.0,
                            ..Stroke::default()
                        };
                        self.surface
                            .stroke_path(path, &paint, &stroke, transform, mask);
                    }
                }
                Shape::Image {
                    pixels: bitmap,
                    left,
                    top,
                } => {
                    let paint = PixmapPaint {
                        opacity: f32::from(run.color[3]) / 255.0,
                        quality: FilterQuality::Bilinear,
                        ..PixmapPaint::default()
                    };
                    self.surface.draw_pixmap(
                        *left,
                        -*top,
                        bitmap.as_ref(),
                        &paint,
                        at(em / f32::from(pixels)),
                        mask,
                    );
                }
                Shape::Empty => {}
            }
        }
    }
}

/// Font coordinates have positive y up.
struct Pen(PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, -y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, -y);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.quad_to(a, -b, x, -y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.cubic_to(a, -b, c, -d, x, -y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}
