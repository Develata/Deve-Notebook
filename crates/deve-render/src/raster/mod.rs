//! A CPU painter for a [`DisplayList`]. A host that has its own painter can
//! take the same runs, paths and rectangles directly.

mod glyphs;

use std::sync::Arc;
use tiny_skia::{
    FillRule, Mask, Paint, PathBuilder, PixmapMut, Rect, Stroke, StrokeDash, Transform,
};

use crate::{Color, DisplayList, Draw, Layer, Path, Resources, Segment};

pub(crate) use glyphs::Glyphs;

/// The surface of a viewport. Its top left pixel is at the origin of the list.
pub struct Target<'a> {
    /// Premultiplied RGBA, four bytes per pixel, rows without padding.
    pub pixels: &'a mut [u8],
    /// In pixels.
    pub width: u32,
    /// In pixels.
    pub height: u32,
    /// Pixels in one logical unit.
    pub scale: f32,
    /// The layer to draw over the existing pixels.
    pub layer: Layer,
}

/// An invalid argument of [`draw`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// Invalid pixel dimensions or byte count.
    #[error("empty or unrepresentable surface, or a wrong number of bytes")]
    Surface,
    /// An invalid scale.
    #[error("the scale must be positive and the scaled viewport finite")]
    Scale,
    /// Different fonts from those of the layout.
    #[error("the list and the glyph store use different resources")]
    Resources,
}

/// Draws one layer, clipped to the viewport and the surface. A host draws its
/// selection between the two passes and the caret after them. The host also
/// owns the pixels of images and diagrams. This draws their placeholders only.
///
/// # Errors
///
/// [`Error`] for a bad target or different resources from those used for
/// layout. The bytes are unchanged on error.
pub fn draw(list: &DisplayList, res: &mut Resources, target: Target<'_>) -> Result<(), Error> {
    let Target {
        pixels,
        width,
        height,
        scale,
        layer,
    } = target;
    if list
        .book
        .as_ref()
        .is_some_and(|b| !Arc::ptr_eq(b, &res.fonts.book))
    {
        return Err(Error::Resources);
    }
    let w = list.viewport().width() * scale;
    let h = list.viewport().height() * scale;
    if scale <= 0.0 || !scale.is_finite() || !w.is_finite() || !h.is_finite() {
        return Err(Error::Scale);
    }
    let bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4));
    if bytes != Some(pixels.len()) {
        return Err(Error::Surface);
    }
    let surface = PixmapMut::from_bytes(pixels, width, height).ok_or(Error::Surface)?;
    let Some(clip) = Rect::from_xywh(0.0, 0.0, w, h) else {
        return Ok(());
    };
    let mask = if w < width as f32 || h < height as f32 {
        let mut mask = Mask::new(width, height).ok_or(Error::Surface)?;
        mask.fill_path(
            &PathBuilder::from_rect(clip),
            FillRule::Winding,
            true,
            Transform::identity(),
        );
        Some(mask)
    } else {
        None
    };
    let mut canvas = Canvas {
        surface,
        mask,
        scale,
    };
    let transform = Transform::from_scale(scale, scale);
    for &op in list.order(layer) {
        match op {
            Draw::Glyphs(i) => {
                let run = &list.runs()[i];
                canvas.glyphs(run, &list.glyphs()[run.glyphs.clone()], res);
            }
            Draw::Rectangle(i) => {
                let r = &list.rectangles()[i];
                let b = r.rect;
                if let Some(rect) = Rect::from_xywh(b.x, b.y, b.width, b.height) {
                    canvas.surface.fill_rect(
                        rect,
                        &paint(r.color),
                        transform,
                        canvas.mask.as_ref(),
                    );
                }
            }
            Draw::Path(i) => {
                let path = &list.paths()[i];
                let segments = &list.segments()[path.segments.clone()];
                // RaTeX fills each subpath independently. Opposite windings
                // of two parts of one sign must not cancel the overlap.
                for part in segments
                    .chunk_by(|_, s| path.stroke.is_some() || !matches!(s, Segment::Move(_)))
                {
                    canvas.path(path, part, transform);
                }
            }
            Draw::External(_) => {}
        }
    }
    Ok(())
}

fn paint([r, g, b, a]: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint
}

struct Canvas<'a> {
    surface: PixmapMut<'a>,
    mask: Option<Mask>,
    scale: f32,
}

impl Canvas<'_> {
    fn path(&mut self, style: &Path, segments: &[Segment], transform: Transform) {
        let mut path = PathBuilder::new();
        for &segment in segments {
            match segment {
                Segment::Move([x, y]) => path.move_to(x, y),
                Segment::Line([x, y]) => path.line_to(x, y),
                Segment::Quad([a, b], [x, y]) => path.quad_to(a, b, x, y),
                Segment::Cubic([a, b], [c, d], [x, y]) => path.cubic_to(a, b, c, d, x, y),
                Segment::Close => path.close(),
            }
        }
        let Some(path) = path.finish() else {
            return;
        };
        let paint = paint(style.color);
        let mask = self.mask.as_ref();
        if let Some(width) = style.stroke {
            if width <= 0.0 {
                return;
            }
            let dash = if style.dashed {
                StrokeDash::new(vec![width * 3.0; 2], 0.0)
            } else {
                None
            };
            let stroke = Stroke {
                width,
                dash,
                ..Stroke::default()
            };
            self.surface
                .stroke_path(&path, &paint, &stroke, transform, mask);
        } else {
            self.surface
                .fill_path(&path, &paint, FillRule::Winding, transform, mask);
        }
    }
}
