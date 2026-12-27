//! What a point leads to where no line is, and what a movement to a place there.

use proptest::prelude::*;

use super::{Pane, after, paper, point};
use crate::{
    Align, Delta, Flow, Length, Margins, Mode, Paper, Pos, Rect, Scroll, Size,
    tests::pane::{any_page, before, offset},
};

/// The nearest line can be in the row above, where the screen is not.
#[test]
fn a_hit_beside_the_last_sheet_looks_at_the_rows_above_too() {
    for is_pressed in [false, true] {
        let mut pane = Pane::new("a\nb\nc", Mode::Source, 60.0, 8.0);
        pane.settings.flow = paper(100.0, 16.0, 2, 1.0);
        pane.update(Scroll::Page(2));
        pane.is_down = is_pressed;
        pane.update(Scroll::By(Delta::new(190.0, 10.0).unwrap()));
        assert_eq!(pane.show().pages().count(), 0);
        // "c" is 100 away, and "b" 34.
        assert_eq!(pane.show().hit(point(20.0, 4.0)).at, before(3));
        // A point outside is where the edge of the screen is.
        assert_eq!(pane.show().hit(point(20.0, -4000.0)).at, before(3));
    }
}

/// The line above is found first. The one below is nearer to the lower edge of the
/// screen, and further from it than the screen is high.
#[test]
fn a_hit_between_two_rows_knows_the_line_on_either_side() {
    let [size, screen] = [20.0, 40.0].map(|height| Size::new(100.0, height).unwrap());
    let gap = Length::new(125.0).unwrap();
    let paper = Paper::new(size, Margins::default(), 1, gap, 1.0).unwrap();
    let mut pane = Pane::new("a\nb", Mode::Source, screen.width(), screen.height());
    pane.settings.flow = Flow::Pages(paper);
    pane.update(Scroll::Keep);
    pane.update(Scroll::By(Delta::new(0.0, 58.0).unwrap()));
    assert_eq!(pane.show().pages().count(), 0);
    // From the upper edge 38 and 87, from the lower one 78 and 47.
    for (y, at) in [(0.0, 0), (40.0, 2), (1e9, 2), (-1e9, 0)] {
        assert_eq!(pane.show().hit(point(0.0, y)).at, after(at), "{y}");
    }
}

/// Every line of a pane that shows all its sheets, with the text area of its sheet.
fn lines(pane: &Pane) -> Vec<(std::ops::Range<usize>, Rect)> {
    let show = pane.show();
    let pages: Vec<_> = show.pages().collect();
    let lines = show.lines().map(|line| {
        let is_on = |r: &Rect| {
            let (x, y) = (line.rect.x, line.rect.y + line.rect.height / 2.0);
            (r.x..=r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y)
        };
        let sheet = pages.iter().map(|page| page.rect).find(is_on).unwrap();
        let area = Rect {
            x: sheet.x + 10.0,
            width: sheet.width - 20.0,
            ..line.rect
        };
        (line.range, area)
    });
    lines.collect()
}

