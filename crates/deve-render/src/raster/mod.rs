//! A CPU painter for a [`DisplayList`]. A host that has its own painter can
//! take the same runs, paths and rectangles directly.

mod clip;
mod glyphs;

use std::sync::Arc;
use tiny_skia::{FillRule, Paint, PathBuilder, PixmapMut, Rect, Stroke, StrokeDash, Transform};

use crate::{
    Color, DisplayList, Draw, Label, Layer, Path, Point, Resources, Segment, drawing::Ink,
};

use clip::Clip;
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

/// An invalid argument of [`draw`] or [`label`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// Invalid pixel dimensions or byte count.
    #[error("empty or unrepresentable surface, or a wrong number of bytes")]
    Surface,
    /// A scale that is not greater than 0, or greater than 2¹⁰⁰.
    #[error("the scale must be greater than 0 and at most 2^100")]
    Scale,
    /// Different fonts from those of the layout.
    #[error("the list and the glyph store use different resources")]
    Resources,
}

/// From here on a letter could have places that are no numbers, and nothing would
/// be drawn. Its size is below 2¹⁴, its outline reaches 2¹¹ times as far at most,
/// and tiny-skia draws up to 2¹²⁶.
const MOST_SCALE: f32 = (1_u128 << 100) as f32;

fn check(scale: f32) -> Result<(), Error> {
    let fits = scale > 0.0 && scale <= MOST_SCALE;
    fits.then_some(()).ok_or(Error::Scale)
}

/// Draws one layer, clipped to the viewport and the surface. A host draws its
/// selection between the two passes and the caret after them. The host also
/// owns the pixels of images and diagrams. This draws their placeholders only.
/// A host that puts them there clips each to the last [`Draw::Clip`] before it.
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
    check(scale)?;
    let w = list.viewport().width() * scale;
    let h = list.viewport().height() * scale;
    let surface = surface(pixels, width, height)?;
    if w == 0.0 || h == 0.0 {
        return Ok(());
    }
    let mut canvas = Canvas {
        surface,
        clip: Clip::new([width, height], [w, h]),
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
                    canvas
                        .surface
                        .fill_rect(rect, &paint(r.color), transform, canvas.clip.mask());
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
            Draw::Clip(i) => {
                let r = list.rectangles()[i].rect;
                let sides = [r.x, r.y, r.x + r.width, r.y + r.height];
                canvas.clip.set(sides.map(|at| at * scale));
            }
        }
    }
    Ok(())
}

/// Draws a label over the pixels of a target, in one colour. `at` is the upper
/// left corner of the line, in logical units from that of the surface. The layer
/// of the target has no meaning here.
///
/// Nothing but the surface clips it: as in a document, a mark can stand above or
/// below the line. What lies over the label is drawn after it.
///
/// # Errors
///
/// As for [`draw`].
pub fn label(
    label: &Label,
    at: Point,
    color: Color,
    res: &mut Resources,
    target: Target<'_>,
) -> Result<(), Error> {
    let Target {
        pixels,
        width,
        height,
        scale,
        layer: _,
    } = target;
    if !Arc::ptr_eq(&label.book, &res.fonts.book) {
        return Err(Error::Resources);
    }
    check(scale)?;
    let mut canvas = Canvas {
        surface: surface(pixels, width, height)?,
        clip: Clip::new([width, height], [width as f32, height as f32]),
        scale,
    };
    let origin = [at.x(), at.y() + label.baseline()];
    for glyph in &label.glyphs {
        match glyph.ink(origin) {
            Ink::Glyph(one) => canvas.glyphs(&glyph.run(color), &[one], res),
            Ink::Missing(outline, stroke) => {
                let style = Path {
                    segments: 0..outline.len(),
                    color,
                    stroke: Some(stroke),
                    dashed: false,
                };
                canvas.path(&style, &outline, Transform::from_scale(scale, scale));
            }
        }
    }
    Ok(())
}

fn surface(pixels: &mut [u8], width: u32, height: u32) -> Result<PixmapMut<'_>, Error> {
    let bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4));
    if bytes != Some(pixels.len()) {
        return Err(Error::Surface);
    }
    PixmapMut::from_bytes(pixels, width, height).ok_or(Error::Surface)
}

fn paint([r, g, b, a]: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint
}

struct Canvas<'a> {
    surface: PixmapMut<'a>,
    clip: Clip,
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
        let mask = self.clip.mask();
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
