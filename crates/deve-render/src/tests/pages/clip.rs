//! The ink of one sheet never reaches another, or the gap between them.

use super::{Pane, after, by, caret, paper, pixels};
use crate::{
    Color, Delta, DisplayList, Draw, Flow, Layer, Length, Margins, Mode, Paper, Rect, Scroll,
    Segment, Size, raster,
};
use proptest::prelude::*;

/// What a host's own painter makes of a list, knowing only its documentation. To
/// it a glyph, a path and an image are boxes. Row by row the colours at the
/// centres of the pixels, and `None` where nothing is painted.
pub(super) fn boxes(list: &DisplayList) -> Vec<Option<Color>> {
    let size = list.viewport();
    let (width, height) = (size.width() as usize, size.height() as usize);
    let mut out = vec![None; width * height];
    let mut fill = |clip: [f32; 4], area: [f32; 4], color| {
        // Not quite the centre, where the edges of many boxes are.
        let first = |a: f32| (a - 0.51).ceil().max(0.0) as usize;
        let [x0, y0] = [0, 1].map(|i| first(area[i].max(clip[i])));
        let [x1, y1] = [2, 3].map(|i| first(area[i].min(clip[i])));
        for y in y0..y1.min(height) {
            for x in x0..x1.min(width) {
                out[y * width + x] = Some(color);
            }
        }
    };
    let sides = |r: Rect| [r.x, r.y, r.x + r.width, r.y + r.height];
    for layer in [Layer::Background, Layer::Content] {
        let mut clip = [0.0, 0.0, size.width(), size.height()];
        for &draw in list.order(layer) {
            match draw {
                Draw::Clip(i) => clip = sides(list.rectangles()[i].rect),
                Draw::Rectangle(i) => {
                    let r = list.rectangles()[i];
                    fill(clip, sides(r.rect), r.color);
                }
                Draw::Glyphs(i) => {
                    let run = &list.runs()[i];
                    let half = run.size / 2.0;
                    for g in &list.glyphs()[run.glyphs.clone()] {
                        fill(clip, [g.x, g.y - half, g.x + half, g.y], run.color);
                    }
                }
                Draw::Path(i) => {
                    let path = &list.paths()[i];
                    let mut hull = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                    for &segment in &list.segments()[path.segments.clone()] {
                        let points = match segment {
                            Segment::Move(a) | Segment::Line(a) => vec![a],
                            Segment::Quad(a, b) => vec![a, b],
                            Segment::Cubic(a, b, c) => vec![a, b, c],
                            Segment::Close => vec![],
                        };
                        for [x, y] in points {
                            hull[0] = hull[0].min(x);
                            hull[1] = hull[1].min(y);
                            hull[2] = hull[2].max(x);
                            hull[3] = hull[3].max(y);
                        }
                    }
                    fill(clip, hull, path.color);
                }
                Draw::External(i) => {
                    fill(clip, sides(list.externals()[i].rect), [1, 2, 3, 4]);
                }
            }
        }
    }
    out
}

/// tiny-skia takes four rows of samples in a pixel. At another place on the
/// surface one of them can fall on the other side of an edge.
const STEP: u8 = 64;

/// Each sheet on screen is the sheet of the export, and nothing is outside.
fn assert_apart(pane: &Pane) {
    let (width, height) = (pane.size.width() as usize, pane.size.height() as usize);
    let mut list = DisplayList::default();
    pane.show().paint(&mut list);
    let (seen, bytes) = (boxes(&list), pixels(pane, &list));
    let mut is_sheet = vec![false; width * height];
    let pages: Vec<_> = pane.show().pages().collect();
    for page in pages {
        let r = page.rect;
        assert_eq!([r.x.fract(), r.y.fract()], [0.0, 0.0], "whole pixels");
        pane.show().paint_page(page.number, &mut list).unwrap();
        let (one, own) = (boxes(&list), pixels(pane, &list));
        for (i, color) in one.iter().enumerate() {
            let (dx, dy) = (i % r.width as usize, i / r.width as usize);
            let (x, y) = (r.x as i64 + dx as i64, r.y as i64 + dy as i64);
            if !(0..width as i64).contains(&x) || !(0..height as i64).contains(&y) {
                continue;
            }
            let at = y as usize * width + x as usize;
            is_sheet[at] = true;
            let place = format!("sheet {} at {dx}, {dy}", page.number);
            assert_eq!(seen[at], *color, "{place}");
            let near = bytes[4 * at..][..4].iter().zip(&own[4 * i..][..4]);
            let far = near.map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(far <= STEP, "{place}: {far}");
        }
    }
    for at in (0..width * height).filter(|&at| !is_sheet[at]) {
        let place = format!("{}, {} is in a gap", at % width, at / width);
        assert_eq!(seen[at], None, "{place}");
        assert_eq!(bytes[4 * at..][..4], [0; 4], "{place}");
    }
}

