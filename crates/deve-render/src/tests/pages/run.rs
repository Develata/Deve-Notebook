//! The sheets that are held, against the lines of a text that is all laid out.

use std::{collections::HashMap, ops::Range};

use proptest::{prelude::*, sample::Index};

use super::{Pane, after, by, caret, paper, point};
use crate::{
    Align, Delta, Flow, Mode, Rect, Scroll, Size, block::Units, pages::Extent,
    source::tests::runner,
};

/// What the host does while the pointer is down.
#[derive(Clone, Debug)]
enum Act {
    Keep,
    /// So many screens to the right and down, less than two.
    By(f32, f32),
    /// Lays out so many blocks ahead.
    Ahead(usize),
    To(Index),
    Page(u32),
    Size(f32, f32),
    /// The columns and the zoom.
    Paper(u32, f32),
    /// Somebody else writes so many words.
    Edit(Index, usize),
}

fn act() -> impl Strategy<Value = Act> {
    prop_oneof![
        2 => Just(Act::Keep),
        12 => (-1.0..1.0_f32, -1.5..1.5_f32).prop_map(|(x, y)| Act::By(x, y)),
        3 => (1..12_usize).prop_map(Act::Ahead),
        1 => any::<Index>().prop_map(Act::To),
        1 => (0..40_u32).prop_map(Act::Page),
        1 => (40.0..400.0_f32, 10.0..250.0_f32).prop_map(|(w, h)| Act::Size(w, h)),
        1 => (1..5_u32, zooms()).prop_map(|(columns, zoom)| Act::Paper(columns, zoom)),
        1 => (any::<Index>(), 1..30_usize).prop_map(|(at, words)| Act::Edit(at, words)),
    ]
}

fn zooms() -> impl Strategy<Value = f32> {
    prop::sample::select(vec![0.5, 1.0, 1.75])
}

/// Blocks whose heights are known only when they are laid out, the most of them.
fn texts() -> impl Strategy<Value = String> {
    let block = (0..10_u32, 1..40_usize);
    prop::collection::vec(block, 1..40).prop_map(|blocks| {
        let one = |(i, (kind, n)): (usize, &(u32, usize))| match kind {
            0 => format!("# title {i}"),
            1 => format!("```\n{}```", "code\n".repeat(1 + n % 7)),
            2 => format!("[x{i}]({})", "t".repeat(n * 9)),
            3 => "- item\n".repeat(1 + n % 4) + "- last",
            4 => "| a | b |\n|---|---|".to_owned() + &"\n| c | d |".repeat(n % 5),
            5 => format!("$$\\rule{{1em}}{{{}em}}$$", 1 + n % 16),
            _ => (0..*n).map(|j| format!("w{i}x{j} ")).collect(),
        };
        let blocks: Vec<_> = blocks.iter().enumerate().map(one).collect();
        blocks.join("\n\n")
    })
}

/// A text, how it is shown, and what happens before and after the press.
#[derive(Clone, Debug)]
struct Case {
    text: String,
    mode: Mode,
    /// The text area.
    area: (f32, f32),
    columns: u32,
    zoom: f32,
    size: (f32, f32),
    start: Index,
    /// There is one at the start of the text.
    has_caret: bool,
    /// How many blocks are laid out ahead of the press.
    ahead: usize,
    acts: Vec<Act>,
}

fn cases() -> impl Strategy<Value = Case> {
    let modes = prop::sample::select(vec![Mode::Preview, Mode::Live, Mode::Source]);
    let sheet = (60.0..160.0_f32, 24.0..140.0_f32);
    let place = (
        any::<Index>(),
        any::<bool>(),
        prop::sample::select(vec![0, 0, 5, 20, 60]),
    );
    let view = (sheet, 1..5_u32, zooms(), (40.0..400.0_f32, 10.0..250.0_f32));
    let acts = prop::collection::vec(act(), 1..24);
    (texts(), modes, view, place, acts).prop_map(|(text, mode, view, place, acts)| {
        let (area, columns, zoom, size) = view;
        let (start, has_caret, ahead) = place;
        Case {
            text,
            mode,
            area,
            columns,
            zoom,
            size,
            start,
            has_caret,
            ahead,
            acts,
        }
    })
}

