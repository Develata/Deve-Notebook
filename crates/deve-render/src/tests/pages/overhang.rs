//! A smashed fraction keeps its ink while contributing no height or depth.

use super::{Pane, by, pixels};
use crate::{DisplayList, Flow, Length, Margins, Mode, Paper, Scroll, Size, Type};

const FORMULA: &str = r"$$x\smash{\frac{a}{b}}$$";
const ROW: usize = 48;
const WIDTH: usize = 260;
const STRIDE: usize = WIDTH * 4;

fn sheets(margin: usize, gap: usize) -> Flow {
    let size = Size::new(WIDTH as f32, (ROW + 2 * margin) as f32).unwrap();
    let top = Length::new(margin as f32).unwrap();
    let margins = Margins {
        top,
        bottom: top,
        ..Margins::default()
    };
    let gap = Length::new(gap as f32).unwrap();
    Flow::Pages(Paper::new(size, margins, 1, gap, 1.0).unwrap())
}

fn start(text: &str, height: usize, flow: Flow) -> Pane {
    let mut pane = Pane::new(text, Mode::Preview, WIDTH as f32, height as f32);
    pane.settings.metrics.text = Type::new("Text", 40.0, ROW as f32, 400).unwrap();
    pane.settings.metrics.gap = Length::new(40.0).unwrap();
    pane.settings.palette.paper = [255; 4];
    pane.settings.palette.text = [0, 0, 0, 255];
    pane.settings.flow = flow;
    pane.update(Scroll::Keep);
    pane
}

fn open(text: &str, height: usize, flow: Flow) -> Pane {
    let mut pane = start(text, height, flow);
    pane.finish();
    let mut state = pane.update(Scroll::Keep).scroll;
    // A table can anchor its first line below the top cell padding.
    if state.offset.y() != 0.0 {
        state = pane.update(by(-state.offset.y())).scroll;
    }
    assert!(state.exact);
    assert_eq!(state.offset.y(), 0.0);
    pane
}

fn screen(pane: &Pane) -> Vec<u8> {
    let mut list = DisplayList::default();
    pane.show().paint(&mut list);
    pixels(pane, &list)
}

// Check ink against the pale paper. Allow antialiasing at the clip edge.
fn matches_ink(expected: &[u8], actual: &[u8]) -> bool {
    assert_eq!(expected.len(), actual.len());
    assert!(expected.chunks_exact(4).any(|p| p[0] < 64 && p[3] == 255));
    expected
        .iter()
        .zip(actual)
        .all(|(a, b)| a.abs_diff(*b) <= 32)
}

#[test]
fn the_visible_part_of_a_fraction_survives_scrolling_its_row_out_of_view() {
    let glyphs = |pane: &Pane, dy: f32| {
        let mut list = DisplayList::default();
        pane.show().paint(&mut list);
        list.glyphs()
            .iter()
            .filter(|g| g.x > 60.0)
            .map(|g| (g.id, g.x, crate::block::units(g.y + dy)))
            .collect::<Vec<_>>()
    };
    const WINDOW: usize = 32;
    let mut mismatch = Vec::new();
    for (flow, text) in [
        (Flow::Scroll, format!("q\n\n{FORMULA}\n\nr")),
        (sheets(40, 0), FORMULA.to_owned()),
    ] {
        let large = open(&text, 320, flow);
        let line = large.show().lines().find(|l| l.text == "\u{fffc}").unwrap();
        assert_eq!(line.rect.height, ROW as f32);
        let top = line.rect.y as usize;
        let bottom = top + ROW;
        let full = screen(&large);
        let reference = glyphs(&large, 0.0);
        assert!(reference.len() >= 3);
        let mut small = open(&text, WINDOW, flow);
        let mut previous = 0.0;
        // At either end, first leave one pixel of the row, then none.
        for y in [top + 1 - WINDOW, top - WINDOW, bottom - 1, bottom] {
            previous = small.update(by(y as f32 - previous)).scroll.offset.y();
            assert_eq!(previous, y as f32);
            assert_eq!(glyphs(&small, previous), reference);
            if !matches_ink(&full[y * STRIDE..(y + WINDOW) * STRIDE], &screen(&small)) {
                mismatch.push((flow, y));
            }
        }
    }
    assert!(mismatch.is_empty(), "wrong viewport crops: {mismatch:?}");
}

const TALL: &str = r"$$\def\tall{\smash{\rule[-3em]{0.5em}{7em}}}x\tall$$";