const TALL: &str = r"$x\smash{\rule[-6em]{0.5em}{13em}}$";

#[test]
fn tall_ink_ends_at_the_edge_of_its_sheet() {
    let text = format!("a\n\n{TALL}\n\nb\n\nc\n\nd\n\ne\n\nf\n\ng");
    for columns in [1, 2] {
        let mut pane = Pane::new(&text, Mode::Preview, 260.0, 200.0);
        pane.settings.flow = paper(100.0, 50.0, columns, 1.0);
        pane.update(Scroll::Keep);
        pane.finish();
        for y in [0.0, 35.0, 40.0] {
            pane.update(by(y));
            assert_apart(&pane);
        }
    }
}

/// Sheets without a margin and without a gap: what leaves one is in the next.
#[test]
fn tall_ink_ends_where_the_next_sheet_begins() {
    let none = Length::new(0.0).unwrap();
    let margins = Margins {
        top: none,
        left: none,
        right: none,
        bottom: none,
    };
    let text = format!("q\n\n{}\n\nr\n\ns\n\nt", super::overhang::TALL);
    for columns in [1, 2] {
        let size = Size::new(100.0, 25.0).unwrap();
        let mut pane = Pane::new(&text, Mode::Preview, 200.0, 150.0);
        let paper = Paper::new(size, margins, columns, none, 1.0).unwrap();
        pane.settings.flow = Flow::Pages(paper);
        pane.update(Scroll::Keep);
        pane.finish();
        pane.update(Scroll::Keep);
        let mut list = DisplayList::default();
        pane.show().paint(&mut list);
        let mut rules = list.rectangles().iter().map(|r| r.rect);
        let rule = rules.find(|r| r.height > 60.0 && r.width < 12.0).unwrap();
        let sheets: Vec<_> = pane.show().pages().map(|p| p.rect).collect();
        let crossed = |s: &&Rect| rule.y < s.y + s.height && s.y < rule.y + rule.height;
        assert!(sheets.iter().filter(crossed).count() > columns as usize);
        assert_apart(&pane);
    }
}

/// The box of a formula says nothing of a `\\smash` or an `\\rlap`.
#[test]
fn a_link_in_a_formula_ends_at_the_edge_of_the_paper() {
    let sheet = |x: f32, y, width, height| Rect {
        x: 20.0 + x,
        y,
        width,
        height,
    };
    let cases = [
        (
            r"\smash{\href{https://x}{\rule[-6em]{0.5em}{13em}}}",
            Some(sheet(0.0, 0.0, 5.0, 20.0)),
        ),
        (
            r"\rlap{\href{https://x}{\rule{4em}{1em}}}x",
            Some(sheet(0.0, 3.0, 20.0, 10.0)),
        ),
        (r"\rlap{\rule{6em}{1em}\href{https://x}{y}}x", None),
    ];
    for (tex, rect) in cases {
        let mut pane = Pane::new(&format!("${tex}$"), Mode::Preview, 60.0, 200.0);
        let gap = Length::new(10.0).unwrap();
        let size = Size::new(20.0, 20.0).unwrap();
        let paper = Paper::new(size, Margins::default(), 1, gap, 1.0).unwrap();
        pane.settings.flow = Flow::Pages(paper);
        pane.update(Scroll::Keep);
        assert_eq!(
            pane.show().page(0).unwrap().rect,
            sheet(0.0, 0.0, 20.0, 20.0)
        );
        let links: Vec<_> = pane.show().links().map(|link| link.rect).collect();
        assert_eq!(links, Vec::from_iter(rect), "{tex}");
        // Without paper nothing is cut.
        pane.settings.flow = Flow::Scroll;
        pane.update(Scroll::Keep);
        assert_eq!(pane.show().links().count(), 1);
    }
}