impl Case {
    fn flow(&self, columns: u32, zoom: f32) -> Flow {
        paper(self.area.0, self.area.1, columns, zoom)
    }

    /// A pane before the press.
    fn pane(&self) -> Pane {
        let mut pane = Pane::new(&self.text, self.mode, self.size.0, self.size.1);
        pane.settings.flow = self.flow(self.columns, self.zoom);
        pane.selections = [caret(after(0))][usize::from(!self.has_caret)..].to_vec();
        pane.update(Scroll::Keep);
        advance(&mut pane, self.ahead);
        pane.update(to(&pane, self.start));
        pane
    }
}

/// A view that never saw a pointer, and has all laid out.
fn new(pane: &Pane) -> Pane {
    let mut new = Pane::with(&pane.res, pane.doc.text(), pane.settings.mode, 0.0, 0.0);
    new.settings = pane.settings.clone();
    new.size = pane.size;
    new.selections = pane.selections.clone();
    new.update(Scroll::Keep);
    new.finish();
    new.update(Scroll::Keep);
    new
}

fn to(pane: &Pane, place: Index) -> Scroll {
    Scroll::To {
        at: after(place.index(pane.doc.text().len() + 1)),
        align: Align::Start,
    }
}

fn advance(pane: &mut Pane, blocks: usize) {
    let res = &mut pane.res.borrow_mut();
    pane.view.advance(&pane.doc, res, blocks).unwrap();
}

/// The lines of all blocks, and the height of each block without one.
struct Truth {
    rows: Vec<Vec<Range<Units>>>,
    gaps: Vec<Units>,
    room: Units,
}

impl Truth {
    /// **Pre:** all is laid out.
    fn of(pane: &Pane) -> Self {
        let sheets = pane.view.sheets.as_ref().unwrap();
        let heights = pane.view.heights();
        let blocks = 0..pane.view.slots().len();
        let height = |i| {
            assert_eq!(heights.get(i).guesses, 0);
            heights.get(i).height
        };
        let rows = blocks.map(|i| sheets.breaks.rows(i, height(i)));
        let rows: Vec<_> = rows.collect();
        let gap = |(i, rows): (usize, &Vec<_>)| if rows.is_empty() { height(i) } else { 0 };
        Self {
            gaps: rows.iter().enumerate().map(gap).collect(),
            rows,
            room: sheets.paper.height(),
        }
    }

    /// The held sheets have the text from one place to another: each line once and
    /// whole, inside of its sheet, and below the one before it. No sheet could have
    /// the line before it and the one behind it, but for the first of the text.
    fn check(&self, pane: &Pane) {
        let sheets = pane.view.sheets.as_ref().unwrap();
        let run = sheets.run().expect("there is a screen");
        let all = self.rows.iter().enumerate();
        let all: Vec<_> = all
            .flat_map(|(i, rows)| rows.iter().map(move |row| (i, row.clone())))
            .collect();
        let extents = run.extents();
        assert_eq!(extents.len(), run.numbers().len());
        let Some((block, lines, _)) = extents[0].first() else {
            return assert!(all.is_empty());
        };
        let first = all
            .iter()
            .position(|(i, row)| (i, row.start) == (block, lines.start));
        let first = first.expect("a sheet begins with a line");
        assert_eq!(run.ends()[0], first == 0);
        let mut next = first;
        // The lines of each sheet, and how much of it is used.
        let mut used = Vec::new();
        for parts in &extents {
            let (from, mut bottom) = (next, 0);
            assert!(!parts.is_empty());
            for (block, lines, place) in parts {
                assert_eq!((*block, lines.start), (all[next].0, all[next].1.start));
                let own = all[next..]
                    .iter()
                    .take_while(|(i, row)| i == block && row.end <= lines.end);
                next += own.count();
                assert_eq!(all[next - 1].1.end, lines.end);
                assert!(place.start >= bottom && place.end > place.start);
                bottom = place.end;
            }
            // What is made smaller is rounded.
            assert!(bottom <= self.room + 1, "{bottom} of {}", self.room);
            used.push((from..next, bottom));
        }
        let lower = run.lower().map(|start| (start.block, start.y));
        assert_eq!(lower, all.get(next).map(|(i, row)| (*i, row.start)));
        let height = |i: usize| all[i].1.end - all[i].1.start;
        let space = |i: usize| self.gaps[all[i].0..all[i + 1].0].iter().sum::<Units>();
        for (Range { start, end }, used) in used {
            let is_full = |gap: Units, line: usize| used + gap + height(line) > self.room;
            let is_full_above = start == 0 || is_full(space(start - 1), start - 1);
            let is_full_below = end == all.len() || is_full(space(end - 1), end);
            assert!(is_full_above || is_full_below, "lines {start} to {end}");
        }
    }
}

