//! A laid-out formula: its size, and what to draw, in em.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use ratex_font::{FontId, get_char_metrics, katex_ttf_glyph_char};
use ratex_layout::{
    FallbackGlyphMetrics, LayoutBox, LayoutOptions, layout_box::BoxContent,
    layout_with_fallback_metrics, to_display_list, validate_layout,
};
use ratex_parser::ParseNode;
use ratex_types::{
    color::Color, display_item::DisplayItem, math_style::MathStyle, path_command::PathCommand,
};

use crate::target::TargetClass;

// RaTeX carries colours through a layout and nothing else, so what a thing is
// travels as a colour. These are nearly transparent, and `tree` keeps a writer
// from using them.

/// The colour of errors, as TeX. [`ink`] turns it into [`Ink::Error`].
pub(crate) const ERROR: &str = "#00000001";

/// The colour of links. [`ink`] turns it into [`Ink::Link`].
pub(crate) const LINK: &str = "#00000101";

/// The colour of the rectangle around link `number`, which must be below 2²⁴.
/// RaTeX reads no more than 100,000 nodes.
pub(crate) fn region(number: usize) -> String {
    format!("#{:06x}02", number & 0xFF_FFFF)
}

/// The number of the link that a rectangle of this colour surrounds.
fn region_of(color: &Color) -> Option<usize> {
    let [r, g, b, 2] = channels(color) else {
        return None;
    };
    Some(u32::from_be_bytes([0, r, g, b]) as usize)
}

/// Whether a colour says what something is.
pub(crate) fn is_reserved(color: Color) -> bool {
    matches!(channels(&color)[3], 1 | 2)
}

/// The colour of the text around a formula. It lies outside every colour that
/// can be written.
const TEXT: Color = Color::new(-1.0, -2.0, -3.0, -4.0);

/// The hollow 1 of probability theory. No font of KaTeX has it, and few of a
/// system do, so its outline is ours.
const HOLLOW_ONE: char = '\u{1D7D9}';

/// How much of a formula could be drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// All of it.
    Clean,
    /// Some of it is red, is a box, or is only near to what LaTeX draws. The
    /// formula carries an error mark.
    Marked,
    /// It is right and draws nothing, as a formula of definitions does. The
    /// source is shown.
    Blank,
    /// Nothing of it could be drawn. The source is shown, with an error mark.
    Failed,
}

/// The colour of an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ink {
    /// That of the text around the formula.
    Text,
    /// That of errors.
    Error,
    /// That of links.
    Link,
    /// One written in the formula: red, green, blue, alpha.
    Fixed([u8; 4]),
}

/// One thing to draw. Coordinates are in em, x from the left edge and y down
/// from the baseline.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub x: f32,
    pub y: f32,
    pub ink: Ink,
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shape {
    /// A glyph with its origin at the place of the item.
    Glyph { face: Face, scale: f32 },
    /// A horizontal line. Its middle is at the place of the item.
    Line {
        width: f32,
        thickness: f32,
        dashed: bool,
    },
    /// A filled rectangle. Its upper left corner is at the place of the item.
    Rect { width: f32, height: f32 },
    /// An outline, relative to the place of the item. Every subpath is filled
    /// for itself.
    Path {
        segments: Box<[Segment]>,
        fill: bool,
    },
}

/// Which glyph, and from where.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Face {
    /// The glyph that the character map of a built-in font gives for `char`.
    BuiltIn(FontId, char),
    /// The host's fonts: the built-in ones lack the character.
    Host(char),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Segment {
    Move([f32; 2]),
    Line([f32; 2]),
    Quad([f32; 2], [f32; 2]),
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

/// The numbers at the side of a formula: `(1)`, or what `\tag` says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Numbers {
    /// Where their items begin. The x of these starts at the left edge of the
    /// column of numbers, so whoever places the formula chooses the edge.
    pub from: u32,
    pub width: f32,
}