#[test]
fn measured_ink_reaches_beyond_the_prefetch_window_in_both_directions() {
    const WINDOW: usize = 32;
    let text = format!("q\n\n{TALL}\n\nr");
    let large = open(&text, 320, Flow::Scroll);
    let line = large.show().lines().find(|l| l.text == "\u{fffc}").unwrap();
    let top = line.rect.y as usize;
    let bottom = top + ROW;
    assert_eq!(line.rect.height, ROW as f32);
    assert!(top > 2 * WINDOW);
    let full = screen(&large);
    let mut small = open(&text, WINDOW, Flow::Scroll);
    let mut previous = 0.0;
    let mut missing = Vec::new();
    for y in [0, top, bottom + WINDOW + 2, 0] {
        previous = small.update(by(y as f32 - previous)).scroll.offset.y();
        assert_eq!(previous, y as f32);
        let expected = &full[y * STRIDE..(y + WINDOW) * STRIDE];
        let through_rule = expected
            .chunks_exact(STRIDE)
            .filter(|row| {
                row[80 * 4..180 * 4]
                    .chunks_exact(4)
                    .any(|p| p[0] < 16 && p[3] == 255)
            })
            .count();
        assert_eq!(through_rule, WINDOW, "control, y={y}");
        if !matches_ink(expected, &screen(&small)) {
            missing.push(y);
        }
    }
    assert!(missing.is_empty(), "missing overhang at {missing:?}");
}

fn tall_rules(pane: &Pane) -> Vec<f32> {
    let mut display = DisplayList::default();
    pane.show().paint(&mut display);
    display
        .rectangles()
        .iter()
        .filter(|r| r.rect.height > 120.0 && (8.0..=24.0).contains(&r.rect.width))
        .map(|r| r.rect.y)
        .collect()
}

#[test]
fn advance_and_a_press_cannot_repaint_the_previous_frame() {
    let text = format!("q\n\n{TALL}\n\nr");
    let mut pane = start(&text, 32, Flow::Scroll);
    assert!(tall_rules(&pane).is_empty());
    let first = screen(&pane);
    pane.finish();
    assert!(first == screen(&pane));
    pane.is_down = true;
    pane.update(Scroll::Keep);
    assert!(first == screen(&pane));
    let logical = pane.view.held();
    assert!(logical > 0);
    pane.is_down = false;
    let report = pane.update(Scroll::Keep);
    assert!(report.scroll.exact);
    assert_eq!(tall_rules(&pane).len(), 1);
    assert!(first != screen(&pane));

    // Painting is not preparation of an off-screen caret.
    let owner = pane.view.block_at(text.find("smash").unwrap());
    assert!(pane.view.laid(owner).is_none());
    assert_eq!(pane.view.held(), logical + 1);
    let work = pane.view.work();
    let idle = pane.update(Scroll::Keep);
    assert_eq!(idle.stamp, report.stamp);
    assert_eq!(pane.view.work(), work);
    assert_eq!(tall_rules(&pane).len(), 1);
    pane.view.follow(&pane.doc).unwrap();
    assert_eq!(pane.view.held(), 0);
    pane.update(Scroll::Keep);
    assert_eq!(tall_rules(&pane).len(), 1);
}

#[test]
fn correcting_an_intervening_estimate_cannot_move_ink_during_a_press() {
    let text = "q\n\n$$\\rule{1em}{90em}$$\n\n$$x\\smash{\\rule{0.5em}{40em}}$$\n\nr";
    let mut pane = start(text, 32, Flow::Scroll);
    let at = text.find("smash").unwrap();
    let Err(crate::QueryError::NotLaidOut(need)) = pane.show().caret(super::after(at)) else {
        panic!("the distant formula should not be laid out yet");
    };
    pane.view
        .prepare(&pane.doc, &mut pane.res.borrow_mut(), &need)
        .unwrap();
    assert!(tall_rules(&pane).is_empty());
    let report = pane.update(Scroll::Keep);
    assert!(!report.scroll.exact);
    let initial = tall_rules(&pane);
    assert_eq!(initial.len(), 1);
    let full = screen(&pane);
    pane.is_down = true;
    pane.update(Scroll::Keep);
    pane.finish();
    assert!(screen(&pane) == full);
    pane.update(Scroll::Keep);
    assert_eq!(tall_rules(&pane), initial);
    assert!(screen(&pane) == full);
    for delta in [1.0 / 256.0, -1.0] {
        assert_eq!(pane.update(by(delta)).scroll.offset.y(), 0.0);
        assert_eq!(tall_rules(&pane), initial);
    }
    let amount = pane.update(by(1.0)).scroll.offset.y();
    assert_eq!(amount, 1.0);
    assert_eq!(tall_rules(&pane), vec![initial[0] - amount]);
    pane.update(by(-1.0));
    assert_eq!(tall_rules(&pane), initial);
    for delta in [32.0, 70.0, initial[0] + 40.0 * 40.0 - 3.0] {
        assert_eq!(pane.update(by(delta)).scroll.offset.y(), delta);
        assert_eq!(tall_rules(&pane), vec![initial[0] - delta]);
        assert_eq!(pane.update(by(-delta)).scroll.offset.y(), 0.0);
        assert_eq!(tall_rules(&pane), initial);
    }
    pane.is_down = false;
    pane.update(Scroll::Keep);
    pane.finish();
    assert!(pane.update(Scroll::Keep).scroll.exact);
    assert!(tall_rules(&pane).is_empty());
}