type Places = HashMap<usize, Rect>;

/// The lines on screen, each by the start of its source.
fn lines(pane: &Pane) -> Places {
    let lines = pane.show().lines();
    lines.map(|line| (line.range.start, line.rect)).collect()
}

/// What moved, if all that was there did so together.
fn moved(old: &Places, new: &Places) -> Option<(f32, f32)> {
    let both = old.iter().filter_map(|(at, was)| Some((was, new.get(at)?)));
    let mut by = None;
    for (was, now) in both {
        let own = (was.x - now.x, was.y - now.y);
        let (x, y) = *by.get_or_insert(own);
        assert!(
            (own.0 - x).abs() < 0.05 && (own.1 - y).abs() < 0.05,
            "{own:?} and {:?}",
            (x, y)
        );
    }
    by
}

/// What can be asked, in words.
fn answers(pane: &Pane) -> Vec<String> {
    let show = pane.show();
    let count = pane.view.sheets.as_ref().unwrap().count();
    let pages = (0..count + 2).map(|n| format!("{:?}", show.page(n)));
    let lines = show.lines().map(|l| format!("{} {:?}", l.text, l.rect));
    let len = pane.doc.text().len();
    let places = (0..=len).step_by(1 + len / 40);
    let places = places.filter(|at| pane.doc.text().is_char_boundary(*at));
    let carets = places.map(|at| format!("{at} {:?}", show.caret(after(at))));
    let points = [(1.0, 1.0), (30.0, 5.0), (39.0, 9.0)];
    let hits = points.map(|(x, y)| format!("{:?}", show.hit(point(x, y)).at));
    pages.chain(lines).chain(carets).chain(hits).collect()
}

/// The held sheets by what is on them, the column of the first one, and how many
/// sheets a row has.
#[derive(Clone)]
struct Held {
    sheets: Vec<Vec<Extent>>,
    column: u32,
    columns: u32,
}

impl Held {
    fn of(pane: &Pane) -> Self {
        let sheets = pane.view.sheets.as_ref().unwrap();
        let run = sheets.run().unwrap();
        let columns = sheets.paper.columns();
        let place = u64::from(run.numbers().start) + u64::from(run.lead);
        Self {
            sheets: run.extents(),
            column: (place % u64::from(columns)) as u32,
            columns,
        }
    }

    /// All sheets of before are there, one behind the other, and in their columns.
    fn goes_on(&self, before: &Self, has_columns: bool) {
        let mut parts = self.sheets.windows(before.sheets.len());
        let at = parts.position(|part| part == before.sheets);
        let at = at.expect("the sheets stay") as u32;
        if has_columns {
            assert_eq!((self.column + at) % self.columns, before.column);
        }
    }
}

/// The sheets of a view, if all is laid out: what is on each, and where it is.
fn pages(pane: &mut Pane) -> Vec<(Range<usize>, Rect)> {
    pane.finish();
    let report = pane.update(Scroll::Page(0));
    let pages = report.scroll.pages.unwrap();
    assert!(pages.exact);
    let show = pane.show();
    let pages = (0..pages.count).map(|n| show.page(n).unwrap());
    pages.map(|page| (page.range, page.rect)).collect()
}