/// A link inside of a formula, by `\href` or `\url`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Link {
    pub target: Box<str>,
    pub class: TargetClass,
    /// Left, top, right and bottom, in the coordinates of the items. If its
    /// place is among the numbers, it is relative to their column, as they are.
    pub place: [f32; 4],
    pub in_numbers: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Formula {
    pub state: State,
    /// Of the formula without its numbers. Not negative.
    pub width: f32,
    /// Above and below the baseline, numbers included. The ink of a `\smash`
    /// reaches beyond.
    pub ascent: f32,
    pub descent: f32,
    pub items: Box<[Item]>,
    pub numbers: Option<Numbers>,
    /// In the order of the source, except that an inner one stands before the
    /// one around it: the first that contains a point is the one that is hit.
    pub links: Box<[Link]>,
    /// How many equation numbers it took.
    pub counted: u32,
}

/// The size of a glyph of the host's fonts, in em.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HostGlyph {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

/// TeX refuses a larger one: 2¹⁴ pt, in em at 10 pt.
const LARGEST: f64 = 1638.4;

/// What a missing glyph is shown as: a box of this size.
const MISSING: HostGlyph = HostGlyph {
    width: 0.6,
    ascent: 0.7,
    descent: 0.0,
};

impl Formula {
    /// A formula of which nothing is drawn.
    pub(crate) fn empty(state: State) -> Self {
        Self {
            state,
            width: 0.0,
            ascent: 0.0,
            descent: 0.0,
            items: Box::default(),
            numbers: None,
            links: Box::default(),
            counted: 0,
        }
    }

    /// What it holds on the heap, for the budget of the cache.
    pub(crate) fn bytes(&self) -> usize {
        let paths = self.items.iter().map(|item| match &item.shape {
            Shape::Path { segments, .. } => size_of_val::<[Segment]>(segments),
            _ => 0,
        });
        let targets = self.links.iter().map(|link| link.target.len());
        size_of::<Self>()
            + size_of_val::<[Item]>(&self.items)
            + size_of_val::<[Link]>(&self.links)
            + paths.chain(targets).sum::<usize>()
    }
}

/// Lays out `nodes` and flattens them. `tag` is the content of a `\tag` outside
/// of every environment, and `targets` those of the links by their number.
/// `None` if the result is too large or not finite.
///
/// It lays out once, and a second time if there are characters that no built-in
/// font has: their size is asked from `host`, and one that the host lacks as
/// well is drawn as a box.
pub(crate) fn draw(
    nodes: &[ParseNode],
    tag: Option<&[ParseNode]>,
    targets: &[String],
    display: bool,
    host: &dyn Fn(char) -> Option<HostGlyph>,
) -> Option<Formula> {
    let options = LayoutOptions {
        style: match display {
            true => MathStyle::Display,
            false => MathStyle::Text,
        },
        color: TEXT,
        ..LayoutOptions::default()
    };
    let aside = LayoutOptions {
        style: MathStyle::Text,
        ..options.clone()
    };
    let mut sheet = Sheet::default();
    for _ in 0..2 {
        sheet.items.clear();
        sheet.places.clear();
        sheet.size = [0.0; 3];
        let sizes = Arc::new(sheet.host.clone());
        let mut body = layout_with_fallback_metrics(nodes, &options, Arc::clone(&sizes));
        let rows = take_numbers(&mut body);
        let tag = tag.map(|tag| Numbered {
            y: 0.0,
            body: layout_with_fallback_metrics(tag, &aside, sizes),
        });
        sheet.add(&body, 0.0, 0.0)?;
        let width = sheet.size[0];
        let from = sheet.items.len();
        let body_places = std::mem::take(&mut sheet.places);
        let numbers: Vec<_> = rows.into_iter().chain(tag).collect();
        let column = numbers.iter().map(|n| n.body.width).fold(0.0, f64::max);
        for number in &numbers {
            sheet.add(&number.body, column - number.body.width, number.y)?;
        }
        if sheet.ask(host) {
            continue;
        }
        let numbers = Numbers {
            from: u32::try_from(from).ok()?,
            width: column as f32,
        };
        let [_, ascent, descent] = sheet.size;
        if sheet.size.iter().any(|size| size.abs() > LARGEST) {
            return None;
        }
        return Some(Formula {
            state: match (sheet.items.is_empty(), sheet.boxes) {
                (true, _) => State::Blank,
                (false, true) => State::Marked,
                (false, false) => State::Clean,
            },
            width: finite(width)?,
            ascent: finite(ascent)?,
            descent: finite(descent)?,
            numbers: (from < sheet.items.len()).then_some(numbers),
            links: links(targets, [body_places, std::mem::take(&mut sheet.places)]),
            items: std::mem::take(&mut sheet.items).into_boxed_slice(),
            counted: 0,
        });
    }
    None
}

