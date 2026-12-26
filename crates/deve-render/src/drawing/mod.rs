//! One batch in viewport coordinates for the native or the built-in painter.

mod blocks;
mod formulas;

use std::{ops::Range, sync::Arc};

use crate::{
    Color, ExternalId, FaceId, Font, Rect, Segment, Settings, Size, View,
    block::{Laid, Units, length, units},
    fonts::Book,
};

/// The host inserts selections and marks between these, and the caret last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// Paper, panels and placeholders.
    Background,
    /// Text, objects, decorations and previews.
    Content,
}

/// One entry in the order of a layer. The index belongs to the named array of
/// the same [`DisplayList`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draw {
    /// In [`DisplayList::runs`].
    Glyphs(usize),
    /// In [`DisplayList::rectangles`].
    Rectangle(usize),
    /// In [`DisplayList::paths`].
    Path(usize),
    /// In [`DisplayList::externals`].
    External(usize),
    /// In [`DisplayList::rectangles`]. It paints nothing, and its colour has no
    /// meaning. What follows in this layer is painted only inside of it, up to
    /// the next clip, which replaces it. Each layer begins with the viewport as
    /// its clip. Without this the ink of one sheet would reach another.
    Clip(usize),
}

/// A stretch of glyphs sharing a face and ink. The origin of each is absolute.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRun {
    /// The file is available through [`DisplayList::font`].
    pub face: FaceId,
    /// One em in logical units.
    pub size: f32,
    /// The weight axis of a variable font.
    pub weight: u16,
    /// Make a heavier face from a lighter one.
    pub embolden: bool,
    /// Slant an upright face.
    pub slant: bool,
    /// The ink, or just its opacity for glyphs with their own colours.
    pub color: Color,
    /// In [`DisplayList::glyphs`].
    pub glyphs: Range<usize>,
}

/// A shaped glyph. Its coordinates are the origin on the baseline, with the
/// offsets of shaping and any rise already applied. Positive y goes down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    /// A glyph number in the face of the run.
    pub id: u16,
    /// To the right from the viewport origin.
    pub x: f32,
    /// Down from the viewport origin.
    pub y: f32,
}

/// A solid rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rectangle {
    /// The area to fill.
    pub rect: Rect,
    /// The paint of the fill.
    pub color: Color,
}

/// A path in viewport coordinates. Fill each subpath separately for a solid.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    /// In [`DisplayList::segments`].
    pub segments: Range<usize>,
    /// The ink of the stroke or fill.
    pub color: Color,
    /// A width for a stroke, or `None` for a solid.
    pub stroke: Option<f32>,
    /// For a dashed stroke, alternating three widths on and off.
    pub dashed: bool,
}

/// Where the host paints an image or a diagram. The state is that of the
/// layout, even if an answer has since arrived.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExternalRect {
    /// The image or diagram in [`crate::Resources`].
    pub id: ExternalId,
    /// Its position and the size used for layout.
    pub rect: Rect,
    /// If false, the list already includes the placeholder.
    pub ready: bool,
    /// Opacity, from 0 to 255.
    pub opacity: u8,
}

/// A snapshot of both layers. Reuse one by passing it to [`crate::Layout::paint`]
/// again. Each [`Self::order`] refers to these arrays alone. A painter follows it
/// entry by entry, clips both layers to [`Self::viewport`] and obeys each
/// [`Draw::Clip`] for all that comes after it, the pixels of a
/// [`Draw::External`] too.
#[derive(Default)]
pub struct DisplayList {
    pub(crate) book: Option<Arc<Book>>,
    viewport: Size,
    background: Vec<Draw>,
    content: Vec<Draw>,
    runs: Vec<GlyphRun>,
    glyphs: Vec<Glyph>,
    rectangles: Vec<Rectangle>,
    paths: Vec<Path>,
    segments: Vec<Segment>,
    externals: Vec<ExternalRect>,
    // Scratch space for one row of decorations.
    spans: Vec<(f32, f32)>,
}

impl DisplayList {
    /// The size of the viewport used for this drawing.
    #[must_use]
    pub fn viewport(&self) -> Size {
        self.viewport
    }

    /// The sequence in which to paint the items of one layer.
    #[must_use]
    pub fn order(&self, layer: Layer) -> &[Draw] {
        match layer {
            Layer::Background => &self.background,
            Layer::Content => &self.content,
        }
    }