#[test]
fn dragging_past_host_colour_glyphs_does_not_hold_the_document() {
    use crate::tests::font::{self, Made};
    use crate::{Limits, Resources};

    // A face with colour tables but no outline for our host character.
    let mut fonts = font::fonts();
    let colour = Made {
        has_colours: true,
        ..Made::new("Colour", [('漢', 1000)])
    };
    fonts.push(colour.font());
    let text = "$$x\\smash{\\text{漢}}$$\n\n".repeat(48);
    let mut pane = Pane::new(&text, Mode::Preview, 260.0, 96.0);
    *pane.res.borrow_mut() = Resources::new(
        fonts,
        Limits {
            formulas: 1 << 20,
            glyphs: 1 << 20,
        },
    )
    .unwrap();
    pane.update(Scroll::Keep);
    pane.finish();
    assert!(pane.update(Scroll::Keep).scroll.exact);
    let first = pane.view.block_at(text.find("smash").unwrap());
    let laid = pane.view.laid(first).unwrap();
    assert!(laid.overhangs.iter().any(|o| o.uncertain));
    let walk = |pane: &mut Pane, step: f32| {
        for _ in 0..64 {
            pane.update(by(step));
            // No known strokes project outside the laid-out margin.
            let logical = (0..pane.view.slots().len())
                .filter(|&i| pane.view.laid(i).is_some())
                .count();
            assert_eq!(pane.view.held(), logical);
        }
    };
    pane.is_down = true;
    pane.update(Scroll::Keep);
    walk(&mut pane, 32.0);
    assert!(pane.view.laid(first).is_none());
    walk(&mut pane, -32.0);
    assert!(pane.view.laid(first).is_some());
}

#[test]
fn scrolling_during_a_press_exposes_known_ink_in_the_new_strip() {
    let text = "q\n\n$$x\\smash{\\rule[1.7em]{0.5em}{0.5em}}$$\n\nr";
    let positions = |pane: &Pane| {
        let mut list = DisplayList::default();
        pane.show().paint(&mut list);
        list.rectangles()
            .iter()
            .filter(|r| r.rect.width == 20.0 && r.rect.height == 20.0)
            .map(|r| r.rect.y)
            .collect::<Vec<_>>()
    };
    let large = open(text, 320, Flow::Scroll);
    let y = positions(&large)[0];
    let height = y.floor() as usize - 2;
    assert!((10..40).contains(&height), "{height}");
    let mut small = open(text, height, Flow::Scroll);
    assert!(positions(&small).is_empty());
    small.is_down = true;
    small.update(Scroll::Keep);
    assert_eq!(small.update(by(6.0)).scroll.offset.y(), 6.0);
    assert_eq!(positions(&small), vec![y - 6.0]);
    assert!(matches_ink(
        &screen(&large)[6 * STRIDE..(6 + height) * STRIDE],
        &screen(&small)
    ));
}