/// The links with their targets, from the places in the body and in the numbers.
fn links(targets: &[String], places: [BTreeMap<usize, [f32; 4]>; 2]) -> Box<[Link]> {
    let links = places.into_iter().zip([false, true]);
    let links = links.flat_map(|(places, in_numbers)| {
        places.into_iter().filter_map(move |(number, place)| {
            let target = targets.get(number)?;
            Some(Link {
                class: TargetClass::of(target),
                target: target.as_str().into(),
                place,
                in_numbers,
            })
        })
    });
    links.collect()
}

/// The number of one row, with its baseline.
struct Numbered {
    y: f64,
    body: LayoutBox,
}

/// Takes the numbers out of an environment that is the whole formula, so that
/// they can be set at the edge of the page. Deeper ones stay where RaTeX puts
/// them.
fn take_numbers(body: &mut LayoutBox) -> Vec<Numbered> {
    let array = match &mut body.content {
        BoxContent::HBox(parts) => match parts.as_mut_slice() {
            [array] => array,
            _ => return Vec::new(),
        },
        _ => body,
    };
    let BoxContent::Array {
        row_heights,
        row_depths,
        offset,
        array_inner_width,
        tag_gap_em,
        tag_col_width,
        row_tags,
        tags_left: false,
        ..
    } = &mut array.content
    else {
        return Vec::new();
    };
    if *tag_col_width <= 0.0 {
        return Vec::new();
    }
    let mut y = -*offset;
    let mut numbers = Vec::new();
    for (row, tag) in std::mem::take(row_tags).into_iter().enumerate() {
        y += row_heights[row];
        numbers.extend(tag.map(|body| Numbered { y, body }));
        y += row_depths[row];
    }
    (*tag_gap_em, *tag_col_width) = (0.0, 0.0);
    let width = *array_inner_width;
    array.width = width;
    body.width = width;
    numbers
}

/// Collects the items of a formula.
#[derive(Default)]
struct Sheet {
    items: Vec<Item>,
    /// Width, ascent, descent.
    size: [f64; 3],
    /// Sizes of characters that the built-in fonts lack.
    host: HashMap<char, FallbackGlyphMetrics>,
    /// Characters that the host lacks too.
    absent: HashSet<char>,
    /// Characters of this pass whose size is not known yet.
    unknown: BTreeSet<char>,
    /// Whether a character is drawn as a box.
    boxes: bool,
    /// Where the links are, by their number: left, top, right, bottom.
    places: BTreeMap<usize, [f32; 4]>,
}

impl Sheet {
    /// Adds `body` with its left edge at `x` and its baseline at `y`.
    fn add(&mut self, body: &LayoutBox, x: f64, y: f64) -> Option<()> {
        validate_layout(body).ok()?;
        let list = to_display_list(body);
        // The height of the list covers all its ink, and that of the box is the
        // one that the author wanted: `\smash` makes it smaller.
        self.size = [
            self.size[0].max(x + list.width),
            self.size[1].max(body.height - y),
            self.size[2].max(body.depth + y),
        ];
        for item in list.items {
            // RaTeX measures from the top of the box.
            self.push(item, x, y - list.height)?;
        }
        Some(())
    }