/// A letter that is wider than the paper.
#[test]
fn a_panel_and_a_selection_end_at_the_edge_of_the_paper() {
    let none = Length::new(0.0).unwrap();
    let margins = Margins {
        top: none,
        left: none,
        right: none,
        bottom: none,
    };
    let gap = Length::new(10.0).unwrap();
    for text in ["`x`", "[x](u)", "`xy` `z`"] {
        for columns in [1, 2] {
            let mut pane = Pane::new(text, Mode::Preview, 60.0, 200.0);
            let size = Size::new(4.0, 20.0).unwrap();
            let paper = Paper::new(size, margins, columns, gap, 1.0).unwrap();
            pane.settings.flow = Flow::Pages(paper);
            pane.update(Scroll::Keep);
            pane.finish();
            pane.update(Scroll::Keep);
            assert_apart(&pane);
            let show = pane.show();
            let mut rects = Vec::new();
            show.rects(0..text.len(), &mut rects).unwrap();
            assert!(rects.iter().any(|r| r.width == 4.0));
            rects.extend(show.links().map(|link| link.rect));
            rects.extend(show.lines().map(|line| line.rect));
            for at in 0..=text.len() {
                rects.push(show.caret(after(at)).unwrap().rect);
            }
            let is_on_a_sheet = |r: &Rect| {
                show.pages().any(|page| {
                    let sheet = page.rect;
                    r.x >= sheet.x
                        && r.x + r.width <= sheet.x + sheet.width
                        && r.y >= sheet.y
                        && r.y + r.height <= sheet.y + sheet.height
                })
            };
            for rect in rects {
                assert!(is_on_a_sheet(&rect), "{text}: {rect:?}");
            }
        }
    }
}

#[test]
fn the_built_in_painter_clips_in_pixels_of_a_larger_surface() {
    let text = format!("a\n\nb\n\nc\n\n{TALL}\n\nd");
    let mut pane = Pane::new(&text, Mode::Preview, 130.0, 140.0);
    pane.settings.flow = paper(100.0, 50.0, 1, 1.0);
    pane.update(Scroll::Keep);
    let mut list = DisplayList::default();
    pane.show().paint(&mut list);
    let sheets: Vec<_> = pane.show().pages().map(|p| p.rect).collect();
    let (width, height, scale) = (200, 260, 1.5);
    let mut bytes = vec![0; width * height * 4];
    for layer in [Layer::Background, Layer::Content] {
        let target = raster::Target {
            pixels: &mut bytes,
            width: width as u32,
            height: height as u32,
            scale,
            layer,
        };
        raster::draw(&list, &mut pane.res.borrow_mut(), target).unwrap();
    }
    let mut dark = 0;
    for (i, pixel) in bytes.chunks_exact(4).enumerate() {
        let (x, y) = ((i % width) as f32, (i / width) as f32);
        let is_in = |r: &Rect| {
            x + 1.0 > r.x * scale
                && y + 1.0 > r.y * scale
                && x < (r.x + r.width) * scale
                && y < (r.y + r.height).min(140.0) * scale
        };
        if sheets.iter().any(is_in) {
            dark += usize::from(pixel == [11, 12, 16, 255]);
        } else {
            assert_eq!(pixel, [0; 4], "{x}, {y}");
        }
    }
    assert!(dark > 20, "the rule is there: {dark}");
}

