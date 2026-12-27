//! Lines outside of a document, against the same text in one, against rows that
//! are known, and in pixels.

use std::{cell::RefCell, rc::Rc};

use proptest::{prelude::*, test_runner::RngSeed};

use super::{
    font::{self, Made},
    pane::{Pane, point},
};
use crate::{
    Color, DisplayList, Label, Layer, Length, Limits, Mode, Resources, Scroll, Segment, Type,
    drawing::Ink as Sign,
    label::in_one_line,
    raster::{self, Error, Target},
    text::Glyph,
};

const INK: Color = [11, 12, 16, 255];

/// Those of the other tests, and signs that a label adds or a name can have: `…`
/// is 5 wide at a size of 10, `↩` 7, and 🙂 10.
fn resources() -> Resources {
    let mut fonts = font::fonts();
    let signs = [('\u{2026}', 500), ('\u{21a9}', 700)];
    fonts.push(Made::new("Signs", signs).font());
    let picture = Made {
        has_colours: true,
        ..Made::new("Pictures", [('🙂', 1000)])
    };
    fonts.push(picture.font());
    let limits = Limits {
        glyphs: 1 << 20,
        ..Limits::default()
    };
    Resources::new(fonts, limits).unwrap()
}

/// That of the text in the settings of the other tests.
fn text_type() -> Type {
    Type::new("Text", 10.0, 20.0, 400).unwrap()
}

fn length(n: f32) -> Length {
    Length::new(n).unwrap()
}

fn label(res: &mut Resources, text: &str, width: f32) -> Label {
    Label::new(text, &text_type(), length(width), res).unwrap()
}

const WIDE: f32 = 60_000.0;

/// What is drawn from left to right, each sign with its left edge. A character
/// without a width has the glyph of a blank, which is left out.
fn signs(res: &mut Resources, label: &Label) -> Vec<(char, f32)> {
    let known = "abcdefi\u{5d0}\u{5d1}\u{5d2}中\u{2026}\u{21a9}🙂";
    let mut names = Vec::new();
    for c in known.chars() {
        let font = text_type();
        let one = Label::new(&c.to_string(), &font, length(WIDE), res);
        let glyph = one.unwrap().glyphs[0];
        names.push((c, (glyph.face, glyph.id)));
    }
    let name = |g: &Glyph| names.iter().find(|n| n.1 == (g.face, g.id)).map(|n| n.0);
    let blank = self::label(res, " a", WIDE).glyphs[0];
    let is_blank = |g: &Glyph| (g.face, g.id) == (blank.face, blank.id);
    let glyphs = label.glyphs.iter().filter(|g| !is_blank(g));
    let mut all: Vec<_> = glyphs.map(|g| (name(g).unwrap_or('?'), g.x)).collect();
    all.sort_by(|a, b| a.1.total_cmp(&b.1));
    all
}

fn seen(text: &str, width: f32) -> (String, f32) {
    let mut res = resources();
    let label = label(&mut res, text, width);
    let signs = signs(&mut res, &label);
    (signs.into_iter().map(|s| s.0).collect(), label.width())
}

#[test]
fn a_label_has_the_sizes_of_its_type_and_text() {
    let mut res = resources();
    let one = label(&mut res, "ab c", WIDE);
    assert_eq!((one.natural_width(), one.width()), (17.5, 17.5));
    // 8 above the baseline and 2 below it, in the middle of a line of 20.
    assert_eq!((one.baseline(), one.height()), (13.0, 20.0));
    assert!(!one.is_cut());
    let large = Type::new("Code", 20.0, 40.0, 400).unwrap();
    let large = Label::new("ab", &large, length(WIDE), &mut res).unwrap();
    // `Code` reaches 18 up and 6 down.
    assert_eq!((large.width(), large.baseline()), (24.0, 26.0));
    // Blanks at the end take no width, and a text without a sign has none.
    assert_eq!(label(&mut res, "ab  ", 10.0).width(), 10.0);
    assert!(!label(&mut res, "ab  ", 10.0).is_cut());
    for text in ["", "  "] {
        let none = label(&mut res, text, 0.0);
        assert_eq!((none.natural_width(), none.is_cut()), (0.0, false));
        assert_eq!((none.baseline(), none.height()), (13.0, 20.0));
    }
}