    fn push(&mut self, item: DisplayItem, left: f64, top: f64) -> Option<()> {
        let (x, y, color, shape) = match item {
            DisplayItem::GlyphPath {
                x,
                y,
                scale,
                font,
                char_code,
                color,
            } => {
                let at = [finite(left + x)?, finite(top + y)?];
                self.glyph(at, finite(scale)?, &font, char_code, ink(&color));
                return Some(());
            }
            DisplayItem::Line {
                x,
                y,
                width,
                thickness,
                color,
                dashed,
            } => {
                let (width, thickness) = (finite(width)?, finite(thickness)?);
                let line = Shape::Line {
                    width,
                    thickness,
                    dashed,
                };
                (x, y, color, line)
            }
            DisplayItem::Rect {
                x,
                y,
                width,
                height,
                color,
            } => {
                let (width, height) = (finite(width)?, finite(height)?);
                if let Some(link) = region_of(&color) {
                    self.place(link, [finite(left + x)?, finite(top + y)?, width, height]);
                    return Some(());
                }
                (x, y, color, Shape::Rect { width, height })
            }
            DisplayItem::Path {
                x,
                y,
                commands,
                fill,
                color,
            } => {
                let segments = commands.iter().map(segment).collect::<Option<_>>()?;
                (x, y, color, Shape::Path { segments, fill })
            }
        };
        let is_empty = match shape {
            Shape::Line {
                width, thickness, ..
            } => width <= 0.0 || thickness <= 0.0,
            Shape::Rect { width, height } => width <= 0.0 || height <= 0.0,
            Shape::Glyph { .. } | Shape::Path { .. } => false,
        };
        // A strut takes place and draws nothing.
        if !is_empty {
            self.items.push(Item {
                x: finite(left + x)?,
                y: finite(top + y)?,
                ink: ink(&color),
                shape,
            });
        }
        Some(())
    }

    /// Adds a rectangle to the place of a link. `\pmb` draws its body more
    /// than once, a little apart, so there may be several.
    fn place(&mut self, link: usize, [x, y, width, height]: [f32; 4]) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let new = [x, y, x + width, y + height];
        let place = self.places.entry(link).or_insert(new);
        *place = [
            place[0].min(new[0]),
            place[1].min(new[1]),
            place[2].max(new[2]),
            place[3].max(new[3]),
        ];
    }

    fn glyph(&mut self, [x, y]: [f32; 2], scale: f32, font: &str, code: u32, ink: Ink) {
        let face = FontId::parse(font).and_then(|font| built_in(font, code));
        let c = char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER);
        let face = match face {
            Some(face) => face,
            None => {
                if !self.host.contains_key(&c) {
                    self.unknown.insert(c);
                    return;
                }
                Face::Host(c)
            }
        };
        let mut item = |x, y, shape| self.items.push(Item { x, y, ink, shape });
        if face == Face::Host(HOLLOW_ONE) {
            let segments = hollow_one(scale);
            item(
                x,
                y,
                Shape::Path {
                    segments,
                    fill: true,
                },
            );
        } else if face == Face::Host(c) && self.absent.contains(&c) {
            let (width, height) = (MISSING.width * scale, MISSING.ascent * scale);
            let rule = 0.04 * scale;
            for (dx, dy, width, height) in [
                (0.0, -height, width, rule),
                (0.0, -rule, width, rule),
                (0.0, -height, rule, height),
                (width - rule, -height, rule, height),
            ] {
                item(x + dx, y + dy, Shape::Rect { width, height });
            }
            self.boxes = true;
        } else {
            item(x, y, Shape::Glyph { face, scale });
        }
    }

    /// Finds the size of the unknown characters. Whether there were any.
    fn ask(&mut self, host: &dyn Fn(char) -> Option<HostGlyph>) -> bool {
        let unknown = std::mem::take(&mut self.unknown);
        for &c in &unknown {
            let size = match c {
                HOLLOW_ONE => Some(HOLLOW_ONE_SIZE),
                _ => host(c).filter(HostGlyph::is_sound),
            };
            if size.is_none() {
                self.absent.insert(c);
            }
            let size = size.unwrap_or(MISSING);
            let size = FallbackGlyphMetrics {
                width: size.width.into(),
                height: size.ascent.into(),
                depth: size.descent.into(),
            };
            self.host.insert(c, size);
        }
        !unknown.is_empty()
    }
}

impl HostGlyph {
    /// Fonts with infinite advances exist.
    fn is_sound(&self) -> bool {
        self.width >= 0.0
            && [self.width, self.ascent, self.descent]
                .iter()
                .all(|size| size.abs() < 16.0)
    }
}