/// Holds a view and does what the case says. `check` sees the pane after each act.
fn hold(case: &Case, mut check: impl FnMut(&Act, &Pane)) -> Pane {
    let mut pane = case.pane();
    pane.is_down = true;
    pane.update(Scroll::Keep);
    check(&Act::Keep, &pane);
    for one in &case.acts {
        let scroll = match one {
            Act::Keep => Scroll::Keep,
            Act::By(x, y) => {
                let (x, y) = (x * pane.size.width(), y * pane.size.height());
                Scroll::By(Delta::new(x, y).unwrap())
            }
            Act::Ahead(blocks) => {
                advance(&mut pane, *blocks);
                Scroll::Keep
            }
            Act::To(place) => to(&pane, *place),
            Act::Page(page) => Scroll::Page(*page),
            Act::Size(width, height) => {
                pane.size = Size::new(*width, *height).unwrap();
                Scroll::Keep
            }
            Act::Paper(columns, zoom) => {
                pane.settings.flow = case.flow(*columns, *zoom);
                Scroll::Keep
            }
            // The preview of what the caret is in would be the one of before.
            Act::Edit(..) if case.has_caret => Scroll::Keep,
            Act::Edit(at, words) => {
                let at = at.index(pane.doc.text().len() + 1);
                pane.edit(at..at, &"new ".repeat(*words));
                Scroll::Keep
            }
        };
        pane.update(scroll);
        pane.view.assert_sound();
        check(one, &pane);
    }
    pane
}

/// Runs a property for some cases, and for many at acceptance.
macro_rules! each {
    ($name:ident, $heavy:ident, $seed:literal, $property:ident) => {
        #[test]
        fn $name() {
            let run = runner($seed, 200).run(&cases(), |case| {
                $property(&case);
                Ok(())
            });
            run.unwrap();
        }

        #[test]
        #[ignore = "heavy: run in release at acceptance"]
        fn $heavy() {
            let run = runner($seed + 0x100, 50_000).run(&cases(), |case| {
                $property(&case);
                Ok(())
            });
            run.unwrap();
        }
    };
}

each!(
    held_sheets_have_each_line_once_and_whole,
    heavy_held_sheets_have_each_line_once_and_whole,
    0x6a_0070,
    has_each_line_once
);

fn has_each_line_once(case: &Case) {
    let mut truth = None;
    hold(case, |one, pane| {
        if let Act::Edit(..) = one {
            truth = None;
        }
        let truth = truth.get_or_insert_with(|| Truth::of(&new(pane)));
        truth.check(pane);
    });
}

each!(
    held_sheets_only_scroll,
    heavy_held_sheets_only_scroll,
    0x6a_0071,
    only_scrolls
);

fn only_scrolls(case: &Case) {
    let mut old: Option<(Places, Held)> = None;
    hold(case, |one, pane| {
        let (own, now) = (lines(pane), Held::of(pane));
        let (asked, has_columns) = match one {
            Act::Keep | Act::Ahead(_) => (Some((0.0, 0.0)), true),
            Act::By(x, y) => (Some((x * pane.size.width(), y * pane.size.height())), true),
            Act::Size(..) => (None, true),
            Act::Paper(..) => (None, false),
            // These can go to other sheets.
            _ => {
                old = Some((own, now));
                return;
            }
        };
        let Some((was, before)) = old.replace((own.clone(), now.clone())) else {
            return;
        };
        // Another size or zoom can go to other sheets if no line stays on screen. One
        // that begins above can be off it when it is smaller.
        let is_on = !was.is_empty() && (has_columns || was.values().all(|line| line.y >= 0.0));
        if asked.is_some() || is_on {
            now.goes_on(&before, has_columns);
        }
        if let Some(asked) = asked
            && let Some(by) = moved(&was, &own)
        {
            let sheets = pane.view.sheets.as_ref().unwrap();
            let (content, offset) = (sheets.content(), sheets.offset());
            let width = content.width() - pane.size.width();
            let height = content.height() - pane.size.height();
            for (by, asked, offset, end) in [
                (by.0, asked.0, offset.x(), width),
                (by.1, asked.1, offset.y(), height),
            ] {
                // As far as it was asked, or to an end.
                let is_end = asked < 0.0 && offset == 0.0 || asked > 0.0 && offset >= end - 0.05;
                let is_less = by * asked >= -0.05 && by.abs() <= asked.abs() + 0.05;
                let is_right = (by - asked).abs() < 0.05 || is_end && is_less;
                assert!(is_right, "{by} for {asked}");
            }
        }
    });
}