#[test]
fn what_does_not_fit_ends_with_an_ellipsis() {
    assert_eq!(seen("abcdef", 30.0), ("abcdef".into(), 30.0));
    assert_eq!(seen("abcdef", 29.9), ("abcd\u{2026}".into(), 25.0));
    assert_eq!(seen("abcdef", 15.0), ("ab\u{2026}".into(), 15.0));
    assert_eq!(seen("abcdef", 14.9), ("a\u{2026}".into(), 10.0));
    assert_eq!(seen("abcdef", 5.0), ("\u{2026}".into(), 5.0));
    // Not even the ellipsis fits.
    assert_eq!(seen("abcdef", 4.9), (String::new(), 0.0));
    assert_eq!(seen("abcdef", 0.0), (String::new(), 0.0));
    let mut res = resources();
    for width in [29.9, 5.0, 4.9, 0.0] {
        let cut = label(&mut res, "abcdef", width);
        assert_eq!((cut.is_cut(), cut.natural_width()), (true, 30.0));
        assert_eq!((cut.baseline(), cut.height()), (13.0, 20.0));
    }
}

/// `fi` is one sign of 8, and a letter keeps its mark.
#[test]
fn no_cluster_is_divided() {
    let mut res = resources();
    let glyphs = |text: &str, width: f32, res: &mut Resources| {
        let label = label(res, text, width);
        (label.glyphs.len(), label.width())
    };
    assert_eq!(glyphs("afib", 22.9, &mut res), (3, 18.0));
    assert_eq!(glyphs("afib", 17.9, &mut res), (2, 10.0));
    // The mark has no width, and stands behind its letter.
    assert_eq!(glyphs("ab\u{301}cd", 15.0, &mut res), (4, 15.0));
    assert_eq!(glyphs("ab\u{301}cd", 14.9, &mut res), (2, 10.0));
}

/// The end of a text from right to left is at the left, and so is the ellipsis.
/// Letters of the other direction keep their order.
#[test]
fn the_ellipsis_stands_where_the_text_goes_on() {
    let (a, b, c) = ('\u{5d0}', '\u{5d1}', '\u{5d2}');
    let mut res = resources();
    let mut order = |text: &str, width: f32| {
        let label = label(&mut res, text, width);
        signs(&mut res, &label)
    };
    let hebrew: String = [a, b, c].iter().collect();
    assert_eq!(order(&hebrew, 18.0), [(c, 0.0), (b, 6.0), (a, 12.0)]);
    let cut = [('\u{2026}', 0.0), (b, 5.0), (a, 11.0)];
    assert_eq!(order(&hebrew, 17.0), cut);
    let mixed = format!("a{hebrew}bcd");
    let whole = [('a', 0.0), (c, 5.0), (b, 11.0), (a, 17.0)];
    assert_eq!(order(&mixed, WIDE)[..4], whole);
    let cut = [('a', 0.0), (b, 5.0), (a, 11.0), ('\u{2026}', 17.0)];
    assert_eq!(order(&mixed, 22.0), cut);
    let mixed = format!("{hebrew}ab\u{5d0}");
    let cut = [
        ('\u{2026}', 0.0),
        ('a', 5.0),
        (c, 10.0),
        (b, 16.0),
        (a, 22.0),
    ];
    assert_eq!(order(&mixed, 28.0), cut);
}

#[test]
fn a_line_break_is_shown_and_makes_no_line() {
    let mut res = resources();
    let mut order = |text: &str| {
        let label = label(&mut res, text, WIDE);
        signs(&mut res, &label)
    };
    let want = [('a', 0.0), ('\u{21a9}', 5.0), ('b', 12.0)];
    for end in [
        "\n", "\r", "\r\n", "\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}",
    ] {
        assert_eq!(order(&format!("a{end}b")), want, "{end:?}");
    }
    assert_eq!(seen("a\n\n", WIDE), ("a\u{21a9}\u{21a9}".into(), 19.0));
    // It counts for the width, and is cut like any other sign.
    assert_eq!(seen("\nabc", 17.0), ("\u{21a9}a\u{2026}".into(), 17.0));
    // It ends what is before it, and what follows is no part of it.
    assert_eq!(seen("🙂\u{200d}\n", WIDE), ("🙂\u{21a9}".into(), 17.0));
    let mut res = resources();
    for mark in ["\u{301}", "\u{fe0f}", "\u{200d}🙂"] {
        let label = label(&mut res, &format!("\n{mark}"), WIDE);
        assert_eq!(signs(&mut res, &label)[0], ('\u{21a9}', 0.0), "{mark:?}");
        // Each has the font that has it, and the sign is in another one.
        assert!(label.glyphs.iter().all(|g| g.id != 0), "{mark:?}");
    }
}