/// The glyph of a built-in font for a character, if the font has one. The
/// painter uses the answer and never asks again.
pub(super) fn built_in(font: FontId, code: u32) -> Option<Face> {
    let glyph = katex_ttf_glyph_char(font, code);
    get_char_metrics(font, u32::from(glyph))?;
    // The metrics name these, and the files lack them.
    if matches!(
        (font, u32::from(glyph)),
        (FontId::FrakturBold, 0xE300 | 0xE306 | 0xE307)
            | (FontId::TypewriterRegular, 0x302 | 0x303 | 0x308)
    ) {
        return None;
    }
    Some(Face::BuiltIn(font, glyph))
}

fn ink(color: &Color) -> Ink {
    if *color == TEXT {
        return Ink::Text;
    }
    match channels(color) {
        [0, 0, 0, 1] => Ink::Error,
        [0, 0, 1, 1] => Ink::Link,
        color => Ink::Fixed(color),
    }
}

fn channels(color: &Color) -> [u8; 4] {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [color.r, color.g, color.b, color.a].map(channel)
}

fn finite(value: f64) -> Option<f32> {
    let value = value as f32;
    value.is_finite().then_some(value)
}

fn segment(command: &PathCommand) -> Option<Segment> {
    let point = |x: f64, y: f64| Some([finite(x)?, finite(y)?]);
    Some(match *command {
        PathCommand::MoveTo { x, y } => Segment::Move(point(x, y)?),
        PathCommand::LineTo { x, y } => Segment::Line(point(x, y)?),
        PathCommand::QuadTo { x1, y1, x, y } => Segment::Quad(point(x1, y1)?, point(x, y)?),
        PathCommand::CubicTo {
            x1,
            y1,
            x2,
            y2,
            x,
            y,
        } => Segment::Cubic(point(x1, y1)?, point(x2, y2)?, point(x, y)?),
        PathCommand::Close => Segment::Close,
    })
}

const HOLLOW_ONE_SIZE: HostGlyph = HostGlyph {
    width: 0.5,
    ascent: 0.666,
    descent: 0.0,
};

/// The outline of [`HOLLOW_ONE`], with the height and advance of the 1 of
/// Main-Regular. Its parts overlap a little, so that no gap shows between them.
fn hollow_one(scale: f32) -> Box<[Segment]> {
    // x to the right and y up from the baseline, in thousandths of an em.
    const PARTS: [&[[f32; 2]]; 5] = [
        // the foot
        &[[95.0, 0.0], [430.0, 0.0], [430.0, 38.0], [95.0, 38.0]],
        // the two sides of the stem
        &[[196.0, 30.0], [234.0, 30.0], [234.0, 590.0], [196.0, 560.0]],
        &[[291.0, 30.0], [329.0, 30.0], [329.0, 666.0], [291.0, 666.0]],
        // the slope, and the flag below it
        &[
            [196.0, 552.0],
            [302.0, 628.0],
            [302.0, 666.0],
            [196.0, 590.0],
        ],
        &[[95.0, 520.0], [215.0, 552.0], [215.0, 604.0], [95.0, 558.0]],
    ];
    let point = |[x, y]: [f32; 2]| [x * scale / 1000.0, -y * scale / 1000.0];
    let parts = PARTS.iter().flat_map(|part| {
        let (first, rest) = part.split_first().expect("no part is empty");
        std::iter::once(Segment::Move(point(*first)))
            .chain(rest.iter().map(move |p| Segment::Line(point(*p))))
            .chain([Segment::Close])
    });
    parts.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_of_a_link_holds_all_its_copies() {
        let mut sheet = Sheet::default();
        for copy in [
            [1.0, 0.0, 3.0, 1.0],
            [0.0, 1.0, 2.0, 1.0],
            [2.0, -1.0, 1.0, 1.0],
        ] {
            sheet.place(7, copy);
        }
        assert_eq!(sheet.places, [(7, [0.0, -1.0, 4.0, 2.0])].into());
    }
}