    /// The file and index of a face of this list, including a formula font.
    #[must_use]
    pub fn font(&self, face: FaceId) -> Option<&Font> {
        self.book.as_ref()?.get(face)
    }

    /// The runs of [`Draw::Glyphs`].
    #[must_use]
    pub fn runs(&self) -> &[GlyphRun] {
        &self.runs
    }

    /// The glyphs, in consecutive runs.
    #[must_use]
    pub fn glyphs(&self) -> &[Glyph] {
        &self.glyphs
    }

    /// The fills of [`Draw::Rectangle`].
    #[must_use]
    pub fn rectangles(&self) -> &[Rectangle] {
        &self.rectangles
    }

    /// The strokes and solids of [`Draw::Path`].
    #[must_use]
    pub fn paths(&self) -> &[Path] {
        &self.paths
    }

    /// The segments, in consecutive paths.
    #[must_use]
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    /// The places of [`Draw::External`].
    #[must_use]
    pub fn externals(&self) -> &[ExternalRect] {
        &self.externals
    }

    fn begin<'a>(&'a mut self, view: &'a View, viewport: Size) -> Option<Pen<'a>> {
        let (settings, _, book) = view.painting();
        self.viewport = viewport;
        self.book = Some(Arc::clone(book));
        self.background.clear();
        self.content.clear();
        self.glyphs.clear();
        self.runs.clear();
        self.rectangles.clear();
        self.paths.clear();
        self.segments.clear();
        self.externals.clear();
        self.spans.clear();
        if viewport.width() == 0.0 || viewport.height() == 0.0 {
            return None;
        }
        Some(Pen {
            out: self,
            settings,
            book,
            opacity: 255,
            overlay: false,
            origin: [0.0, 0.0],
            scale: 1.0,
        })
    }

    pub(crate) fn paint<'a>(
        &mut self,
        view: &View,
        blocks: impl Iterator<Item = (Units, &'a Laid)>,
    ) {
        let (settings, viewport, _) = view.painting();
        let Some(mut pen) = self.begin(view, viewport) else {
            return;
        };
        pen.background(
            rect(0.0, 0.0, viewport.width(), viewport.height()),
            settings.palette.paper,
        );
        // Even when a press translates held ink across a corrected
        // line position, only the logically visible blocks draw text.
        for (top, laid) in view.extra_ink(true) {
            pen.part(laid, view.left(), top, 0..0, 0..laid.height);
        }
        for (top, laid) in blocks {
            pen.block(laid, view.left(), top);
        }
        for (top, laid) in view.extra_ink(false) {
            pen.part(laid, view.left(), top, 0..0, 0..laid.height);
        }
        if let Some((picture, rect)) = view.painted_companion() {
            pen.preview(picture, rect, view.left(), false);
        }
        if let Some((picture, rect)) = view.float() {
            pen.preview(picture, rect, view.left(), true);
        }
    }

    pub(crate) fn paint_sheets(&mut self, view: &View, export: Option<u32>) {
        let sheets = view.sheets.as_ref().expect("paged flow");
        let viewport = if export.is_some() {
            sheets.paper.size()
        } else {
            view.painting().1
        };
        let Some(mut pen) = self.begin(view, viewport) else {
            return;
        };
        let whole = rect(0.0, 0.0, viewport.width(), viewport.height());
        let paper = pen.settings.palette.paper;
        // All the paper first, so that its own clip does not cut its edges once
        // more. A sheet that is exported alone has the viewport as its clip.
        let first = pen.out.rectangles.len();
        if export.is_some() {
            pen.background(whole, paper);
        } else {
            for n in sheets.visible() {
                pen.background(sheets.rect(n), paper);
            }
        }
        let visible = sheets.visible().take_while(|_| export.is_none());
        for (i, n) in export.into_iter().chain(visible).enumerate() {
            if export.is_none() {
                pen.clip(first + i);
            }
            for part in sheets.parts(n, export.is_some()) {
                let map = part.map;
                let laid = view.laid(part.block).expect("the sheet is laid out");
                let rows = map.in_view(units(viewport.height()));
                let empty = rows.is_empty();
                let owns_panel = view.room().is_some_and(|(block, _)| block == part.block)
                    && (map.start..map.end).contains(&laid.room);
                if empty && laid.overhangs.is_empty() && !owns_panel {
                    continue;
                }
                pen.place(map.x, map.y, map.scale);
                pen.part(laid, 0.0, -map.start, rows, map.start..map.end);
                if owns_panel
                    && let Some((picture, mut panel)) = view.panel()
                    && (!empty || picture.shot().is_some_and(|s| !s.laid.overhangs.is_empty()))
                {
                    panel.y = length(laid.room - map.start);
                    pen.preview(picture, panel, 0.0, false);
                }
            }
        }
        if export.is_none()
            && let Some((picture, area)) = view.float()
        {
            pen.out.rectangles.push(Rectangle {
                rect: whole,
                color: paper,
            });
            pen.clip(pen.out.rectangles.len() - 1);
            let zoom = sheets.paper.zoom();
            pen.place(area.x, area.y, zoom);
            pen.preview(
                picture,
                rect(0.0, 0.0, area.width / zoom, area.height / zoom),
                0.0,
                true,
            );
        }
    }
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

struct Pen<'a> {
    out: &'a mut DisplayList,
    settings: &'a Settings,
    book: &'a Book,
    opacity: u8,
    /// The panel of the float lies above the rest of the content.
    overlay: bool,
    origin: [f32; 2],
    scale: f32,
}