/// A break is one byte, and its sign has more. The text is measured with the
/// signs, and before it is made.
#[test]
fn a_text_that_is_too_long_is_refused() {
    let sign = "\u{200b}\u{21a9}\u{200b}";
    let want = format!("a{sign}{sign}b{sign}");
    assert_eq!(in_one_line("a\r\n\rb\u{2028}", 29).as_ref(), Some(&want));
    assert_eq!(in_one_line("a\r\n\rb\u{2028}", 28), None);
    assert_eq!(in_one_line("abc", 3).as_deref(), Some("abc"));
    assert_eq!(in_one_line("abc", 2), None);
    assert_eq!(in_one_line("", 0).as_deref(), Some(""));
}

/// What stands behind the last sign is not kept, and neither is it drawn.
#[test]
fn blanks_at_the_end_leave_nothing() {
    let mut alone = Resources::new(Vec::new(), Limits::default()).unwrap();
    for blanks in [" ", "\t", "\u{3000}", " \u{2003}\u{1c}"] {
        let blanks = blanks.repeat(1000);
        for res in [&mut resources(), &mut alone] {
            let none = label(res, &blanks, 0.0);
            assert_eq!((none.glyphs.len(), none.is_cut()), (0, false));
            let one = label(res, &format!("a{blanks}"), WIDE);
            assert_eq!(one.glyphs.len(), 1);
            assert_eq!(one.width(), label(res, "a", WIDE).width());
        }
    }
    let mut res = resources();
    // One that holds is a part of its word, and one with a mark can be seen.
    assert_eq!(label(&mut res, "a\u{a0}", WIDE).width(), 7.5);
    let marks = " \u{301}".repeat(1000);
    let marks = label(&mut res, &marks, 0.0);
    assert_eq!((marks.is_cut(), marks.natural_width()), (true, 2500.0));
    assert!(marks.glyphs.is_empty());
}

/// A label of 33 letters of the largest type. No width is so large that it would
/// not be cut.
#[test]
fn a_text_can_be_wider_than_any_length() {
    let mut res = resources();
    let large = Type::new("Text", 4096.0, 4096.0, 400).unwrap();
    let text = "a".repeat(33);
    let label = Label::new(&text, &large, length(65_536.0), &mut res).unwrap();
    assert_eq!(label.natural_width(), 67_584.0);
    assert!(label.is_cut() && Length::new(label.natural_width()).is_none());
}

/// Both signs that a label adds are drawn without any font of the host.
#[test]
fn the_built_in_fonts_have_the_signs_of_a_label() {
    let mut res = Resources::new(Vec::new(), Limits::default()).unwrap();
    for weight in [400, 700] {
        let font = Type::new("", 20.0, 30.0, weight).unwrap();
        let broken = Label::new("Notes\n", &font, length(WIDE), &mut res).unwrap();
        let cut = Label::new("Notes", &font, length(40.0), &mut res).unwrap();
        assert!(cut.is_cut() && cut.width() > 20.0);
        for label in [broken, cut] {
            assert!(label.glyphs.iter().all(|g| g.id != 0));
            let ink = Ink::of(&mut res, &label, 1.0);
            // The last sign has ink of its own.
            let places = label.glyphs.iter().map(|g| g.x);
            let last = places
                .filter(|x| *x < label.width() - 1.0)
                .fold(0.0, f32::max);
            let (last, end) = (last as usize, label.width().ceil() as usize);
            assert!(ink.columns().iter().any(|x| (last..end).contains(x)));
        }
    }
    // The three dots.
    let font = Type::new("", 20.0, 30.0, 400).unwrap();
    let dots = Label::new("NNNN", &font, length(24.0), &mut res).unwrap();
    assert_eq!(dots.glyphs.len(), 1);
    let columns = Ink::of(&mut res, &dots, 4.0).columns();
    assert_eq!(columns.chunk_by(|a, b| a + 1 == *b).count(), 3);
}