#[test]
fn releasing_a_held_position_invalidates_the_stamp_even_for_the_same_owner() {
    let text = "q\n\n$$\\rule{1em}{5em}$$\n\n$$x\\smash{\\rule{0.5em}{40em}}$$\n\nr";
    let mut pane = start(text, 32, Flow::Scroll);
    let at = text.find("smash").unwrap();
    let Err(crate::QueryError::NotLaidOut(need)) = pane.show().caret(super::after(at)) else {
        panic!("expected a distant owner");
    };
    pane.view
        .prepare(&pane.doc, &mut pane.res.borrow_mut(), &need)
        .unwrap();
    pane.update(Scroll::Keep);
    pane.is_down = true;
    pane.update(Scroll::Keep);
    pane.finish();
    let held = pane.update(Scroll::Keep);
    let first = tall_rules(&pane);
    pane.is_down = false;
    let released = pane.update(Scroll::Keep);
    let last = tall_rules(&pane);
    assert_eq!((first.len(), last.len()), (1, 1));
    assert_ne!(first, last);
    assert_ne!(held.stamp, released.stamp);
    assert!(matches!(
        pane.view.layout(&pane.doc, &held.stamp),
        Err(crate::Stale::Generation { .. })
    ));
}

#[test]
fn spilled_rules_survive_paths_but_not_a_change_of_source_with_equal_height() {
    let mixed = r"$$x\smash{\mathbb{1}\rule[-3em]{0.5em}{7em}}$$";
    let text = format!("q\n\n{mixed}\n\nr");
    let mut pane = open(&text, 32, Flow::Scroll);
    let old = tall_rules(&pane);
    assert_eq!(old.len(), 1);
    let at = text.find(mixed).unwrap();
    pane.edit(at..at + mixed.len(), "$$x$$");
    pane.update(Scroll::Keep);
    pane.finish();
    pane.update(Scroll::Keep);
    assert!(tall_rules(&pane).is_empty());
    pane.edit(at..at + 5, mixed);
    pane.update(Scroll::Keep);
    pane.finish();
    pane.update(Scroll::Keep);
    assert_eq!(tall_rules(&pane), old);
    pane.settings.mode = Mode::Source;
    pane.update(Scroll::Keep);
    assert!(tall_rules(&pane).is_empty());
}

#[test]
fn an_inline_rule_is_painted_once_in_text_and_in_a_table_with_wrapping() {
    let inline = r"$x\smash{\rule[-3em]{0.5em}{7em}}$";
    let table = format!("|a|b|\n|-|-|\n|c c c c c c|{inline}|\n|e|f|");
    for text in [format!("q\n\nc {inline}\n\nr"), table] {
        let large = open(&text, 900, Flow::Scroll);
        let full = screen(&large);
        let line = large
            .show()
            .lines()
            .find(|l| l.text.contains('\u{fffc}'))
            .unwrap();
        let top = line.rect.y as usize;
        let bottom = top + line.rect.height as usize;
        let reference = tall_rules(&large);
        assert_eq!(reference.len(), 1);
        let mut small = open(&text, 32, Flow::Scroll);
        let mut old = 0.0;
        for y in [top - 32, top - 31, bottom - 1, bottom] {
            old = small.update(by(y as f32 - old)).scroll.offset.y();
            assert_eq!(old, y as f32);
            assert_eq!(
                tall_rules(&small),
                vec![reference[0] - y as f32],
                "{text} at {y}"
            );
            assert!(
                matches_ink(&full[y * STRIDE..(y + 32) * STRIDE], &screen(&small)),
                "{text} at {y}"
            );
        }
    }
}

#[test]
fn each_sheet_paints_only_the_rules_of_its_own_table_bands() {
    let f = r"$x\smash{\rule[-3em]{0.5em}{7em}}$";
    let text = format!("|a|b|\n|-|-|\n|c c c c c c {f}|{f}|\n|e|f|\n|{f}|g|");
    let mut pane = open(&text, 1800, sheets(160, 12));
    let count = pane.update(Scroll::Keep).scroll.pages.unwrap().count;
    let mut counts = Vec::new();
    let mut list = DisplayList::default();
    for page in 0..count {
        pane.show().paint_page(page, &mut list).unwrap();
        // Printing a tall table band scales both dimensions together.
        let n = list
            .rectangles()
            .iter()
            .filter(|r| r.rect.width > 1.0 && (r.rect.height / r.rect.width - 14.0).abs() < 1e-4)
            .count();
        counts.push(n);
    }
    assert_eq!(counts, [0, 2, 0, 1]);
}

