//! Breaks as a reader and an editor see them.

mod clip;
mod held;
mod jumps;
mod nearest;
mod overhang;
mod run;
mod smash;

use super::pane::{Pane, after, by, caret, point};
use crate::{
    Align, Delta, DisplayList, ExternalState, Flow, Input, JumpState, Layer, Length, Margins, Mode,
    ObjectKind, Paper, PreviewState, QueryError, Scroll, Size, Step, UpdateError, raster,
};

fn paper(width: f32, height: f32, columns: u32, zoom: f32) -> Flow {
    let size = Size::new(width + 20.0, height + 20.0).unwrap();
    let margin = Length::new(10.0).unwrap();
    let margins = Margins {
        top: margin,
        left: margin,
        right: margin,
        bottom: margin,
    };
    Flow::Pages(Paper::new(size, margins, columns, margin, zoom).unwrap())
}

#[test]
fn a_move_across_a_sheet_keeps_the_x_in_the_text() {
    let text = "abcd\nefgh\nijkl\nmnop";
    let mut pane = Pane::new(text, Mode::Source, 250.0, 70.0);
    pane.settings.flow = paper(100.0, 40.0, 2, 1.0);
    let report = pane.update(Scroll::Keep);
    let pages = report.scroll.pages.unwrap();
    assert_eq!(pages.count, 2);
    assert!(pages.exact);
    let layout = pane.show();
    let pages: Vec<_> = layout.pages().collect();
    assert_eq!(pages, [layout.page(0).unwrap(), layout.page(1).unwrap()]);
    assert_eq!(pages[0].range, 0..10);
    assert_eq!(pages[1].range, 10..text.len());
    assert_eq!(pages[1].rect.x, 130.0);
    let start = after(7);
    let a = layout.caret(start).unwrap();
    let b = layout.step(start, Step::Down { x: a.x }).unwrap();
    let at = layout.caret(b).unwrap();
    assert_eq!(b.offset, 12);
    // Two letters in the source face at six units per letter.
    assert_eq!((a.x, at.x), (12.0, 12.0));
    assert_eq!((a.rect.x, at.rect.x), (22.0, 152.0));
    assert_eq!(layout.hit(point(152.0, 19.0)).at.offset, 12);
    assert_eq!(layout.page(2), Err(QueryError::NoSuchPlace));
    let mut ink = DisplayList::default();
    layout.paint_page(1, &mut ink).unwrap();
    assert_eq!(ink.viewport(), Size::new(120.0, 60.0).unwrap());
    assert_eq!(ink.glyphs()[0].x, 10.0);
    assert_eq!(ink.glyphs().len(), 8);
}

#[test]
fn a_jump_can_be_pending_and_cannot_land_after_the_last_page() {
    let mut pane = Pane::new(&"a\n\n".repeat(200), Mode::Source, 80.0, 60.0);
    pane.settings.flow = paper(60.0, 40.0, 1, 1.0);
    let report = pane.update(Scroll::Page(400));
    assert_eq!(report.scroll.jump.unwrap().state, JumpState::Pending);
    assert_eq!(pane.show().page(400), Err(QueryError::NotBroken));
    pane.finish();
    assert_eq!(pane.show().page(400), Err(QueryError::NotBroken));
    let report = pane.update(Scroll::Keep);
    assert_eq!(report.scroll.jump.unwrap().state, JumpState::NoSuchPage);
    let pages = report.scroll.pages.unwrap();
    assert!(pages.exact);
    assert_eq!(pane.show().pages().last().unwrap().number, pages.count - 1);
    assert_eq!(pane.show().page(400), Err(QueryError::NoSuchPlace));
    assert!(pane.update(by(-1.0)).scroll.jump.is_none());
}

#[test]
fn invalid_paper_and_scroll_do_not_change_a_frame() {
    let m = Margins::default();
    let gap = Length::ZERO;
    let size = Size::new(100.0, 40.0).unwrap();
    for zoom in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(Paper::new(size, m, 1, gap, zoom).is_none());
    }
    assert!(Paper::new(size, m, 0, gap, 1.0).is_none());
    assert!(
        Paper::new(
            size,
            Margins {
                left: Length::new(100.0).unwrap(),
                ..m
            },
            1,
            gap,
            1.0
        )
        .is_none()
    );
    assert!(Paper::new(Size::new(1.0, 0.001).unwrap(), m, 1, gap, 1.0).is_none());
    let mut pane = Pane::new("only one", Mode::Live, 120.0, 60.0);
    let old = pane.update(Scroll::Keep);
    assert_eq!(old.scroll.pages, None);
    assert_eq!(pane.show().pages().count(), 0);
    assert_eq!(pane.show().page(0), Err(QueryError::NoSuchPlace));
    let mut other = pane.settings.clone();
    other.palette.paper = [55, 99, 100, 255];
    let input = Input {
        revision: pane.doc.revision(),
        settings: &other,
        viewport: size,
        scroll: Scroll::Page(0),
        now: pane.now,
        selections: &[],
        reveal: &[],
        pointer_down: false,
    };
    let result = pane
        .view
        .update(&pane.doc, &mut pane.res.borrow_mut(), &input);
    assert!(matches!(result, Err(UpdateError::NoPages)));
    assert_eq!(pane.view.stamp(), Some(&old.stamp));
    let mut ink = DisplayList::default();
    pane.show().paint(&mut ink);
    assert_eq!(ink.rectangles()[0].color, pane.settings.palette.paper);
    let before = pane.screen();
    pane.settings.flow = paper(100.0, 40.0, 1, 1.0);
    let pages = pane.update(Scroll::Keep);
    assert_ne!(pages.stamp, old.stamp);
    assert_eq!(pages.scroll.pages.unwrap().count, 1);
    pane.settings.flow = Flow::Scroll;
    assert_eq!(pane.update(Scroll::Keep).scroll.pages, None);
    assert_eq!(pane.screen(), before);
}

#[test]
fn an_arrival_needs_the_prefix_but_not_the_rest_of_the_document() {
    let mut pane = Pane::new(&"a\n\n".repeat(120), Mode::Source, 80.0, 60.0);
    pane.settings.flow = paper(60.0, 40.0, 1, 1.0);
    let first = pane.update(Scroll::Page(0));
    assert!(!first.scroll.pages.unwrap().exact);
    assert!(pane.show().page(0).unwrap().exact);
    assert_eq!(first.scroll.jump.unwrap().state, JumpState::Arrived);
    let next = pane.update(Scroll::Page(20));
    assert_eq!(next.scroll.jump.unwrap().state, JumpState::Pending);
    let early = pane.show().page(20).unwrap();
    assert!(!early.exact);
    assert_eq!(early.rect.y, 0.0);
    let progress = pane
        .view
        .advance(&pane.doc, &mut pane.res.borrow_mut(), 60)
        .unwrap();
    assert!(progress.remaining > 0);
    assert_eq!(pane.show().page(20), Ok(early));
    let after = pane.update(Scroll::Keep);
    assert_eq!(after.scroll.jump.unwrap().state, JumpState::Arrived);
    assert_eq!(pane.show().page(20).unwrap().rect.y, 0.0);
    assert!(!after.scroll.pages.unwrap().exact);
}