#[test]
fn a_label_has_the_family_and_the_weight_of_its_type() {
    let mut res = resources();
    let mut look = |family: &str, weight| {
        let font = Type::new(family, 10.0, 20.0, weight).unwrap();
        let glyph = Label::new("a中", &font, length(WIDE), &mut res)
            .unwrap()
            .glyphs;
        [&glyph[0], &glyph[1]].map(|g| (g.face.0, g.weight, g.embolden))
    };
    // The bold face of `Text`, and `Han` made bolder.
    assert_eq!(look("Text", 400), [(0, 400, false), (5, 400, false)]);
    assert_eq!(look("Text", 700), [(1, 700, false), (5, 400, true)]);
    assert_eq!(look("Code", 400)[0], (3, 400, false));
    // One that nobody has.
    assert_eq!(look("Other", 400), look("Text", 400));
}

/// The pixels of a label in a surface of its own, 4 units wider and higher at
/// each side.
struct Ink {
    pixels: Vec<u8>,
    width: usize,
    /// Pixels at the left of the label.
    left: usize,
}

impl Ink {
    fn of(res: &mut Resources, label: &Label, scale: f32) -> Self {
        let size = |n: f32| ((n + 8.0) * scale).ceil() as usize;
        let (width, height) = (size(label.width()), size(label.height()));
        let mut pixels = vec![0; width * height * 4];
        let target = Target {
            pixels: &mut pixels,
            width: width as u32,
            height: height as u32,
            scale,
            layer: Layer::Content,
        };
        raster::label(label, point(4.0, 4.0), INK, res, target).unwrap();
        let left = (4.0 * scale) as usize;
        Self {
            pixels,
            width,
            left,
        }
    }

    /// Those with ink, from the left edge of the label on.
    fn columns(&self) -> Vec<usize> {
        let has = |x: &usize| {
            let rows = self.pixels.chunks_exact(4 * self.width);
            rows.into_iter().any(|row| row[4 * x + 3] != 0)
        };
        let all = (0..self.width).filter(has);
        all.map(|x| x.checked_sub(self.left).expect("no ink before the label"))
            .collect()
    }
}

/// The first line of a document in one wide column, and where its text begins.
fn page(res: &Rc<RefCell<Resources>>, text: &str, mode: Mode) -> (Pane, DisplayList, f32) {
    let mut pane = Pane::with(res, text, mode, 1000.0, 40.0);
    pane.settings.metrics.column = length(2000.0);
    pane.update(Scroll::Keep);
    let mut out = DisplayList::default();
    pane.show().paint(&mut out);
    let left = pane.show().lines().next().map_or(0.0, |l| l.rect.x);
    (pane, out, left)
}

/// The same pixels as a paragraph has: Chinese, a mark, a ligature, a picture, a
/// character that no font has, and text from right to left.
#[test]
fn a_label_has_the_pixels_of_a_document() {
    let res = Rc::new(RefCell::new(resources()));
    for text in [
        "Notes",
        "a中文b e\u{301} fi, 🙂 ⿰ 12\tx",
        "ab \u{5d0}\u{5d1} 12 \u{5d2} cd",
        "\u{5d0}\u{5d1} ab, \u{5d2}!",
    ] {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let (pane, out, left) = page(&res, text, Mode::Preview);
            let (width, height) = ((1000.0 * scale) as u32, (40.0 * scale) as u32);
            let mut pixels = [(); 2].map(|()| vec![0; (width * height * 4) as usize]);
            let [document, own] = &mut pixels;
            let target = |pixels| Target {
                pixels,
                width,
                height,
                scale,
                layer: Layer::Content,
            };
            let res = &mut *pane.res.borrow_mut();
            raster::draw(&out, res, target(document)).unwrap();
            let label = label(res, text, WIDE);
            raster::label(&label, point(left, 0.0), INK, res, target(own)).unwrap();
            assert!(document.iter().any(|b| *b != 0));
            assert!(document == own, "{text:?} at {scale}");
        }
    }
}