impl Pen<'_> {
    fn place(&mut self, x: f32, y: f32, scale: f32) {
        self.origin = [x, y];
        self.scale = scale;
        self.opacity = 255;
        self.overlay = false;
    }

    fn placed(&self, r: Rect) -> Rect {
        rect(
            self.origin[0] + r.x * self.scale,
            self.origin[1] + r.y * self.scale,
            r.width * self.scale,
            r.height * self.scale,
        )
    }
    fn color(&self, [r, g, b, a]: Color) -> Color {
        [
            r,
            g,
            b,
            ((u16::from(a) * u16::from(self.opacity) + 127) / 255) as u8,
        ]
    }

    /// Both layers go on inside of this rectangle.
    fn clip(&mut self, rectangle: usize) {
        self.out.background.push(Draw::Clip(rectangle));
        self.out.content.push(Draw::Clip(rectangle));
    }

    fn background(&mut self, rect: Rect, color: Color) {
        self.rectangle(rect, color, !self.overlay);
    }

    fn fill(&mut self, rect: Rect, color: Color) {
        self.rectangle(rect, color, false);
    }

    fn rectangle(&mut self, rect: Rect, color: Color, behind: bool) {
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let color = self.color(color);
        let rect = self.placed(rect);
        let index = self.out.rectangles.len();
        self.out.rectangles.push(Rectangle { rect, color });
        let order = if behind {
            &mut self.out.background
        } else {
            &mut self.out.content
        };
        order.push(Draw::Rectangle(index));
    }

    fn path(
        &mut self,
        parts: impl IntoIterator<Item = Segment>,
        color: Color,
        stroke: Option<f32>,
        dashed: bool,
    ) {
        let color = self.color(color);
        let out = &mut self.out;
        let start = out.segments.len();
        let [x, y] = self.origin;
        let scale = self.scale;
        out.segments
            .extend(parts.into_iter().map(|part| part.placed(x, y, scale)));
        let stroke = stroke.map(|w| w * scale);
        let segments = start..out.segments.len();
        out.content.push(Draw::Path(out.paths.len()));
        out.paths.push(Path {
            segments,
            color,
            stroke,
            dashed,
        });
    }

    fn glyph(&mut self, mut glyph: Glyph, mut run: GlyphRun) {
        glyph.x = self.origin[0] + glyph.x * self.scale;
        glyph.y = self.origin[1] + glyph.y * self.scale;
        run.size *= self.scale;
        if run.size <= 0.0 {
            return;
        }
        run.color = self.color(run.color);
        let out = &mut self.out;
        let at = out.glyphs.len();
        out.glyphs.push(glyph);
        if let Some(Draw::Glyphs(i)) = out.content.last() {
            let last = &mut out.runs[*i];
            run.glyphs = last.glyphs.clone();
            if run == *last {
                last.glyphs.end += 1;
                return;
            }
        }
        run.glyphs = at..at + 1;
        out.content.push(Draw::Glyphs(out.runs.len()));
        out.runs.push(run);
    }
}