fn distance((x, y): (f32, f32), r: &Rect) -> f32 {
    let gap = |n: f32, a: f32, b: f32| n - n.clamp(a, b);
    gap(x, r.x, r.x + r.width).hypot(gap(y, r.y, r.y + r.height))
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 300,
        max_global_rejects: 1 << 16,
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x6a_0080),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Against all lines of a pane that is large enough for all sheets.
    #[test]
    fn a_hit_where_no_sheet_has_a_line_finds_the_nearest_one(
        count in 1..12usize,
        columns in 2..5u32,
        size in (4..30u8, 2..12u8),
        screen in (5..200u8, 2..80u8),
        to in (0.0..1.0f32, prop_oneof![Just(1.0), 0.0..1.0f32]),
        at in (0.0..1.0f32, 0.0..1.0f32),
        off in (-900.0..900.0f32, -900.0..900.0f32),
        is_pressed: bool,
    ) {
        let text: Vec<_> = (0..count).map(|i| "x".repeat(i % 3)).collect();
        let flow = paper(f32::from(size.0) * 5.0, f32::from(size.1) * 10.0, columns, 1.0);
        let open = |width, height| {
            let mut pane = Pane::new(&text.join("\n"), Mode::Source, width, height);
            pane.settings.flow = flow;
            pane.update(Scroll::Keep);
            pane.finish();
            pane.update(Scroll::Keep);
            pane
        };
        let all = open(2000.0, 4000.0);
        let mut pane = open(screen.0.into(), screen.1.into());
        pane.is_down = is_pressed;
        let content = pane.update(Scroll::Keep).scroll.content;
        let part = Delta::new(to.0 * content.width(), to.1 * content.height()).unwrap();
        pane.update(Scroll::By(part));
        // Where the first sheet would be on the screen, and where it is on the other.
        let own = {
            let scroll = pane.update(Scroll::Keep).scroll;
            let indent = (pane.size.width() - scroll.content.width()).max(0.0) / 2.0;
            (indent - scroll.offset.x(), -scroll.offset.y())
        };
        let first = all.show().page(0).unwrap().rect;
        let (dx, dy) = (first.x - own.0, first.y - own.1);
        let lines = lines(&all);
        let ranges: Vec<_> = pane.show().pages().map(|page| page.rect).collect();
        let has_line = ranges.iter().any(|r| lines.iter().any(|(_, line)| {
            let (x, y) = (line.x - dx, line.y - dy);
            (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y)
        }));
        prop_assume!(!has_line);
        let (x, y) = (at.0 * pane.size.width(), at.1 * pane.size.height());
        let hit = pane.show().hit(point(x, y)).at;
        let place = (x + dx, y + dy);
        let far = |r: &Rect| distance(place, r);
        let least = lines.iter().map(|(_, r)| far(r)).fold(f32::INFINITY, f32::min);
        let on = lines.iter().filter(|(range, _)| (range.start..=range.end).contains(&hit.offset));
        let own = on.map(|(_, r)| far(r)).fold(f32::INFINITY, f32::min);
        prop_assert!((own - least).abs() < 0.05, "{own} and {least}");
        // A point outside is where the edge of the screen is.
        let edge = point(
            off.0.clamp(0.0, pane.size.width()),
            off.1.clamp(0.0, pane.size.height()),
        );
        let show = pane.show();
        prop_assert_eq!(show.hit(point(off.0, off.1)).at, show.hit(edge).at);
    }

    /// Also from a place that shows nothing, such as the space between paragraphs.
    #[test]
    fn a_movement_to_a_place_brings_its_caret_on_screen(
        text in any_page(12),
        mode in prop_oneof![Just(Mode::Preview), Just(Mode::Live), Just(Mode::Source)],
        is_paged: bool,
        size in (40..160u16, 20..90u16),
        places in prop::collection::vec((0.0..1.0f64, any::<bool>()), 1..4),
        align in prop_oneof![
            Just(Align::Start), Just(Align::Center), Just(Align::End), Just(Align::Nearest),
        ],
    ) {
        let height = f32::from(size.1);
        let mut pane = Pane::new(&text, mode, 200.0, height);
        if is_paged {
            pane.settings.flow = paper(size.0.into(), 60.0, 2, 1.0);
        }
        pane.update(Scroll::Keep);
        for (part, is_after) in places {
            let offset = offset(&text, part);
            let at = if is_after { after(offset) } else { before(offset) };
            pane.update(Scroll::To { at, align });
            check_caret(&pane, at)?;
        }
    }
}

fn check_caret(pane: &Pane, at: Pos) -> Result<(), TestCaseError> {
    // A text that shows nothing has no caret.
    let Ok(caret) = pane.show().caret(at) else {
        return Ok(());
    };
    let line = pane.show().line(at).unwrap().rect;
    let (width, height) = (pane.size.width(), pane.size.height());
    let place = format!("{at:?} at {line:?}");
    prop_assert!((-0.01..=width).contains(&caret.rect.x), "{place}");
    let is_whole = line.y > -0.05 && line.y + line.height < height + 0.05;
    let is_cut = line.height >= height && line.y < height && line.y + line.height > 0.0;
    prop_assert!(is_whole || is_cut, "{place}");
    Ok(())
}

#[test]
fn a_movement_to_the_space_between_two_paragraphs_goes_where_the_caret_is() {
    let aligns = [Align::Start, Align::Center, Align::End, Align::Nearest];
    for (flow, height) in [(paper(100.0, 40.0, 1, 1.0), 20.0), (Flow::Scroll, 20.0)] {
        for align in aligns {
            for at in [after(2), before(2)] {
                let mut pane = Pane::new("a\n\nb", Mode::Preview, 120.0, height);
                pane.settings.flow = flow;
                pane.update(Scroll::Keep);
                pane.finish();
                pane.update(Scroll::To { at, align });
                check_caret(&pane, at).unwrap();
            }
        }
    }
}

/// A block on many sheets is not read whole for each of them. The screen is between two
/// rows of sheets and at their right end, so all the others are too far away.
#[test]
fn an_update_reads_each_line_near_the_screen_a_few_times() {
    for is_pressed in [false, true] {
        let columns = 400;
        let mut pane = Pane::new(&"x".repeat(3 * columns), Mode::Source, 60.0, 8.0);
        pane.settings.flow = paper(6.0, 16.0, columns as u32, 1.0);
        pane.update(Scroll::Keep);
        pane.finish();
        let size = pane.update(Scroll::Keep).scroll.content;
        // Each sheet has one line.
        assert_eq!(pane.show().page(0).unwrap().range, 0..1);
        pane.is_down = is_pressed;
        pane.update(Scroll::By(Delta::new(size.width(), 37.0).unwrap()));
        assert_eq!(pane.show().pages().count(), 0);
        let looks = |pane: &Pane| pane.view.sheets.as_ref().unwrap().looks.get();
        let before = looks(&pane);
        pane.update(Scroll::Keep);
        let read = looks(&pane) - before;
        assert!((columns..=8 * columns).contains(&read), "{read}");
    }
}