/// A host shows a label again in another place or colour without a new layout.
#[test]
fn drawing_lays_nothing_out() {
    let mut res = resources();
    let label = label(&mut res, "a中 🙂", WIDE);
    let first = Ink::of(&mut res, &label, 1.0);
    let work = (res.fonts.work(), res.glyphs.misses);
    assert!(first.pixels.chunks_exact(4).any(|p| p == INK));
    assert_eq!(Ink::of(&mut res, &label, 1.0).pixels, first.pixels);
    let mut pixels = vec![255; 60 * 28 * 4];
    let target = Target {
        pixels: &mut pixels,
        width: 60,
        height: 28,
        scale: 1.0,
        layer: Layer::Background,
    };
    let red = [200, 0, 0, 255];
    raster::label(&label, point(10.0, 4.0), red, &mut res, target).unwrap();
    // The letter begins 6 further right than above. The rest stays as it was.
    let at = |x: usize, y: usize| &pixels[4 * (60 * y + x)..][..4];
    assert_eq!((at(12, 16), at(8, 16)), (&red[..], &[255; 4][..]));
    assert_eq!((res.fonts.work(), res.glyphs.misses), work);
}

#[test]
fn a_bad_target_is_refused_and_nothing_is_drawn() {
    let mut res = resources();
    let label = label(&mut res, "ab", WIDE);
    let draw = |res: &mut Resources, bytes: usize, width, scale, at| {
        let mut pixels = vec![7; bytes];
        let target = Target {
            pixels: &mut pixels,
            width,
            height: 20,
            scale,
            layer: Layer::Content,
        };
        let result = raster::label(&label, at, INK, res, target);
        (result, pixels.iter().any(|b| *b != 7))
    };
    let zero = point(0.0, 0.0);
    assert_eq!(draw(&mut res, 1600, 20, 1.0, zero), (Ok(()), true));
    for (bytes, width) in [(1599, 20), (1600, 21), (0, 0), (1600, u32::MAX)] {
        let result = draw(&mut res, bytes, width, 1.0, zero);
        assert_eq!(result, (Err(Error::Surface), false));
    }
    // From 2¹⁰⁰ on a letter can be larger than any number.
    for scale in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::MAX, 1.3e30] {
        let result = draw(&mut res, 1600, 20, scale, zero);
        assert_eq!(result, (Err(Error::Scale), false));
        let target = Target {
            pixels: &mut [],
            width: 0,
            height: 0,
            scale,
            layer: Layer::Content,
        };
        let result = raster::draw(&DisplayList::default(), &mut res, target);
        assert_eq!(result, Err(Error::Scale));
    }
    let other = draw(&mut resources(), 1600, 20, 1.0, zero);
    assert_eq!(other, (Err(Error::Resources), false));
    // Any place is one, also far away.
    for far in [f32::MAX, f32::MIN, 1e9, -1e9, 2_147_483_600.0] {
        for scale in [1.0, 3.0, 1e30] {
            for at in [point(far, 0.0), point(0.0, far), point(far, far)] {
                assert_eq!(draw(&mut res, 1600, 20, scale, at), (Ok(()), false));
            }
        }
    }
}

/// 24 bytes for a sign and two times that for the label. The text and the
/// outlines are not in it.
#[test]
fn a_label_holds_little() {
    fn send<T: Send + Clone>() {}
    send::<Label>();
    let mut res = resources();
    let label = label(&mut res, "Percolation thresholds", WIDE);
    let bytes = size_of::<Label>() + size_of_val(&*label.glyphs);
    assert_eq!(label.glyphs.len(), 22);
    assert!(bytes <= 576, "{bytes}");
}

/// A host with labels alone never runs out of numbers for kinds of text.
#[test]
fn kinds_of_text_are_forgotten() {
    let mut res = resources();
    for i in 0..1000 {
        let font = Type::new(&i.to_string(), 10.0, 20.0, 400).unwrap();
        let label = Label::new("a", &font, length(WIDE), &mut res).unwrap();
        assert_eq!(label.width(), 5.0);
    }
    assert!(res.fonts.kinds() < 300);
}