#[test]
fn live_companion_ink_can_cross_the_window_while_its_panel_is_outside() {
    let text = format!("q\n\n{TALL}\n\nr\n\ns");
    let live = |height| {
        let mut pane = start(&text, height, Flow::Scroll);
        pane.settings.mode = Mode::Live;
        pane.selections = vec![super::caret(super::after(text.find("smash").unwrap()))];
        pane.update(Scroll::Keep);
        pane.finish();
        pane.update(Scroll::Keep);
        pane
    };
    let large = live(1550);
    let panel = large.show().companion().unwrap().rect;
    assert_eq!(panel.height, ROW as f32);
    let nominal = tall_rules(&large);
    assert_eq!(nominal.len(), 1);
    let mut pane = live(32);
    let mut y = pane.update(Scroll::Keep).scroll.offset.y();
    let mut missing = Vec::new();
    for offset in [
        panel.y - 32.0,
        panel.y + panel.height,
        panel.y + panel.height + 40.0,
    ] {
        y = pane.update(by(offset - y)).scroll.offset.y();
        assert_eq!(y, offset);
        assert!(pane.show().companion().is_none());
        if tall_rules(&pane) != [nominal[0] - offset] {
            missing.push(offset);
        }
    }
    assert!(missing.is_empty(), "missing companion at {missing:?}");
}

#[test]
fn half_open_spans_exclude_empty_windows_and_touching_edges() {
    let ink = crate::block::Spill::union(vec![0..8, 3..9, 12..12, 14..21]);
    assert!(!ink.overlaps(11..13));
    assert!(ink.overlaps(8..9));
    for gap in [-1..0, 3..3, 9..14, 21..27] {
        assert!(!ink.overlaps(gap.clone()), "{gap:?}");
    }
}

#[test]
fn two_translucent_rules_are_submitted_once_in_document_order() {
    let text =
        "$$x\\smash{\\rule[-5em]{0.25em}{10em}}$$\n\nq\n\n$$x\\smash{\\rule[-6em]{0.45em}{12em}}$$";
    let painted = |height, dy| {
        let mut pane = open(text, height, Flow::Scroll);
        pane.settings.palette.text = [100, 20, 140, 117];
        pane.update(Scroll::Keep);
        pane.finish();
        pane.update(Scroll::Keep);
        assert_eq!(pane.update(by(dy)).scroll.offset.y(), dy);
        let mut list = DisplayList::default();
        pane.show().paint(&mut list);
        let marks = list
            .order(crate::Layer::Content)
            .iter()
            .filter_map(|draw| {
                let &crate::Draw::Rectangle(index) = draw else {
                    return None;
                };
                let item = list.rectangles()[index];
                (item.rect.height > 300.0).then_some((
                    item.rect.width,
                    item.rect.y + dy,
                    item.color,
                ))
            })
            .collect::<Vec<_>>();
        (marks, pixels(&pane, &list))
    };
    let (expected, full) = painted(400, 0.0);
    assert_eq!(expected.len(), 2);
    assert!(expected[0].0 < expected[1].0);
    assert!(expected.iter().all(|m| m.2[3] == 117));
    let (actual, cropped) = painted(32, 88.0);
    assert_eq!(actual, expected);
    for y in 0..32 {
        let central = |row| row * STRIDE + 80 * 4..row * STRIDE + 180 * 4;
        assert_eq!(cropped[central(y)], full[central(88 + y)]);
    }
}

#[test]
fn a_distant_blank_between_two_ink_islands_does_not_rebuild_a_block() {
    let gap = r"$$x\smash{\rule[16em]{0.5em}{4em}}$$";
    let text = format!("q\n\n{gap}\n\nr");
    let mut pane = start(&text, 32, Flow::Scroll);
    pane.finish();
    let work = pane.view.work();
    assert!(pane.update(Scroll::Keep).scroll.exact);
    assert_eq!(pane.view.work(), work);
    assert!(tall_rules(&pane).is_empty());
}

/// The host can switch modes while the button stays down. A press begun
/// in Source holds no equation numbers. Let normal read-ahead resolve a
/// forward reference on a later frame without edits, resize or scrolling.
fn press_from_source(text: &str, height: f32) -> Pane {
    let mut pane = Pane::new(text, Mode::Source, WIDTH as f32, height);
    pane.settings.metrics.text = Type::new("Text", 40.0, ROW as f32, 400).unwrap();
    pane.settings.metrics.gap = Length::new(40.0).unwrap();
    pane.update(Scroll::Keep);
    pane.is_down = true;
    pane.settings.mode = Mode::Preview;
    pane
}

fn held_at(offset: usize) -> Scroll {
    Scroll::To {
        at: super::after(offset),
        align: crate::Align::Start,
    }
}