#[test]
fn an_offscreen_page_is_prepared_in_one_round_without_changing_the_stamp() {
    let mut pane = Pane::new(&"x\n\n".repeat(100), Mode::Source, 80.0, 88.0);
    pane.settings.flow = paper(60.0, 68.0, 1, 1.0);
    let first = pane.update(Scroll::Keep);
    assert!(first.remaining > 0);
    assert_eq!(pane.show().page(30), Err(QueryError::NotBroken));
    let mut out = DisplayList::default();
    pane.show().paint(&mut out);
    let old = out.glyphs().to_vec();
    assert_eq!(
        pane.show().paint_page(30, &mut out),
        Err(QueryError::NotBroken)
    );
    pane.finish();
    assert_eq!(pane.show().page(30), Err(QueryError::NotBroken));
    let exact = pane.update(Scroll::Keep);
    assert!(exact.scroll.pages.unwrap().exact);
    let page = pane.show().page(30).unwrap();
    assert!(page.exact && page.rect.y > 100.0);
    let Err(QueryError::NotLaidOut(need)) = pane.show().paint_page(30, &mut out) else {
        panic!("this view must not hold the whole document")
    };
    assert_eq!(out.glyphs(), old);
    pane.view
        .prepare(&pane.doc, &mut pane.res.borrow_mut(), &need)
        .unwrap();
    assert_eq!(pane.view.stamp(), Some(&exact.stamp));
    pane.show().paint_page(30, &mut out).unwrap();
    assert_eq!(out.glyphs().len(), 2);
    assert_eq!(pane.show().page(30), Ok(page));
    assert_eq!(
        pane.update(Scroll::Page(30)).scroll.jump.unwrap().state,
        JumpState::Arrived
    );
    assert!(
        pane.view
            .prepare(&pane.doc, &mut pane.res.borrow_mut(), &need)
            .is_err()
    );
    let mut on_screen = DisplayList::default();
    pane.show().paint(&mut on_screen);
    assert_eq!(out.glyphs(), on_screen.glyphs());
}

#[test]
fn a_tall_line_occupies_just_one_page_and_all_its_ink_scales() {
    let mut pane = Pane::new("A\nB\nC", Mode::Source, 260.0, 40.0);
    pane.settings.flow = paper(60.0, 8.0, 3, 1.0);
    let r = pane.update(Scroll::Keep);
    assert_eq!(r.scroll.pages.unwrap().count, 3);
    let show = pane.show();
    let mut out = DisplayList::default();
    show.paint(&mut out);
    assert_eq!(out.glyphs().len(), 3);
    assert_eq!(out.runs()[0].size, 5.0);
    let mut spans = Vec::new();
    show.rects(0..5, &mut spans).unwrap();
    for (i, line) in show.lines().enumerate() {
        let rect = line.rect;
        assert_eq!(rect, spans[i]);
        assert_eq!((rect.height, rect.width), (8.0, 3.0));
        assert_eq!((rect.x, rect.y), (25.0 + 90.0 * i as f32, 10.0));
        assert_eq!(rect.x, out.glyphs()[i].x);
        assert_eq!(show.hit(point(rect.x + 0.5, 13.0)).at.offset, i * 2);
    }
}

#[test]
fn zoom_about_a_point_and_horizontal_pan_leave_the_breaks_alone() {
    let mut pane = Pane::new("abcd\nefgh\nijkl\nmnop", Mode::Source, 120.0, 52.0);
    pane.settings.flow = paper(100.0, 32.0, 1, 1.0);
    pane.update(Scroll::Keep);
    let work = |p: &Pane| (p.view.work(), p.view.sheets.as_ref().unwrap().breaks.work);
    let before = work(&pane);
    let center = point(22.0, 18.0);
    let at = pane.show().hit(center).at;
    pane.settings.flow = paper(100.0, 32.0, 2, 2.0);
    pane.update(Scroll::Around(center));
    let show = pane.show();
    assert_eq!(show.hit(center).at, at);
    assert_eq!(show.caret(at).unwrap().x, 12.0);
    assert_eq!(show.caret(at).unwrap().rect.x, 22.0);
    assert_eq!(show.line(at).unwrap().rect.height, 32.0);
    let mut ink = DisplayList::default();
    show.paint(&mut ink);
    assert_eq!(ink.runs()[0].size, 20.0);
    assert_eq!(ink.glyphs()[0].x, -2.0);
    assert_eq!(work(&pane), before);
    pane.update(Scroll::By(Delta::new(88.0, 0.0).unwrap()));
    let mut spans = Vec::new();
    pane.show().rects(0..4, &mut spans).unwrap();
    assert!(spans.is_empty());
    assert_eq!(pane.show().lines().count(), 0);
    pane.update(Scroll::To {
        at: after(12),
        align: Align::Start,
    });
    let rect = pane.show().caret(after(12)).unwrap().rect;
    assert!((0.0..=120.0).contains(&rect.x));
    assert_eq!(pane.show().line(after(12)).unwrap().rect.y, 0.0);
    assert_eq!(work(&pane), before);
}

fn pixels(pane: &Pane, list: &DisplayList) -> Vec<u8> {
    let width = list.viewport().width() as u32;
    let height = list.viewport().height() as u32;
    let mut bytes = vec![0; (width * height * 4) as usize];
    for layer in [Layer::Background, Layer::Content] {
        let target = raster::Target {
            pixels: &mut bytes,
            width,
            height,
            scale: 1.0,
            layer,
        };
        raster::draw(list, &mut pane.res.borrow_mut(), target).unwrap();
    }
    bytes
}

/// The mask of a clip adds up to one step of rounding.
fn is_near(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 1)
}