/// What a name can have, without what Markdown reads.
fn any_name() -> impl Strategy<Value = String> {
    let pieces = [
        "a",
        "word",
        "ffi",
        " ",
        ", ",
        "12",
        "中文",
        "，",
        "\u{5d0}\u{5d1}",
        "\u{5d2} ",
        "e\u{301}",
        "🙂",
        "\u{fe0f}",
        "\u{200d}",
        "⿰",
        "\u{202e}",
        "\u{202c}",
        "\u{2067}",
        "\u{2069}",
        "\u{a0}",
        "\u{fffc}",
        "\t",
    ];
    let piece = prop::sample::select(pieces.to_vec());
    prop::collection::vec(piece, 0..12).prop_map(|v| v.concat())
}

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 300,
        rng_seed: RngSeed::Fixed(0x6a0b),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config())]

    /// The glyphs and boxes of a paragraph with the same text, each in the same
    /// place. The first letter gives the direction.
    #[test]
    fn a_label_is_set_like_a_document(name in any_name(), first in "[x\u{5d0}]") {
        // A paragraph does not begin or end with blanks.
        let name = format!("{first}{name}x");
        let res = Rc::new(RefCell::new(resources()));
        for mode in [Mode::Source, Mode::Preview] {
            let (pane, out, left) = page(&res, &name, mode);
            let metrics = &pane.settings.metrics;
            let font = if mode == Mode::Source { &metrics.code } else { &metrics.text };
            let label = Label::new(&name, font, length(WIDE), &mut pane.res.borrow_mut()).unwrap();
            let baseline = label.baseline();
            let own = label.glyphs.iter().filter(|g| g.id != 0);
            let own: Vec<_> = own
                .map(|g| ((g.face, g.id, g.weight), [left + g.x, baseline - g.y]))
                .collect();
            let runs = out.runs().iter().flat_map(|run| {
                let glyphs = &out.glyphs()[run.glyphs.clone()];
                glyphs.iter().map(|g| ((run.face, g.id, run.weight), [g.x, g.y]))
            });
            let document: Vec<_> = runs.collect();
            prop_assert_eq!(own.len(), document.len());
            for (a, b) in own.iter().zip(&document) {
                prop_assert_eq!(a.0, b.0);
                let near = |i: usize| (a.1[i] - b.1[i]).abs() < 0.01;
                prop_assert!(near(0) && near(1), "{:?} {:?}", a, b);
            }
            let boxes = label.glyphs.iter().filter_map(|g| match g.ink([left, baseline]) {
                Sign::Missing(outline, _) => Some(outline),
                Sign::Glyph(_) => None,
            });
            let boxes: Vec<_> = boxes.collect();
            prop_assert_eq!(out.paths().len(), boxes.len());
            for (path, own) in out.paths().iter().zip(&boxes) {
                let document = &out.segments()[path.segments.clone()];
                prop_assert_eq!(document.len(), own.len());
                for pair in document.iter().zip(own) {
                    let near = match pair {
                        (Segment::Move(a), Segment::Move(b))
                        | (Segment::Line(a), Segment::Line(b)) => {
                            (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
                        }
                        (a, b) => a == b,
                    };
                    prop_assert!(near, "{:?}", pair);
                }
            }
        }
    }

    /// Never wider than asked, the start of the whole label with the ellipsis
    /// behind it, and whole in its natural width.
    #[test]
    fn a_label_keeps_to_its_width(
        parts in prop::collection::vec(prop_oneof![any_name(), any::<String>()], 0..3),
        width in 0.0f32..120.0,
    ) {
        let text = parts.concat();
        let mut res = resources();
        let whole = label(&mut res, &text, WIDE);
        prop_assert!(!whole.is_cut());
        let natural = whole.natural_width();
        prop_assert_eq!(whole.width(), natural);
        let same = label(&mut res, &text, natural);
        prop_assert!(!same.is_cut());
        prop_assert_eq!(&same.glyphs, &whole.glyphs);

        let one = label(&mut res, &text, width);
        prop_assert!(one.width() <= width);
        prop_assert_eq!(one.natural_width(), natural);
        prop_assert_eq!(one.is_cut(), natural > width);
        if !one.is_cut() {
            prop_assert_eq!(&one.glyphs, &whole.glyphs);
        } else if let Some((last, kept)) = one.glyphs.split_last() {
            let ellipsis = label(&mut res, "\u{2026}", WIDE).glyphs[0];
            prop_assert_eq!((last.face, last.id), (ellipsis.face, ellipsis.id));
            prop_assert!(kept.len() <= whole.glyphs.len());
            for (a, b) in kept.iter().zip(&whole.glyphs) {
                prop_assert_eq!((a.face, a.id), (b.face, b.id));
            }
            // Nothing begins outside of it, but for the box of a mark that its font
            // lacks: that can stand out to the left of the blank before it.
            for glyph in one.glyphs.iter().filter(|g| g.id != 0) {
                prop_assert!((-0.01..=one.width() + 0.01).contains(&glyph.x), "{:?}", glyph);
            }
        } else {
            prop_assert_eq!(one.width(), 0.0);
        }
    }
}
