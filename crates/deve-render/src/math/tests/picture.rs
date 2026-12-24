//! Pictures of formulas, for the comparison with LaTeX by eye.
//!
//! This is not the painter of the crate, which comes with R4. It draws enough
//! to judge a layout, and it checks that every built-in glyph exists.

use cosmic_text::skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
};
use ratex_font::FontId;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

use super::{corpus::formulas, *};

const FONTS: [FontId; 19] = [
    FontId::AmsRegular,
    FontId::CaligraphicRegular,
    FontId::FrakturRegular,
    FontId::FrakturBold,
    FontId::MainBold,
    FontId::MainBoldItalic,
    FontId::MainItalic,
    FontId::MainRegular,
    FontId::MathBoldItalic,
    FontId::MathItalic,
    FontId::SansSerifBold,
    FontId::SansSerifItalic,
    FontId::SansSerifRegular,
    FontId::ScriptRegular,
    FontId::Size1Regular,
    FontId::Size2Regular,
    FontId::Size3Regular,
    FontId::Size4Regular,
    FontId::TypewriterRegular,
];

fn file(font: FontId) -> std::borrow::Cow<'static, [u8]> {
    let name = format!("KaTeX_{}.ttf", font.as_str());
    ratex_katex_fonts::ttf_bytes(&name).expect("the font is built in")
}

struct Pen {
    path: PathBuilder,
    x: f32,
    y: f32,
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.x + x, self.y - y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.x + x, self.y - y);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        let (left, top) = (self.x, self.y);
        self.path.quad_to(left + a, top - b, left + x, top - y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        let (left, top) = (self.x, self.y);
        self.path
            .cubic_to(left + a, top - b, left + c, top - d, left + x, top - y);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

/// The formula in black on white, `em` pixels to the em, as a PPM file.
fn picture(formula: &Formula, em: f32) -> Vec<u8> {
    let numbers = formula.numbers.map_or(0.0, |n| n.width + 2.0);
    let width = ((formula.width + numbers + 1.0) * em).ceil() as u32;
    let height = ((formula.ascent + formula.descent + 1.0) * em).ceil() as u32;
    let mut image = Pixmap::new(width.max(1), height.max(1)).expect("a size");
    image.fill(Color::WHITE);
    let baseline = (formula.ascent + 0.5) * em;
    let from = formula.numbers.map_or(u32::MAX, |n| n.from) as usize;
    for (index, item) in formula.items.iter().enumerate() {
        let aside = if index >= from {
            formula.width + 2.0
        } else {
            0.0
        };
        let (x, y) = ((item.x + aside + 0.5) * em, item.y * em + baseline);
        let mut paint = Paint::default();
        match item.ink {
            Ink::Text => paint.set_color_rgba8(0, 0, 0, 255),
            Ink::Error => paint.set_color_rgba8(210, 0, 0, 255),
            Ink::Link => paint.set_color_rgba8(0, 0, 210, 255),
            Ink::Fixed([r, g, b, a]) => paint.set_color_rgba8(r, g, b, a),
        }
        let still = Transform::identity();
        let fill = |image: &mut Pixmap, path: Option<tiny_skia::Path>| {
            if let Some(path) = path {
                image.fill_path(&path, &paint, FillRule::Winding, still, None);
            }
        };
        let rect = |x, y, w: f32, h: f32| {
            Rect::from_xywh(x, y, w.max(0.01), h.max(0.01)).map(PathBuilder::from_rect)
        };
        match &item.shape {
            Shape::Glyph { face, scale } => {
                let Face::BuiltIn(font, c) = *face else {
                    fill(&mut image, rect(x, y - 0.5 * em, 0.5 * em, 0.5 * em));
                    continue;
                };
                let file = file(font);
                let font = FontRef::new(&file).expect("a font");
                let glyph = font.charmap().map(c).expect("a glyph");
                let mut pen = Pen {
                    path: PathBuilder::new(),
                    x,
                    y,
                };
                let size = DrawSettings::unhinted(Size::new(em * scale), LocationRef::default());
                let outline = font.outline_glyphs().get(glyph).expect("an outline");
                outline.draw(size, &mut pen).expect("drawn");
                fill(&mut image, pen.path.finish());
            }
            Shape::Line {
                width, thickness, ..
            } => {
                let thickness = (thickness * em).max(1.0);
                fill(
                    &mut image,
                    rect(x, y - thickness / 2.0, width * em, thickness),
                );
            }
            Shape::Rect { width, height } => fill(&mut image, rect(x, y, width * em, height * em)),
            Shape::Path {
                segments,
                fill: solid,
            } => {
                let at = |[a, b]: [f32; 2]| (x + a * em, y + b * em);
                let mut paths = vec![PathBuilder::new()];
                for segment in segments {
                    if matches!(segment, Segment::Move(_)) && *solid {
                        paths.push(PathBuilder::new());
                    }
                    let path = paths.last_mut().expect("one");
                    match *segment {
                        Segment::Move(p) => path.move_to(at(p).0, at(p).1),
                        Segment::Line(p) => path.line_to(at(p).0, at(p).1),
                        Segment::Quad(a, p) => {
                            path.quad_to(at(a).0, at(a).1, at(p).0, at(p).1);
                        }
                        Segment::Cubic(a, b, p) => {
                            path.cubic_to(at(a).0, at(a).1, at(b).0, at(b).1, at(p).0, at(p).1);
                        }
                        Segment::Close => path.close(),
                    }
                }
                for path in paths {
                    let path = path.finish();
                    if *solid {
                        fill(&mut image, path);
                    } else if let Some(path) = path {
                        let stroke = Stroke {
                            width: (0.05 * em).max(1.0),
                            ..Stroke::default()
                        };
                        image.stroke_path(&path, &paint, &stroke, still, None);
                    }
                }
            }
        }
    }
    let mut file = format!("P6 {} {} 255\n", image.width(), image.height()).into_bytes();
    for pixel in image.pixels() {
        file.extend([pixel.red(), pixel.green(), pixel.blue()]);
    }
    file
}

/// Writes pictures into the folder `DEVE_PICTURES`: of the corpus, or of the
/// lines of the file `DEVE_FORMULAS`. A tool, not a check.
#[test]
#[ignore = "writes files for a comparison by eye"]
fn pictures() {
    let Ok(folder) = std::env::var("DEVE_PICTURES") else {
        return println!("DEVE_PICTURES names no folder: nothing written");
    };
    let own = std::env::var("DEVE_FORMULAS").map(|file| std::fs::read_to_string(file).unwrap());
    let formulas: Vec<(usize, &str)> = match &own {
        Ok(lines) => lines.lines().enumerate().collect(),
        Err(_) => formulas().collect(),
    };
    for (number, source) in formulas {
        let formula = draw(source);
        println!("{number:03} {:?} {source}", formula.state);
        std::fs::write(format!("{folder}/{number:03}.ppm"), picture(&formula, 40.0)).unwrap();
    }
}

/// The metrics of a font name characters that its file lacks. `built_in` decides
/// by the metrics, and the painter reads the file.
#[test]
fn every_built_in_glyph_exists() {
    let mut glyphs = 0;
    for font in FONTS {
        let file = file(font);
        let read = FontRef::new(&file).expect("a font");
        for code in 0x20..0x2_0000 {
            let Some(Face::BuiltIn(_, c)) = super::super::formula::built_in(font, code) else {
                continue;
            };
            let glyph = read.charmap().map(c);
            assert!(glyph.is_some(), "{} lacks U+{code:04X}", font.as_str());
            glyphs += 1;
        }
    }
    assert!(glyphs > 1500, "{glyphs}");
}