each!(
    a_released_view_is_as_a_new_one,
    heavy_a_released_view_is_as_a_new_one,
    0x6a_0072,
    is_as_new
);

fn is_as_new(case: &Case) {
    let mut pane = hold(case, |_, _| {});
    let at = pane.view.stays();
    let place = |pane: &Pane, at| pane.show().line(at).map(|line| line.rect);
    let old = place(&pane, at);
    // There can be formulas alone.
    let corner = pane.show().hit(point(0.0, 0.0)).at;
    assert!(old.is_ok() || place(&pane, corner).is_err());
    pane.is_down = false;
    let scroll = pane.update(Scroll::Keep).scroll;
    pane.view.assert_sound();
    let end = scroll.content.height() - pane.size.height();
    // But not if a jump goes on.
    if let (Ok(old), None) = (old, scroll.jump)
        && scroll.offset.y() > 0.0
        && scroll.offset.y() < end - 0.05
    {
        let new = place(&pane, at).unwrap();
        assert!((new.y - old.y).abs() < 0.05, "{old:?} to {new:?}");
    }
    let mut new = new(&pane);
    assert_eq!(pages(&mut pane), pages(&mut new));
    assert_eq!(pane.screen(), new.screen());
}

each!(
    an_answer_that_differs_has_another_stamp,
    heavy_an_answer_that_differs_has_another_stamp,
    0x6a_0073,
    has_another_stamp
);

fn has_another_stamp(case: &Case) {
    let mut old = None;
    let mut check = |pane: &Pane| {
        let new = (pane.view.stamp().cloned(), answers(pane));
        if let Some((stamp, answers)) = &old
            && *stamp == new.0
        {
            assert_eq!(*answers, new.1);
        }
        old = Some(new);
    };
    let mut pane = hold(case, |_, pane| check(pane));
    advance(&mut pane, 7);
    check(&pane);
    pane.is_down = false;
    pane.update(Scroll::Keep);
    check(&pane);
}

/// Everything was on screen since the press, and the way back is as long.
#[test]
fn an_update_without_a_change_reads_only_the_sheets_near_the_screen() {
    let text = "word words and words\n\n".repeat(3_000);
    let mut pane = Pane::new(&text, Mode::Preview, 160.0, 150.0);
    pane.settings.flow = paper(100.0, 100.0, 1, 1.0);
    pane.update(Scroll::Keep);
    pane.is_down = true;
    for _ in 0..2_000 {
        pane.update(by(140.0));
    }
    let counts = |pane: &Pane| {
        let sheets = pane.view.sheets.as_ref().unwrap();
        let reads = sheets.run().unwrap().reads.get();
        [
            sheets.visits,
            sheets.passes,
            sheets.breaks.work,
            pane.view.work() as usize,
            reads,
        ]
    };
    let held = pane.view.sheets.as_ref().unwrap().numbers().len();
    assert!(held > 900, "{held}");
    let before = counts(&pane);
    pane.update(Scroll::Keep);
    let after = counts(&pane);
    let [visits, passes, placed, laid, reads] = std::array::from_fn(|i| after[i] - before[i]);
    assert_eq!([passes, placed, laid], [1, 0, 0]);
    assert!(
        visits <= 60 && reads <= 100,
        "{visits} blocks and {reads} sheets"
    );
}