#[test]
fn a_newly_visible_owner_is_painted_once_after_a_delayed_reference() {
    let mut text = "q\n\n$$\\rule{1em}{5em}\\ref{wide}$$\n\n\
                    $$x\\smash{\\rule{0.5em}{40em}}$$\n\n"
        .to_owned();
    text.push_str(&"$$x\\tag{T}$$\n\n".repeat(64));
    text.push_str("$$z\\tag{12345678901234567890123456789012345678901234567890}\\label{wide}$$");
    let mut pane = press_from_source(&text, 224.0);
    let owner = pane.view.block_at(text.find("smash").unwrap());
    let first = pane.update(held_at(0));
    assert_eq!(first.unread, 1);
    assert_eq!(first.scroll.offset.y(), 0.0);
    let top = |p: &Pane| crate::block::length(p.view.heights().before(owner).height);
    assert!(top(&pane) >= 224.0);
    assert_eq!(tall_rules(&pane).len(), 1);

    // Fitting the wide reference shrinks the measured display before
    // the owner. Its old extra and current visible row must be disjoint.
    let next = pane.update(Scroll::Keep);
    assert_eq!(next.unread, 0);
    assert_eq!(next.scroll.offset.y(), 0.0);
    assert!(top(&pane) < 224.0);
    let held = tall_rules(&pane);
    pane.is_down = false;
    pane.update(Scroll::Keep);
    let ordinary = tall_rules(&pane);
    assert_eq!(ordinary.len(), 1);
    assert_eq!(held, ordinary);
}

#[test]
fn a_distant_ink_owner_can_lose_its_measurement_while_pressed() {
    let mut text = "q\n\n$$x\\ref{k}\\smash{\\rule{0.5em}{40em}}$$\n\n".to_owned();
    text.push_str(&"$$x\\tag{T}$$\n\n".repeat(128));
    text.push_str("$$z\\tag{K}\\label{k}$$");
    let mut pane = press_from_source(&text, 32.0);
    let at = text.find("smash").unwrap();
    assert_eq!(pane.update(held_at(at)).unread, 65);
    let above = pane.update(held_at(0));
    assert_eq!(above.unread, 1);
    assert_eq!(above.scroll.offset.y(), 0.0);
    assert_eq!(tall_rules(&pane).len(), 1);
    let owner = pane.view.block_at(at);
    assert!(pane.view.laid(owner).is_none());

    // The label changes this remote block's own basis. Taking a stale
    // hit must not force a guessed block through the measured-only path.
    let changed = pane.update(Scroll::Keep);
    assert_eq!(changed.unread, 0);
    assert_eq!(changed.scroll.offset.y(), 0.0);
    assert_eq!(pane.view.heights().get(owner).guesses, 1);
    assert!(tall_rules(&pane).is_empty());
    pane.is_down = false;
    pane.finish();
    pane.update(Scroll::Keep);
    assert_eq!(tall_rules(&pane).len(), 1);
}

#[test]
fn a_jump_to_the_corrected_owner_matches_a_one_pixel_round_trip() {
    let text = "q\n\n$$\\rule{1em}{90em}$$\n\n$$x\\smash{\\rule{0.5em}{40em}}$$\n\nr";
    let mut pane = start(text, 32, Flow::Scroll);
    let at = text.find("smash").unwrap();
    let Err(crate::QueryError::NotLaidOut(need)) = pane.show().caret(super::after(at)) else {
        panic!("the distant owner should need preparation");
    };
    pane.view
        .prepare(&pane.doc, &mut pane.res.borrow_mut(), &need)
        .unwrap();
    pane.update(Scroll::Keep);
    pane.is_down = true;
    pane.update(Scroll::Keep);
    pane.finish();
    let held = pane.update(Scroll::Keep);
    assert!(held.scroll.exact);
    assert_eq!(held.scroll.offset.y(), 0.0);
    assert_eq!(tall_rules(&pane).len(), 1);

    // The old projection no longer intersects this new window. The
    // current owner is just outside, then one pixel inside, then outside.
    let owner = pane.view.block_at(at);
    let y = crate::block::length(pane.view.heights().before(owner).height) - 32.0;
    assert!(y > 2_000.0);
    assert_eq!(pane.update(by(y)).scroll.offset.y(), y);
    let direct = tall_rules(&pane);
    assert_eq!(pane.update(by(1.0)).scroll.offset.y(), y + 1.0);
    let inside = tall_rules(&pane);
    assert_eq!(inside.len(), 1);
    assert_eq!(pane.update(by(-1.0)).scroll.offset.y(), y);
    let back = tall_rules(&pane);
    assert_eq!(back, vec![inside[0] + 1.0]);
    assert_eq!(direct, back);
}