#[test]
fn an_export_has_its_own_paper_and_matches_the_pixels_of_a_whole_sheet() {
    let mut pane = Pane::new("a\nb\nc\nd", Mode::Source, 170.0, 52.0);
    pane.settings.flow = paper(60.0, 32.0, 2, 1.0);
    pane.update(Scroll::Keep);
    let mut out = DisplayList::default();
    pane.show().paint(&mut out);
    let all = pixels(&pane, &out);
    pane.show().paint_page(1, &mut out).unwrap();
    let second = pixels(&pane, &out);
    assert!(
        second
            .chunks_exact(4)
            .any(|c| c == pane.settings.palette.code || c == pane.settings.palette.text)
    );
    for (row, one) in all.chunks_exact(4 * 170).zip(second.chunks_exact(4 * 80)) {
        assert!(is_near(one, &row[4 * 90..]));
        assert!(row[4 * 80..4 * 90].iter().all(|v| *v == 0));
    }
    pane.settings.flow = paper(60.0, 32.0, 1, 1.75);
    pane.update(by(35.0));
    pane.show().paint_page(1, &mut out).unwrap();
    assert_eq!(pixels(&pane, &out), second);
}

#[test]
fn a_late_picture_moves_whole_and_scales_with_its_line() {
    let mut pane = Pane::new("top\n\n![a](a.png)\n\nend", Mode::Preview, 380.0, 100.0);
    pane.settings.flow = paper(100.0, 72.0, 3, 1.0);
    let first = pane.update(Scroll::Keep);
    let [id] = first.wanted[..] else {
        panic!("only the image")
    };
    assert!(!first.scroll.pages.unwrap().exact);
    assert!(!pane.show().page(0).unwrap().exact);
    let mut out = DisplayList::default();
    pane.show().paint(&mut out);
    let before = out.externals()[0].rect;
    pane.is_down = true;
    pane.update(Scroll::Keep);
    let size = Size::new(50.0, 200.0).unwrap();
    pane.answer(&[ExternalState::Ready { size }]);
    pane.update(Scroll::Keep);
    pane.show().paint(&mut out);
    assert_eq!(out.externals()[0].rect, before);
    pane.is_down = false;
    let r = pane.update(Scroll::Keep);
    assert!(r.scroll.pages.unwrap().exact);
    assert_eq!(r.scroll.pages.unwrap().count, 3);
    let show = pane.show();
    show.paint(&mut out);
    let [image] = out.externals() else {
        panic!("one scaling of the picture")
    };
    assert!(image.ready);
    assert!(image.rect.x >= 140.0 && image.rect.y >= 10.0);
    assert!(image.rect.height > 60.0 && image.rect.y + image.rect.height <= 82.001);
    assert!((image.rect.height / image.rect.width - 4.0).abs() < 0.001);
    let hit = show.hit(point(image.rect.x + 2.0, image.rect.y + 20.0));
    assert_eq!(hit.object.unwrap().kind, ObjectKind::Image(id));
    let mut spans = Vec::new();
    show.rects(6..7, &mut spans).unwrap();
    assert_eq!(spans[0].x, image.rect.x);
    assert_eq!(spans[0].width, image.rect.width);
    show.paint_page(0, &mut out).unwrap();
    assert_eq!(out.externals(), []);
    show.paint_page(1, &mut out).unwrap();
    assert_eq!(out.externals()[0].id, id);
    show.paint_page(2, &mut out).unwrap();
    assert_eq!(out.externals(), []);
}

#[test]
fn the_cells_of_a_band_travel_together_and_the_header_stays_on_the_first_sheet() {
    let source = "|h|i|\n|-|-|\n|a|b|\n|c|d|";
    let mut pane = Pane::new(source, Mode::Preview, 260.0, 48.0);
    pane.settings.flow = paper(60.0, 24.0, 3, 1.0);
    assert_eq!(pane.update(Scroll::Keep).scroll.pages.unwrap().count, 3);
    let screen = pane.screen();
    assert_eq!(
        screen.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(),
        ["h", "i", "a", "b", "c", "d"]
    );
    let show = pane.show();
    let mut out = DisplayList::default();
    for n in 0..3 {
        let page = show.page(n).unwrap();
        assert_eq!(page.range, [0..13, 13..19, 19..source.len()][n as usize]);
        let band = &screen[n as usize * 2..][..2];
        assert_eq!(band[0].1.y, band[1].1.y);
        for (text, rect) in band {
            assert!((page.rect.x..page.rect.x + 80.0).contains(&rect.x));
            assert!(source[page.range.clone()].contains(text));
            let at = show.hit(point(rect.x + 1.0, rect.y + 1.0)).at;
            assert_eq!(show.line(at).unwrap().text, text);
        }
        show.paint_page(n, &mut out).unwrap();
        assert_eq!(out.glyphs().len(), 2);
        assert_eq!(
            out.rectangles()
                .iter()
                .filter(|r| r.color == pane.settings.palette.panel)
                .count(),
            usize::from(n == 0)
        );
    }
}

#[test]
fn a_companion_keeps_the_links_of_the_formula_when_its_page_is_zoomed() {
    let text = r"$$\href{a.md}{x}$$";
    let mut pane = Pane::new(text, Mode::Live, 690.0, 88.0);
    pane.settings.flow = paper(150.0, 24.0, 2, 2.0);
    pane.selections = vec![caret(after(4))];
    pane.update(Scroll::Keep);
    let show = pane.show();
    let preview = show.companion().unwrap();
    assert_eq!(preview.state, PreviewState::Current);
    assert!(preview.rect.x >= 350.0);
    assert_eq!(show.page(0).unwrap().range, 0..text.len());
    assert_eq!(show.page(1).unwrap().range, text.len()..text.len());
    let link = show.links().next().unwrap();
    assert_eq!(link.target, "a.md");
    assert!(link.rect.x >= preview.rect.x);
    let p = point(
        link.rect.x + link.rect.width * 0.5,
        link.rect.y + link.rect.height * 0.5,
    );
    assert_eq!(show.hit(p).link.as_ref(), Some(&link));
    let mut out = DisplayList::default();
    show.paint_page(1, &mut out).unwrap();
    let [g] = out.glyphs() else { panic!("only x") };
    assert!((g.x * 2.0 + 350.0 - link.rect.x).abs() < 3.0);
    assert!(
        out.runs()
            .iter()
            .any(|r| r.color == pane.settings.palette.link)
    );
}