#[test]
fn a_sheet_that_leaves_the_viewport_paints_nothing_there() {
    // Within the letters of the second line.
    const HEIGHT: usize = 42;
    let mut pane = Pane::new(&"mmmm ".repeat(60), Mode::Preview, 60.0, HEIGHT as f32);
    pane.settings.flow = paper(100.0, 100.0, 1, 1.0);
    pane.update(Scroll::Keep);
    let sheet = pane.show().page(0).unwrap().rect;
    assert!(sheet.x + sheet.width > 80.0 && sheet.y + sheet.height > 80.0);
    let mut list = DisplayList::default();
    pane.show().paint(&mut list);
    let (width, height) = (120, 120);
    let mut bytes = vec![0; width * height * 4];
    let target = raster::Target {
        pixels: &mut bytes,
        width: width as u32,
        height: height as u32,
        scale: 1.0,
        layer: Layer::Content,
    };
    raster::draw(&list, &mut pane.res.borrow_mut(), target).unwrap();
    let mut near = [0; 2];
    for (i, pixel) in bytes.chunks_exact(4).enumerate() {
        let (x, y) = (i % width, i / width);
        if x >= 60 || y >= HEIGHT {
            assert_eq!(pixel, [0; 4], "{x}, {y}");
        } else if pixel[3] > 0 {
            near[0] += usize::from(x >= 57);
            near[1] += usize::from(y + 3 >= HEIGHT);
        }
    }
    assert!(
        near[0] > 0 && near[1] > 0,
        "text crosses both edges: {near:?}"
    );
}

#[test]
fn a_float_goes_over_the_edge_of_a_sheet() {
    let mut pane = Pane::new(r"aaaa $\rule{2em}{3em}$", Mode::Live, 160.0, 200.0);
    pane.settings.flow = paper(100.0, 20.0, 1, 1.0);
    pane.selections = vec![caret(after(7))];
    pane.update(Scroll::Keep);
    let area = pane.show().float().unwrap().rect;
    let sheet = pane.show().page(0).unwrap().rect;
    assert!(area.y + area.height > sheet.y + sheet.height + 4.0);
    let mut list = DisplayList::default();
    pane.show().paint(&mut list);
    let (x, y) = (area.x + 2.0, area.y + area.height - 2.0);
    let corner = y as usize * 160 + x as usize;
    let panel = pane.settings.palette.floating;
    assert_eq!(boxes(&list)[corner], Some(panel));
    assert_eq!(pixels(&pane, &list)[4 * corner..][..4], panel);
}

fn any_text() -> impl Strategy<Value = String> {
    let block = prop_oneof![
        Just("words and more words on one line".to_owned()),
        Just(TALL.to_owned()),
        Just(r"$$x\smash{\rule[2em]{1em}{4em}}$$".to_owned()),
        Just(r"- $\smash{\frac{\frac{a}{b}}{\sqrt{c}}}$ `code`".to_owned()),
        Just("> quote\n\n![p](p)".to_owned()),
        Just("```\none\ntwo\nthree\n```".to_owned()),
        Just(format!("|a|{TALL}|\n|-|-|\n|{TALL}|b|\n|c|d|")),
    ];
    prop::collection::vec(block, 1..12).prop_map(|blocks| blocks.join("\n\n"))
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 60,
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x6a_0052),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn sheets_on_screen_are_those_of_the_export(
        text in any_text(),
        columns in 1..4u32,
        size in (60..160u16, 30..120u16),
        x in -20..200i16,
        ys in prop::collection::vec(-100..400i16, 1..4),
    ) {
        let mut pane = Pane::new(&text, Mode::Preview, 250.0, 180.0);
        pane.settings.flow = paper(size.0.into(), size.1.into(), columns, 1.0);
        pane.update(Scroll::Keep);
        // Sheets in the middle of a wide pane can begin at half a pixel.
        let first = pane.show().pages().next().unwrap().rect;
        if first.x.fract() != 0.0 {
            pane.size = Size::new(251.0, 180.0).unwrap();
        }
        for y in ys {
            pane.update(Scroll::By(Delta::new(x.into(), y.into()).unwrap()));
            assert_apart(&pane);
        }
    }
}