#[test]
fn reflow_after_edits_agrees_with_a_new_view_in_each_mode() {
    use super::{
        pane::{any_page, offset},
        view::seen,
    };
    use crate::{View, source::tests::runner};
    use proptest::prelude::*;

    // Before an edit is looked at, a drag begins with it or behind it.
    let drags = prop::option::of((any::<bool>(), 0..9_usize, -150.0..150.0_f32));
    let edit = (0.0..1.0_f64, 0.0..0.25_f64, any_page(4), drags);
    let edits = prop::collection::vec(edit, 1..5);
    let modes = prop::sample::select(vec![Mode::Live, Mode::Source, Mode::Preview]);
    let generate = (any_page(14), modes, edits, 1..4_u32, 8..85_u32);
    let snapshot = |p: &mut Pane| {
        p.update(Scroll::Page(0));
        p.finish();
        p.answer(&[ExternalState::Ready {
            size: Size::new(40.0, 80.0).unwrap(),
        }]);
        p.update(Scroll::Keep);
        p.finish();
        let pages = p.update(Scroll::Page(0)).scroll.pages.unwrap();
        assert!(pages.exact);
        p.view.assert_sound();
        let answers: Vec<_> = (0..pages.count)
            .map(|n| p.show().page(n).unwrap())
            .collect();
        let mut end = 0;
        for page in &answers {
            assert_eq!(page.range.start, end);
            assert!(page.exact && p.doc.text().get(page.range.clone()).is_some());
            end = page.range.end;
        }
        assert_eq!(end, p.doc.text().len());
        let mut ink = DisplayList::default();
        p.show().paint(&mut ink);
        (
            answers,
            seen(p),
            ink.glyphs().to_vec(),
            ink.rectangles().to_vec(),
            ink.externals().to_vec(),
        )
    };
    let shared = std::rc::Rc::new(std::cell::RefCell::new(super::pane::resources()));
    runner(62483, 64)
        .run(&generate, |(text, mode, edits, cols, h)| {
            let mut pane = Pane::with(&shared, &text, mode, 320.0, 160.0);
            pane.settings.flow = paper(80.0, h as f32, cols, 1.25);
            pane.update(Scroll::Page(0));
            for (start, len, new, drag) in edits {
                let a = offset(pane.doc.text(), start);
                let b = offset(pane.doc.text(), (start + len).min(1.0));
                if matches!(drag, Some((true, ..))) {
                    pane.is_down = true;
                    pane.update(Scroll::Keep);
                    let res = &mut pane.res.borrow_mut();
                    pane.view.advance(&pane.doc, res, 4).unwrap();
                }
                pane.edit(a..b, &new);
                if let Some((_, blocks, y)) = drag {
                    pane.is_down = true;
                    for scroll in [by(y), Scroll::Keep, by(-y)] {
                        pane.update(scroll);
                        let res = &mut pane.res.borrow_mut();
                        pane.view.advance(&pane.doc, res, blocks).unwrap();
                        pane.view.assert_sound();
                    }
                    pane.is_down = false;
                }
                let incremental = snapshot(&mut pane);
                let old = std::mem::replace(&mut pane.view, View::new(&pane.doc));
                let clean = snapshot(&mut pane);
                pane.view = old;
                prop_assert_eq!(incremental, clean, "after editing {:?}", pane.doc.text());
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_blank_page_can_be_queried_without_preparing_its_gaps() {
    let mut pane = Pane::new("", Mode::Preview, 120.0, 60.0);
    pane.settings.flow = paper(100.0, 40.0, 1, 1.0);
    pane.update(Scroll::Keep);
    assert_eq!(pane.show().page(0).unwrap().range, 0..0);
    assert_eq!(pane.show().caret(after(0)), Err(QueryError::NoSuchPlace));
    assert_eq!(pane.show().hit(point(60.0, 30.0)).at, after(0));
    let mut ink = DisplayList::default();
    pane.show().paint_page(0, &mut ink).unwrap();
    assert!(ink.glyphs().is_empty());
    assert_eq!(ink.rectangles().len(), 1);
}

#[test]
fn a_viewport_in_a_margin_or_gap_stays_put() {
    let mut pane = Pane::new("one\ntwo\nthree", Mode::Source, 120.0, 6.0);
    pane.settings.flow = paper(100.0, 16.0, 1, 1.0);
    let first = pane.update(Scroll::Keep);
    assert_eq!(first.scroll.offset.y(), 0.0);
    assert_eq!(pane.update(Scroll::Keep).stamp, first.stamp);
    let over_gap = pane.update(by(38.0));
    assert_eq!(over_gap.scroll.offset.y(), 38.0);
    assert_eq!(pane.show().pages().count(), 0);
    assert_eq!(pane.update(Scroll::Keep).stamp, over_gap.stamp);
    assert_eq!(pane.update(by(19.0)).scroll.offset.y(), 57.0);
    assert_eq!(pane.show().lines().next().unwrap().text, "two");
}

#[test]
fn an_edit_above_the_selection_can_change_its_column() {
    let mut pane = Pane::new("abc\ndef\nghi\njkl", Mode::Source, 120.0, 36.0);
    pane.settings.flow = paper(100.0, 16.0, 2, 1.0);
    pane.selections = vec![caret(after(5))];
    pane.update(Scroll::Page(1));
    pane.update(by(0.0));
    let old = pane.show().caret(after(5)).unwrap().rect;
    pane.edit(0..0, "xyz\n");
    pane.update(Scroll::Keep);
    let new = pane.show().caret(after(9)).unwrap().rect;
    assert_eq!(old, new);
    assert_eq!(pane.show().lines().next().unwrap().text, "def");
}

#[test]
fn code_panels_end_at_breaks_and_a_diagram_stands_whole() {
    let source = "```rust\nabc\ndef\nghi\n```\n\n```mermaid\na\n```";
    let mut pane = Pane::new(source, Mode::Preview, 510.0, 50.0);
    pane.settings.flow = paper(100.0, 20.0, 4, 1.0);
    pane.update(Scroll::Keep);
    pane.finish();
    pane.answer(&[ExternalState::Ready {
        size: Size::new(60.0, 120.0).unwrap(),
    }]);
    let report = pane.update(Scroll::Keep);
    assert_eq!(report.scroll.pages.unwrap().count, 4);
    let show = pane.show();
    let mut out = DisplayList::default();
    for n in 0..3 {
        show.paint_page(n, &mut out).unwrap();
        let panels: Vec<_> = out
            .rectangles()
            .iter()
            .filter(|r| r.color == pane.settings.palette.panel)
            .collect();
        assert_eq!(panels.len(), 1);
        assert!(panels[0].rect.height <= 20.0 && panels[0].rect.y >= 10.0);
        assert!(out.externals().is_empty());
        assert_eq!(out.glyphs().len(), 3);
    }
    show.paint_page(3, &mut out).unwrap();
    let [diagram] = out.externals() else {
        panic!("one diagram")
    };
    assert!(diagram.ready && diagram.rect.height <= 20.0);
    let p = point(390.0 + diagram.rect.x + 1.0, diagram.rect.y + 3.0);
    assert_eq!(
        show.hit(p).object.unwrap().kind,
        ObjectKind::Diagram(diagram.id)
    );
}

#[test]
fn a_float_is_a_screen_overlay_on_a_zoomed_page() {
    let mut pane = Pane::new(r"aaaa $\rule{2em}{3em}$", Mode::Live, 440.0, 220.0);
    pane.settings.flow = paper(200.0, 90.0, 1, 2.0);
    pane.selections = vec![caret(after(7))];
    pane.update(Scroll::Keep);
    let area = pane.show().float().unwrap().rect;
    let mut ink = DisplayList::default();
    pane.show().paint(&mut ink);
    let panel = ink
        .rectangles()
        .iter()
        .find(|r| r.color == pane.settings.palette.floating)
        .unwrap();
    assert_eq!(panel.rect, area);
    let pixels = pixels(&pane, &ink);
    let x = area.x.ceil() as usize + 16;
    let y = area.y.ceil() as usize + 16;
    let at = 4 * (440 * y + x);
    assert_eq!(pixels[at..at + 4], pane.settings.palette.text);
    pane.show().paint_page(0, &mut ink).unwrap();
    assert!(
        !ink.rectangles()
            .iter()
            .any(|r| r.color == pane.settings.palette.floating)
    );
}

#[test]
fn estimates_that_collapse_one_by_one_do_not_rescan_the_entire_window() {
    // A long target takes one short line. With this paper size each
    // estimate reaches far past the bottom of the read-ahead window.
    let text = format!("[x]({})\n\n", "a".repeat(320)).repeat(160);
    let mut pane = Pane::new(&text, Mode::Live, 40.0, 784.0);
    pane.settings.flow = paper(20.0, 19.0, 1, 1.0);
    pane.update(Scroll::Keep);
    let sheets = pane.view.sheets.as_ref().unwrap();
    let size = pane.view.slots().len();
    let measured = pane.view.work() as usize;
    let held = pane.view.held();
    let visits = sheets.visits;
    let passes = sheets.passes;
    let placements = sheets.breaks.work;
    assert_eq!(passes, 2);
    assert!(measured <= size);
    assert!(held >= 16 && held < size);
    assert!(visits <= 3 * measured);
    assert!(placements <= 3 * size);
    assert_eq!(pane.show().pages().count(), 16);
    pane.update(Scroll::Keep);
    assert_eq!(pane.view.work() as usize, measured);
    assert_eq!(pane.view.sheets.as_ref().unwrap().breaks.work, placements);
}

#[test]
fn rows_with_columns_beside_the_screen_settle_before_paint() {
    let text = format!("[x]({})\n\n", "a".repeat(60)).repeat(160);
    let mut pane = Pane::new(&text, Mode::Live, 40.0, 150.0);
    pane.settings.flow = paper(20.0, 19.0, 10, 1.0);
    for scroll in [Scroll::Keep, Scroll::Page(24), Scroll::Page(42)] {
        pane.update(scroll);
        let sheets = pane.view.sheets.as_ref().unwrap();
        let near = sheets.near();
        assert!(near.start.is_multiple_of(10) && near.len() >= 10);
        for n in near {
            assert!(sheets.breaks.is_measured(n, pane.view.heights()));
            for part in sheets.parts(n, false) {
                assert!(pane.view.laid(part.block).is_some());
            }
        }
        let mut out = DisplayList::default();
        pane.show().paint(&mut out);
        assert!(!out.glyphs().is_empty());
        pane.view.assert_sound();
    }
}

#[test]
fn empty_first_cells_and_missing_last_cells_have_a_cut_per_band() {
    for (source, columns) in [("|h|\n|-|\n| |", 1), ("|h|i|\n|-|-|\n| |b|\n|c|", 2)] {
        for mode in [Mode::Preview, Mode::Live, Mode::Source] {
            let mut pane = Pane::new(source, mode, 400.0, 220.0);
            pane.settings.flow = paper(120.0, 24.0, 2, 1.0);
            pane.settings.table = crate::TableSource::Whole;
            pane.selections = vec![caret(after(1))];
            let count = pane.update(Scroll::Keep).scroll.pages.unwrap().count;
            let laid = pane.view.laid(0).unwrap();
            if mode == Mode::Preview {
                let grid = laid.grid.as_ref().unwrap();
                assert_eq!(grid.edges.len(), columns + 1);
                assert_eq!(grid.bands.len(), count as usize);
                assert_eq!(grid.cells.len(), columns * grid.bands.len());
                assert!(
                    grid.cells
                        .iter()
                        .step_by(columns)
                        .all(|rows| !rows.is_empty())
                );
                if columns == 2 {
                    assert!(grid.cells.last().unwrap().is_empty());
                }
            } else {
                assert!(laid.grid.is_none());
                // The whole-table companion has its own sheet in Live.
                assert_eq!(
                    count as usize,
                    source.lines().count() + usize::from(mode == Mode::Live)
                );
            }
            let mut start = 0;
            let mut list = DisplayList::default();
            for i in 0..count {
                let page = pane.show().page(i).unwrap();
                assert_eq!(page.range.start, start);
                if mode == Mode::Live && i + 1 == count {
                    assert_eq!(page.range, source.len()..source.len());
                    assert!(pane.show().companion().is_some());
                } else {
                    assert!(page.range.end > start);
                }
                start = page.range.end;
                pane.show().paint_page(i, &mut list).unwrap();
            }
            assert_eq!(start, source.len());
        }
    }
}

#[test]
fn table_cuts_follow_bands_and_a_revealed_companion_stays_whole() {
    let shared = std::rc::Rc::new(std::cell::RefCell::new(super::pane::resources()));
    for rows in 1..=7_u32 {
        let mut source = String::from("|h|i|\n|-|-|");
        for _ in 0..rows {
            source.push_str("\n|a|b|");
        }
        for bands in 1..=rows + 1 {
            let mut pane = Pane::with(&shared, &source, Mode::Preview, 800.0, 800.0);
            pane.settings.flow = paper(120.0, 24.0 * bands as f32, 3, 1.0);
            let report = pane.update(Scroll::Keep);
            let count = (rows + 1).div_ceil(bands);
            assert_eq!(report.scroll.pages.unwrap().count, count);
            let mut out = DisplayList::default();
            for n in 0..count {
                let b = n * bands;
                let shown = bands.min(rows + 1 - b);
                let at = |row| match row {
                    0 => 0,
                    r if r > rows => source.len(),
                    r => 7 + 6 * r as usize,
                };
                assert_eq!(pane.show().page(n).unwrap().range, at(b)..at(b + shown));
                pane.show().paint_page(n, &mut out).unwrap();
                assert_eq!(out.glyphs().len(), 2 * shown as usize);
            }
            pane.settings.mode = Mode::Live;
            pane.settings.table = crate::TableSource::Whole;
            pane.selections = vec![caret(after(1))];
            let last = pane.update(Scroll::Keep).scroll.pages.unwrap().count - 1;
            pane.show().paint_page(last, &mut out).unwrap();
            assert_eq!(out.glyphs().len(), 2 * (rows + 1) as usize);
            assert_eq!(
                pane.show().page(last).unwrap().range,
                source.len()..source.len()
            );
        }
    }
}

#[test]
fn a_zero_screen_export_can_release_prepared_pages_at_update() {
    let mut pane = Pane::new("a\n\nb\n\nc\n\nd", Mode::Preview, 0.0, 0.0);
    pane.settings.flow = paper(100.0, 24.0, 1, 1.0);
    pane.update(Scroll::Keep);
    pane.finish();
    let report = pane.update(Scroll::Keep);
    let retained = |p: &Pane| {
        (0..p.view.slots().len())
            .filter(|&i| p.view.laid(i).is_some())
            .count()
    };
    assert_eq!(retained(&pane), 0);
    let mut out = DisplayList::default();
    for i in 0..4 {
        let Err(QueryError::NotLaidOut(need)) = pane.show().paint_page(i, &mut out) else {
            panic!("no visible sheet")
        };
        pane.view
            .prepare(&pane.doc, &mut pane.res.borrow_mut(), &need)
            .unwrap();
        assert_eq!(pane.view.stamp(), Some(&report.stamp));
        for n in 0..=i {
            pane.show().paint_page(n, &mut out).unwrap();
            assert_eq!(out.glyphs().len(), 1);
        }
    }
    assert_eq!(retained(&pane), 4);
    pane.update(Scroll::Keep);
    assert_eq!(retained(&pane), 0);
}

#[test]
fn an_image_is_wanted_and_resolved_without_a_viewport() {
    let mut pane = Pane::new("![a](a.png)", Mode::Preview, 0.0, 0.0);
    pane.settings.flow = paper(100.0, 60.0, 1, 1.0);
    let first = pane.update(Scroll::Keep);
    assert!(first.wanted.is_empty());
    let p = pane
        .view
        .advance(&pane.doc, &mut pane.res.borrow_mut(), 1)
        .unwrap();
    let [id] = p.wanted[..] else {
        panic!("no image in {:?}", p.wanted)
    };
    assert_eq!(pane.show().page(0), Err(QueryError::NotBroken));
    let next = pane.update(Scroll::Keep);
    assert_eq!(next.wanted, [id]);
    assert!(!next.scroll.pages.unwrap().exact);
    pane.answer(&[ExternalState::Ready {
        size: Size::new(20.0, 30.0).unwrap(),
    }]);
    pane.update(Scroll::Keep);
    pane.finish();
    let last = pane.update(Scroll::Keep);
    assert!(last.wanted.is_empty() && last.scroll.pages.unwrap().exact);
    let mut list = DisplayList::default();
    let Err(QueryError::NotLaidOut(need)) = pane.show().paint_page(0, &mut list) else {
        panic!("page should be off screen")
    };
    pane.view
        .prepare(&pane.doc, &mut pane.res.borrow_mut(), &need)
        .unwrap();
    pane.show().paint_page(0, &mut list).unwrap();
    assert_eq!(list.externals()[0].id, id);
    assert_eq!(list.externals()[0].rect.height, 30.0);
}

#[test]
fn the_largest_paper_and_zoom_are_finite() {
    let big = 65_536.0;
    let size = Size::new(big, big).unwrap();
    let make = |z| {
        Paper::new(
            size,
            Margins::default(),
            u32::MAX,
            Length::new(big).unwrap(),
            z,
        )
    };
    assert!(make(f32::MAX).is_none());
    assert!(make(f32::INFINITY).is_none());
    let mut pane = Pane::new("a", Mode::Source, 200.0, 100.0);
    pane.settings.flow = Flow::Pages(make(big).unwrap());
    let report = pane.update(Scroll::Keep);
    let page = pane.show().page(0).unwrap();
    assert_eq!(page.rect.width, 4_294_967_296.0);
    assert_eq!(page.rect.height, report.scroll.content.height());
    assert!(page.rect.x.is_finite() && page.rect.y.is_finite());
}

#[test]
fn a_late_size_waits_for_update_even_while_preparing_an_offscreen_sheet() {
    let mut pane = Pane::new(
        "first\n\nsecond\n\n![a](a.png)\n\nlast",
        Mode::Preview,
        120.0,
        60.0,
    );
    pane.settings.flow = paper(100.0, 40.0, 1, 1.0);
    pane.update(Scroll::Keep);
    pane.finish();
    let ready = |h| ExternalState::Ready {
        size: Size::new(50.0, h).unwrap(),
    };
    pane.answer(&[ready(20.0)]);
    pane.update(Scroll::Keep);
    pane.finish();
    let stamp = pane.update(Scroll::Keep).stamp;
    let mut ink = DisplayList::default();
    let Err(QueryError::NotLaidOut(need)) = pane.show().paint_page(2, &mut ink) else {
        panic!("image should be away")
    };
    pane.answer(&[ready(100.0)]);
    pane.view
        .prepare(&pane.doc, &mut pane.res.borrow_mut(), &need)
        .unwrap();
    assert_eq!(pane.view.stamp(), Some(&stamp));
    pane.show().paint_page(2, &mut ink).unwrap();
    assert_eq!(ink.externals()[0].rect.height, 20.0);
    pane.update(Scroll::Page(2));
    pane.show().paint_page(2, &mut ink).unwrap();
    assert!((30.0..=40.0).contains(&ink.externals()[0].rect.height));
}

#[test]
fn an_exact_end_does_not_move_after_a_gap_on_a_following_page_is_suppressed() {
    let mut pane = Pane::new("a\n\nb\n\nc", Mode::Preview, 120.0, 40.0);
    pane.settings.flow = paper(100.0, 20.0, 1, 1.0);
    let initial = pane.update(Scroll::Keep);
    assert!(initial.remaining > 0);
    let first = pane.show().page(0).unwrap();
    assert!(first.exact);
    pane.finish();
    pane.update(Scroll::Keep);
    assert_eq!(first, pane.show().page(0).unwrap());
}

#[test]
fn the_top_edge_of_a_line_hits_that_line_even_at_a_block_boundary() {
    let mut pane = Pane::new("# title\nnext", Mode::Preview, 120.0, 110.0);
    pane.settings.flow = paper(100.0, 90.0, 1, 1.0);
    pane.update(Scroll::Keep);
    let rect = pane.show().lines().nth(1).unwrap().rect;
    let hit = pane.show().hit(point(rect.x + 1.0, rect.y));
    assert_eq!(pane.show().line(hit.at).unwrap().text, "next");
}

#[test]
fn a_hit_in_a_gap_takes_the_nearer_line_even_when_the_paper_is_offscreen() {
    let mut pane = Pane::new("first\nsecond\nthird\nfourth", Mode::Source, 120.0, 8.0);
    pane.settings.flow = paper(100.0, 16.0, 1, 1.0);
    pane.update(by(83.0));
    let layout = pane.show();
    assert_eq!(layout.pages().count(), 0);
    for (y, text) in [(0.0, "second"), (7.0, "third")] {
        let at = layout.hit(point(12.0, y)).at;
        assert_eq!(layout.line(at).unwrap().text, text);
    }
    // Two screens further there is still no paper.
    pane.size = Size::new(120.0, 1.0).unwrap();
    for (y, text) in [(3.0, "second"), (2.0, "third")] {
        pane.update(by(y));
        let layout = pane.show();
        let at = layout.hit(point(12.0, 0.0)).at;
        assert_eq!(layout.line(at).unwrap().text, text);
    }
}

/// A preview alone on a sheet has no line that a caret could go to. The nearest one
/// can be on a sheet more than one screen away.
#[test]
fn a_hit_on_a_sheet_without_a_line_goes_to_the_nearest_sheet_that_has_one() {
    let row = "| a | b |\n|---|---|\n";
    let text = format!("{row}{}\n\nend", "| c | d |\n".repeat(3));
    let open = |height| {
        let mut pane = Pane::new(&text, Mode::Live, 60.0, height);
        pane.settings.table = crate::TableSource::Whole;
        pane.settings.flow = paper(100.0, 104.0, 1, 1.0);
        pane.selections = vec![caret(after(3))];
        pane.update(Scroll::Keep);
        pane.finish();
        pane
    };
    let mut all = open(600.0);
    all.update(Scroll::Page(0));
    let at = all.show().companion().unwrap().rect.y;
    let sheet = all.show().page(1).unwrap().rect;
    assert!((sheet.y..sheet.y + sheet.height).contains(&at));
    let mut found = std::collections::BTreeSet::new();
    // With the second height one of both lines is just laid out where the other is nearer.
    for (height, y) in [10.0, 36.0]
        .map(|h| (0..=108).map(move |y| (h, y)))
        .into_iter()
        .flatten()
    {
        let mut pane = open(height);
        pane.update(Scroll::Page(1));
        pane.update(by(y as f32));
        let top = pane.show().page(1).unwrap().rect.y;
        for y in [0.5, height - 0.5] {
            // Beside the text area, so that it is not on the preview.
            let hit = pane.show().hit(point(2.0, y)).at;
            let same = point(2.0, y - top + sheet.y);
            assert_eq!(hit, all.show().hit(same).at, "{y} from {top}");
            found.insert(hit.offset);
        }
    }
    // The end of the table and the line after it.
    assert_eq!(found.len(), 2);
    assert!(!found.contains(&0));
}

#[test]
fn a_jump_depends_on_the_start_of_its_page_and_the_range_depends_on_the_end() {
    let mut pane = Pane::new("top\n\n![later](a.png)", Mode::Preview, 120.0, 40.0);
    pane.settings.flow = paper(100.0, 20.0, 1, 1.0);
    pane.update(Scroll::Keep);
    assert!(pane.show().page(0).unwrap().exact);
    let report = pane.update(Scroll::Page(1));
    assert!(!report.scroll.pages.unwrap().exact);
    assert!(!pane.show().page(1).unwrap().exact);
    assert_eq!(report.scroll.jump.unwrap().state, JumpState::Arrived);
    pane.answer(&[ExternalState::Ready {
        size: Size::new(30.0, 200.0).unwrap(),
    }]);
    let next = pane.update(Scroll::Keep);
    assert_eq!(next.scroll.jump.unwrap().state, JumpState::Arrived);
    assert!(pane.show().page(1).unwrap().exact);
}

#[test]
fn each_visible_sheet_has_a_screen_of_neighbours_for_keyboard_motion() {
    let text = "one\n\ntwo\n\nthree\n\nfour\n\nfive\n\nsix";
    let mut pane = Pane::new(text, Mode::Source, 100.0, 52.0);
    pane.settings.flow = paper(80.0, 32.0, 1, 1.0);
    pane.update(Scroll::Page(2));
    let layout = pane.show();
    assert_eq!(layout.pages().count(), 1);
    let at = |word: &str| after(text.find(word).unwrap());
    let up = layout.step(at("three"), Step::Previous).unwrap();
    assert_eq!(layout.line(up).unwrap().text, "");
    assert_eq!(layout.line(at("two")).unwrap().text, "two");
    assert_eq!(layout.line(at("four")).unwrap().text, "four");
    assert!(matches!(
        layout.line(at("six")),
        Err(QueryError::NotLaidOut(_))
    ));
}

#[test]
fn one_drag_across_sheets_reveals_only_when_released_and_the_edit_reflows() {
    let mut pane = Pane::new("**ab**\n**cd**\n**ef**", Mode::Live, 380.0, 40.0);
    pane.settings.flow = paper(100.0, 20.0, 3, 1.0);
    let first = pane.update(Scroll::Keep);
    let shown = pane.screen();
    assert_eq!(
        shown.iter().map(|row| &*row.0).collect::<Vec<_>>(),
        ["ab", "cd", "ef"]
    );
    let p = pane.show();
    let a = p.hit(point(10.0, 18.0)).at;
    let b = p.hit(point(150.0, 18.0)).at;
    pane.is_down = true;
    pane.update(Scroll::Keep);
    pane.selections = vec![crate::Selection { anchor: a, head: b }];
    let held = pane.update(Scroll::Keep);
    assert_eq!(pane.screen(), shown);
    assert_eq!(held.scroll.pages, first.scroll.pages);
    assert!(pane.show().revealed().is_empty());
    let mut selected = Vec::new();
    pane.show()
        .rects(a.offset..b.offset, &mut selected)
        .unwrap();
    assert_eq!(selected, [shown[0].1, shown[1].1]);
    pane.is_down = false;
    pane.update(Scroll::Keep);
    assert_eq!(pane.screen()[0].0, "**ab**");
    assert_eq!(pane.screen()[1].0, "**cd**");
    pane.edit(a.offset..b.offset, "word");
    pane.selections = vec![caret(after(a.offset + 4))];
    let report = pane.update(Scroll::Keep);
    assert_eq!(report.scroll.pages.unwrap().count, 2);
    assert_eq!(pane.screen()[0].0, "**word**");
    assert_eq!(pane.screen()[1].0, "ef");
}

#[test]
fn a_scaled_display_and_a_right_to_left_link_share_the_maps_of_their_pages() {
    let text = r"[אבג](b.md)

$$\href{a.md}{x}+\rule{1em}{7em}$$

end";
    let mut pane = Pane::new(text, Mode::Preview, 740.0, 88.0);
    pane.settings.flow = paper(100.0, 24.0, 3, 2.0);
    let report = pane.update(Scroll::Keep);
    assert_eq!(report.scroll.pages.unwrap().count, 3);
    let layout = pane.show();
    let links: Vec<_> = layout.links().collect();
    assert_eq!(links.len(), 2);
    for (i, link) in links.iter().enumerate() {
        let sheet = layout.page(i as u32).unwrap();
        let r = link.rect;
        assert!(r.x >= sheet.rect.x && r.x + r.width <= sheet.rect.x + sheet.rect.width);
        assert!(r.y >= 20.0 && r.y + r.height <= 68.001);
        let hit = layout.hit(point(r.x + 0.5 * r.width, r.y + 0.5 * r.height));
        assert_eq!(hit.link.as_ref(), Some(link));
        assert_eq!(
            hit.object.map(|o| o.kind),
            (i == 1).then_some(ObjectKind::Formula)
        );
    }
    assert_eq!(links[0].target, "b.md");
    assert_eq!(links[1].target, "a.md");
    let mut list = DisplayList::default();
    layout.paint_page(1, &mut list).unwrap();
    let rule = list
        .rectangles()
        .iter()
        .find(|r| r.color == pane.settings.palette.text)
        .unwrap();
    assert!((20.0..=24.0).contains(&rule.rect.height));
    assert!(
        list.runs()
            .iter()
            .any(|r| r.color == pane.settings.palette.link)
    );
}

#[test]
fn an_export_does_not_need_a_screen_and_a_late_number_waits_for_the_next_frame() {
    let equation = "$$\\begin{equation}x\\end{equation}$$\n\n";
    let text = format!(
        "$\\eqref{{last}}$\n\n{}$$\\begin{{equation}}y\\label{{last}}\\end{{equation}}$$",
        equation.repeat(70)
    );
    let mut pane = Pane::new(&text, Mode::Preview, 0.0, 0.0);
    pane.settings.flow = paper(180.0, 36.0, 2, 1.5);
    let r = pane.update(Scroll::Keep);
    assert!(r.unread > 0 && r.remaining > 0);
    assert_eq!(pane.view.held(), 0);
    assert_eq!(pane.show().pages().count(), 0);
    assert_eq!(pane.show().page(0), Err(QueryError::NotBroken));
    let stamp = r.stamp;
    pane.finish();
    assert_eq!(pane.view.stamp(), Some(&stamp));
    assert_eq!(pane.show().page(0), Err(QueryError::NotBroken));
    let r = pane.update(Scroll::Keep);
    assert!(r.scroll.pages.unwrap().exact);
    assert_ne!(stamp, r.stamp);
    let page = pane.show().page(0).unwrap();
    let mut out = DisplayList::default();
    let Err(QueryError::NotLaidOut(need)) = pane.show().paint_page(0, &mut out) else {
        panic!("no viewport holds the page")
    };
    pane.view
        .prepare(&pane.doc, &mut pane.res.borrow_mut(), &need)
        .unwrap();
    pane.show().paint_page(0, &mut out).unwrap();
    assert_eq!(pane.show().page(0), Ok(page));
    assert_eq!(out.glyphs().len(), 4); // (71)
    assert!(
        !out.runs()
            .iter()
            .any(|r| r.color == pane.settings.palette.error)
    );
}

#[test]
fn a_fraction_of_a_layout_unit_cannot_push_a_line_into_the_margin() {
    let paper = |height| {
        Paper::new(
            Size::new(100.0, height).unwrap(),
            Margins::default(),
            1,
            Length::ZERO,
            1.0,
        )
    };
    let height = 15.999;
    let mut pane = Pane::new("abc", Mode::Source, 100.0, 40.0);
    pane.settings.flow = Flow::Pages(paper(height).unwrap());
    pane.update(Scroll::Keep);
    let line = pane.show().lines().next().unwrap();
    assert!(line.rect.height <= height);
    assert!(paper(0.01).is_none());
    assert!(paper(1.0 / 64.0).is_some());
}

#[test]
fn a_soft_wrap_at_a_page_break_still_has_two_sides_of_one_stop() {
    use super::pane::before;
    let mut pane = Pane::new("abcdefghij", Mode::Live, 250.0, 40.0);
    pane.settings.flow = paper(15.0, 20.0, 5, 1.0);
    pane.update(Scroll::Keep);
    let p = pane.show();
    let pages: Vec<_> = p.pages().collect();
    assert!(pages.len() >= 3);
    for pair in pages.windows(2) {
        let at = pair[0].range.end;
        assert_eq!(at, pair[1].range.start);
        let back = p.caret(before(at)).unwrap();
        let forward = p.caret(after(at)).unwrap();
        assert!(back.rect.x < pair[0].rect.x + pair[0].rect.width);
        assert_eq!(forward.rect.x, pair[1].rect.x + 10.0);
        assert_eq!(p.line(before(at)).unwrap().range.end, at);
        assert_eq!(p.line(after(at)).unwrap().range.start, at);
        let mut ranges = Vec::new();
        p.rects(at - 1..at + 1, &mut ranges).unwrap();
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges[1].x, forward.rect.x);
    }
}

#[test]
fn a_zoom_from_a_tiny_sheet_about_a_point_in_the_margin_stays_finite() {
    let mut pane = Pane::new("abcd", Mode::Source, 120.0, 36.0);
    pane.settings.flow = paper(100.0, 16.0, 1, 1e-20);
    pane.update(Scroll::Keep);
    pane.settings.flow = paper(100.0, 16.0, 1, 1.0);
    let report = pane.update(Scroll::Around(point(60.0, 1.0)));
    assert_eq!(report.scroll.offset, point(0.0, 0.0));
    assert_eq!(pane.show().line(after(0)).unwrap().rect.y, 10.0);
}

#[test]
fn a_float_can_leave_the_viewport_horizontally_while_its_page_is_visible() {
    let mut pane = Pane::new(r"aaaa $\rule{2em}{3em}$", Mode::Live, 120.0, 220.0);
    pane.settings.flow = paper(200.0, 90.0, 1, 2.0);
    pane.selections = vec![caret(after(7))];
    pane.update(Scroll::Keep);
    let before = pane.show().float().unwrap();
    assert!(before.rect.x + before.rect.width < 180.0);
    pane.update(Scroll::By(Delta::new(180.0, 0.0).unwrap()));
    assert_eq!(pane.show().pages().count(), 1);
    assert!(pane.show().float().is_none());
    let mut ink = DisplayList::default();
    pane.show().paint(&mut ink);
    assert!(
        !ink.rectangles()
            .iter()
            .any(|r| r.color == pane.settings.palette.floating)
    );
}
