//! Sheets while the pointer is down: nothing on screen moves but by scrolling.

use std::{collections::HashMap, ops::Range};

use super::{Pane, by, caret, paper};
use crate::{
    Align, Anchor, Delta, DisplayList, Flow, JumpState, Mode, Page, Point, QueryError, Scroll,
    Selection, Size, tests::pane::after,
};

/// Paragraphs of 1 to 30 words, all of them different. The estimates of their
/// heights are wrong by a line or two.
fn words(count: usize) -> String {
    let mut text = String::new();
    for i in 0..count {
        for j in 0..=i * 7 % 30 {
            text.push_str(&format!("w{i}x{j} "));
        }
        text.push_str("\n\n");
    }
    text
}

fn pane(count: usize, flow: Flow, width: f32, height: f32) -> Pane {
    let mut pane = Pane::new(&words(count), Mode::Preview, width, height);
    pane.settings.flow = flow;
    pane
}

/// One sheet beside the other, one below the other, and sheets so wide that of
/// two columns only the first is laid out.
fn flows() -> [(Flow, f32, f32); 3] {
    [
        (paper(100.0, 100.0, 1, 1.0), 160.0, 150.0),
        (paper(100.0, 100.0, 2, 1.0), 300.0, 150.0),
        (paper(100.0, 100.0, 2, 3.0), 100.0, 900.0),
    ]
}

fn advance(pane: &mut Pane, blocks: usize) -> usize {
    let res = &mut pane.res.borrow_mut();
    let progress = pane.view.advance(&pane.doc, res, blocks).unwrap();
    progress.remaining
}

/// The source of every sheet, if all is measured.
fn sheets(pane: &mut Pane) -> Vec<Range<usize>> {
    pane.finish();
    let report = pane.update(Scroll::Keep);
    let pages = report.scroll.pages.unwrap();
    assert!(pages.exact);
    let show = pane.show();
    (0..pages.count)
        .map(|n| show.page(n).unwrap().range)
        .collect()
}

/// What a view shows that never saw a pointer.
fn plain(pane: &Pane) -> Vec<Range<usize>> {
    let mut other = Pane::with(&pane.res, pane.doc.text(), pane.settings.mode, 0.0, 0.0);
    other.settings = pane.settings.clone();
    other.size = pane.size;
    other.update(Scroll::Keep);
    sheets(&mut other)
}

fn to(pane: &Pane, text: &str) -> Scroll {
    Scroll::To {
        at: after(pane.doc.text().find(text).unwrap()),
        align: Align::Start,
    }
}

#[test]
fn what_is_found_ahead_waits_for_the_release() {
    for (flow, width, height) in flows() {
        let mut pane = pane(80, flow, width, height);
        pane.update(to(&pane, "w40x0 "));
        pane.update(Scroll::Keep);
        let shown = pane.screen();
        pane.is_down = true;
        let held = pane.update(Scroll::Keep);
        let mut rounds = 0;
        loop {
            let left = advance(&mut pane, 8);
            let next = pane.update(Scroll::Keep);
            // A host that goes on while something remains comes to an end.
            assert_eq!(next.remaining, left);
            assert_eq!(pane.screen(), shown);
            assert_eq!((next.scroll, next.stamp), (held.scroll, held.stamp.clone()));
            if left == 0 {
                break;
            }
            rounds += 1;
            assert!(rounds < 80, "each round finds some");
        }
        assert!(rounds > 2);
        pane.is_down = false;
        let next = pane.update(Scroll::Keep);
        assert_eq!(next.remaining, 0);
        assert!(next.scroll.pages.unwrap().exact);
        assert_eq!(sheets(&mut pane), plain(&pane));
    }
}

#[test]
fn a_press_ends_a_pending_jump() {
    for (flow, width, height) in flows() {
        let mut pane = pane(80, flow, width, height);
        let first = pane.update(Scroll::Page(20));
        assert_eq!(first.scroll.jump.unwrap().state, JumpState::Pending);
        let shown = pane.screen();
        pane.is_down = true;
        for blocks in [8, 8, usize::MAX] {
            assert_eq!(pane.update(Scroll::Keep).scroll.jump, None);
            assert_eq!(pane.screen(), shown);
            advance(&mut pane, blocks);
        }
        pane.is_down = false;
        assert_eq!(pane.update(Scroll::Keep).scroll.jump, None);
        // It can be in another column.
        assert_eq!(pane.y(&shown[0].0), shown[0].1.y);
        // The page is another one than was thought.
        let page = pane.show().page(20).unwrap();
        assert!(page.exact && page.rect.y != 0.0);
    }
}

/// Also if the view has shown nothing yet, or cannot follow the text, so that there
/// is nothing to hold.
#[test]
fn a_press_ends_a_jump_before_anything_is_held() {
    for is_reset in [false, true] {
        let mut pane = pane(80, paper(100.0, 100.0, 1, 1.0), 160.0, 150.0);
        if is_reset {
            let first = pane.update(Scroll::Page(20));
            assert_eq!(first.scroll.jump.unwrap().state, JumpState::Pending);
            for _ in 0..8_193 {
                let end = pane.doc.text().len();
                pane.edit(end..end, "y");
            }
        }
        pane.is_down = true;
        let scroll = [Scroll::Page(20), Scroll::Keep][usize::from(is_reset)];
        let first = pane.update(scroll);
        assert_eq!(first.scroll.jump, None);
        assert_eq!(first.anchor == Anchor::Reset, is_reset);
        let shown = pane.screen();
        pane.finish();
        pane.is_down = false;
        assert_eq!(pane.update(Scroll::Keep).scroll.jump, None);
        assert!(pane.screen().contains(&shown[0]));
    }
}

/// A blocked image with a text of many rows, which is one piece: the caret stands
/// only before and behind it.
fn long_name(count: usize) -> String {
    let name: String = (0..count).map(|i| format!("n{i} ")).collect();
    format!("a\n\n![{name}](https://x)\n\nz")
}

#[test]
fn a_replacement_that_is_cut_scrolls_only_as_far_as_it_is_asked_to() {
    for steps in [&[25.0, 38.0, 38.0, 10.0][..], &[300.0, 7.0, -40.0, -40.0]] {
        let mut pane = Pane::new(&long_name(200), Mode::Preview, 70.0, 20.0);
        pane.settings.flow = paper(50.0, 20.0, 1, 1.0);
        pane.update(Scroll::Keep);
        pane.is_down = true;
        let mut at = 0.0;
        assert_eq!(pane.update(Scroll::Keep).scroll.offset.y(), at);
        for step in steps {
            at += step;
            assert_eq!(pane.update(by(*step)).scroll.offset.y(), at);
            for _ in 0..3 {
                assert_eq!(pane.update(Scroll::Keep).scroll.offset.y(), at);
            }
        }
        // No more came in than what is near the screen.
        let held = pane.view.sheets.as_ref().unwrap().numbers().len();
        assert!(held < 20, "{held}");
    }
}

/// The row that is seen stays, and not the one with the nearest place for a caret.
#[test]
fn a_replacement_that_is_cut_stays_while_sheets_change_above_it() {
    let text = words(60) + &long_name(400) + &words(9);
    let mut pane = Pane::new(&text, Mode::Preview, 160.0, 90.0);
    pane.settings.flow = paper(100.0, 70.0, 1, 1.0);
    pane.update(to(&pane, "![n0"));
    assert!(!pane.update(by(130.0)).scroll.pages.unwrap().exact);
    let first = pane.screen()[0].clone();
    assert!(
        first.0.starts_with('n') && !first.0.contains('\u{2069}'),
        "{first:?}"
    );
    pane.finish();
    pane.update(Scroll::Keep);
    assert_eq!(pane.y(&first.0), first.1.y);
}

#[test]
fn a_zoom_about_a_point_in_a_replacement_that_is_cut_keeps_what_is_there() {
    for is_pressed in [false, true] {
        let mut pane = Pane::new(&long_name(400), Mode::Preview, 160.0, 90.0);
        pane.settings.flow = paper(100.0, 70.0, 1, 1.0);
        pane.update(Scroll::Keep);
        pane.finish();
        pane.update(by(170.0));
        pane.is_down = is_pressed;
        pane.update(Scroll::Keep);
        let (text, rect) = pane.screen()[1].clone();
        assert!(
            text.starts_with('n') && !text.contains('\u{2069}'),
            "{text}"
        );
        let point = Point::new(rect.x + 1.0, rect.y + rect.height / 2.0).unwrap();
        pane.settings.flow = paper(100.0, 70.0, 1, 2.0);
        pane.update(Scroll::Around(point));
        let y = pane.y(&text) + rect.height;
        assert!((y - point.y()).abs() < 0.1, "{y} and {}", point.y());
    }
}

/// It can have fewer rows then than there were above the place for a caret.
#[test]
fn a_replacement_that_gets_shorter_stays_from_its_first_row() {
    let name: String = (0..50).map(|i| format!("n{i} ")).collect();
    let text = format!("a\\\nb\\\nc\\\n![{name}](https://x)\n\n") + &words(60);
    for flow in [Flow::Scroll, paper(400.0, 400.0, 1, 1.0)] {
        let mut pane = Pane::new(&text, Mode::Preview, 60.0, 40.0);
        pane.update(Scroll::Keep);
        pane.update(by(100.0));
        let first = pane.screen()[0].0.clone();
        assert!(first.starts_with('n') && !first.contains("n0"), "{first}");
        pane.size = Size::new(420.0, 40.0).unwrap();
        pane.settings.flow = flow;
        pane.update(Scroll::Keep);
        let first = pane.screen()[0].0.clone();
        assert!(first.contains("n0"), "{first}");
    }
}

/// Also if another text comes at once, so that nothing is held yet.
#[test]
fn an_edit_at_the_press_does_not_go_on_with_a_jump() {
    let mut pane = pane(80, paper(100.0, 100.0, 1, 1.0), 160.0, 150.0);
    pane.update(Scroll::Page(20));
    let first = pane.screen()[0].clone();
    pane.is_down = true;
    pane.edit(0..0, &"new ".repeat(200));
    assert_eq!(pane.update(Scroll::Keep).scroll.jump, None);
    assert!(pane.screen().contains(&first));
    pane.finish();
    pane.is_down = false;
    pane.update(Scroll::Keep);
    assert!(pane.screen().contains(&first));
}

/// Scrolls with the pointer down. All lines that were on screen move together, by
/// what was asked for or up to an end of the document. Whether it was no end.
fn drag(pane: &mut Pane, y: f32) -> bool {
    let place = |pane: &Pane| {
        let lines = pane.screen().into_iter();
        lines.map(|(text, r)| (text, (r.x, r.y))).collect()
    };
    let old: HashMap<String, (f32, f32)> = place(pane);
    // One line of them is still known when it has left the screen.
    let one = pane.screen().first().map(|(line, _)| {
        let word = line.split(' ').next().unwrap().to_owned() + " ";
        after(pane.doc.text().find(&word).unwrap())
    });
    let caret = |pane: &Pane| one.map(|at| pane.show().caret(at).unwrap().rect);
    let was = caret(pane);
    let report = pane.update(by(y));
    let new: HashMap<String, (f32, f32)> = place(pane);
    let is_start = report.scroll.offset.y() == 0.0;
    let end = report.scroll.content.height() - pane.size.height();
    let is_end = report.scroll.offset.y() >= end;
    let both = old
        .iter()
        .filter_map(|(text, was)| Some((*was, *new.get(text)?)));
    let one = was.zip(caret(pane));
    let one = one.map(|(was, now)| ((was.x, was.y), (now.x, now.y)));
    for (was, now) in both.chain(one) {
        assert!((now.0 - was.0).abs() < 0.02, "{was:?} to {now:?}");
        let by = was.1 - now.1;
        if is_start || is_end {
            assert!(by.abs() <= y.abs() + 0.02, "{by} for {y}");
        } else {
            assert!((by - y).abs() < 0.02, "{by} for {y}");
        }
    }
    !(is_start || is_end)
}

#[test]
fn a_drag_over_what_is_not_measured_moves_all_lines_together() {
    for (flow, width, height) in &flows()[..2] {
        for start in ["w20x0 ", "w40x0 ", "w61x3 "] {
            let mut pane = pane(80, *flow, *width, *height);
            pane.update(to(&pane, start));
            pane.is_down = true;
            for step in [-35.0, 35.0, -35.0] {
                let mut steps = 0;
                while drag(&mut pane, step) {
                    steps += 1;
                    assert!(steps < 1_000, "it comes to an end");
                }
                assert!(steps > 20);
            }
            pane.is_down = false;
            pane.update(Scroll::Keep);
            assert_eq!(sheets(&mut pane), plain(&pane));
        }
    }
}

#[test]
fn an_edit_of_somebody_else_reflows_around_the_head_and_is_then_held() {
    for (flow, width, height) in &flows()[..2] {
        for place in ["w1x0 ", "w39x2 ", "w40x5 ", "w70x0 "] {
            let mut pane = pane(80, *flow, *width, *height);
            pane.update(Scroll::Keep);
            pane.finish();
            pane.update(to(&pane, "w40x0 "));
            let head = pane.doc.text().find("w40x4 ").unwrap();
            pane.selections = vec![caret(after(head))];
            pane.is_down = true;
            pane.update(Scroll::Keep);
            // The line of the head: where a caret there stands.
            let y = |pane: &Pane| pane.show().caret(pane.selections[0].head).unwrap().rect.y;
            let before = y(&pane);
            let at = pane.doc.text().find(place).unwrap();
            pane.edit(at..at, &"new ".repeat(40));
            pane.update(Scroll::Keep);
            assert!((y(&pane) - before).abs() < 0.02, "{place}");
            let shown = pane.screen();
            advance(&mut pane, usize::MAX);
            pane.update(Scroll::Keep);
            assert_eq!(pane.screen(), shown, "{place}");
            pane.is_down = false;
            pane.update(Scroll::Keep);
            assert!((y(&pane) - before).abs() < 0.02, "{place}");
            assert_eq!(sheets(&mut pane), plain(&pane), "{place}");
        }
    }
}

#[test]
fn a_page_that_is_asked_for_under_the_pointer_is_shown() {
    let mut pane = pane(80, paper(100.0, 100.0, 1, 1.0), 160.0, 150.0);
    pane.update(Scroll::Keep);
    pane.is_down = true;
    pane.update(Scroll::Keep);
    let next = pane.update(Scroll::Page(12));
    // It goes where the page is by what is known, and that is all.
    assert_eq!(next.scroll.jump, None);
    assert_eq!(pane.show().page(12).unwrap().rect.y, 0.0);
    let shown = pane.screen();
    advance(&mut pane, usize::MAX);
    pane.update(Scroll::Keep);
    assert_eq!(pane.screen(), shown);
    pane.is_down = false;
    assert_eq!(pane.update(Scroll::Keep).scroll.jump, None);
    assert!(pane.screen().contains(&shown[0]));
    // If all is known, it says so.
    pane.is_down = true;
    pane.update(Scroll::Keep);
    let there = pane.update(Scroll::Page(3)).scroll.jump.unwrap();
    assert_eq!((there.page, there.state), (3, JumpState::Arrived));
}

#[test]
fn new_macros_under_the_pointer_make_new_numbers_and_new_sheets() {
    // The reference is known when the last formula is read, which is read ahead:
    // each round reads one in the update and then seven.
    let few = "$$\\begin{equation}x\\end{equation}$$\n\nword $\\ref{a}$ words\n\n";
    let last = r"$$\begin{equation}x\n\end{equation}$$";
    let text = few.repeat(42) + last;
    let mut pane = Pane::new(&text, Mode::Preview, 300.0, 150.0);
    pane.settings.flow = paper(100.0, 100.0, 2, 1.0);
    pane.settings.macros = r"\newcommand{\n}{\notag}".into();
    pane.view.ahead = 1;
    pane.update(Scroll::Keep);
    pane.finish();
    pane.update(Scroll::Keep);
    pane.is_down = true;
    pane.update(Scroll::Keep);
    pane.settings.macros = r"\newcommand{\n}{\label{a}}".into();
    for rounds in 0.. {
        pane.update(by(20.0));
        pane.view.assert_sound();
        has_lines_on_sheets(&pane);
        let res = &mut pane.res.borrow_mut();
        let left = pane.view.advance(&pane.doc, res, 7).unwrap();
        pane.view.assert_sound();
        if (left.remaining, left.unread) == (0, 0) {
            assert!(rounds > 5);
            break;
        }
        assert!(rounds < 80, "each round finds some");
    }
    pane.is_down = false;
    pane.update(Scroll::Keep);
    pane.view.assert_sound();
    assert_eq!(sheets(&mut pane), plain(&pane));
}

#[test]
fn numbers_read_before_the_press_wait_with_the_heights_that_go_with_them() {
    let few = "word $\\ref{a}$ words and words\n\n$$\\begin{equation}x\\end{equation}$$\n\n";
    let last = r"$$\begin{equation}x\label{a}\end{equation}$$";
    let text = few.repeat(30) + last;
    let mut pane = Pane::new(&text, Mode::Preview, 300.0, 150.0);
    pane.settings.flow = paper(100.0, 100.0, 1, 1.0);
    pane.view.ahead = 1;
    pane.update(Scroll::Keep);
    // All is read, and the table of the next update is there.
    advance(&mut pane, 40);
    pane.view.assert_sound();
    pane.is_down = true;
    let mut rounds = 0;
    loop {
        pane.update(by(60.0));
        pane.view.assert_sound();
        let left = advance(&mut pane, 3);
        pane.view.assert_sound();
        rounds += 1;
        if left == 0 {
            break;
        }
        assert!(rounds < 80, "each round finds some");
    }
    assert!(rounds > 5);
    let shown = pane.screen();
    pane.update(Scroll::Keep);
    assert_eq!(pane.screen(), shown);
    pane.is_down = false;
    let next = pane.update(Scroll::Keep);
    pane.view.assert_sound();
    assert_eq!(next.unread, 0);
    assert_eq!(sheets(&mut pane), plain(&pane));
}

/// Every line is inside of the text area of a sheet. Its margins are 10.
fn has_lines_on_sheets(pane: &Pane) {
    let pages: Vec<_> = pane.show().pages().collect();
    for line in pane.show().lines() {
        let (top, bottom) = (line.rect.y, line.rect.y + line.rect.height);
        let is_on = |page: &Page| {
            let sheet = page.rect;
            (sheet.x..sheet.x + sheet.width).contains(&line.rect.x)
                && top >= sheet.y + 9.95
                && bottom <= sheet.y + sheet.height - 9.95
        };
        assert!(pages.iter().any(is_on), "{line:?}");
    }
}

/// A link whose height was thought to be two lines, and a drag from the line behind
/// it to its sheet. So that sheet is filled from below, in the second column.
fn short_link() -> Pane {
    let text = format!("[x]({})\n\nB", "t".repeat(50));
    let mut pane = Pane::new(&text, Mode::Preview, 50.0, 10.0);
    pane.settings.flow = paper(100.0, 20.0, 2, 1.0);
    pane.update(to(&pane, "B"));
    assert_eq!(pane.show().pages().next().unwrap().number, 2);
    pane.is_down = true;
    pane.update(Scroll::Keep);
    for _ in 0..5 {
        pane.update(by(-10.0));
    }
    pane
}

fn pages(pane: &Pane) -> Vec<Page> {
    pane.show().pages().collect()
}

#[test]
fn a_release_that_breaks_other_sheets_is_news() {
    let mut pane = short_link();
    let held = pane.update(Scroll::Keep);
    let before: Vec<_> = (0..3).map(|n| pane.show().page(n)).collect();
    assert!(before.iter().flatten().all(|page| !page.exact));
    pane.is_down = false;
    let next = pane.update(Scroll::Keep);
    let after: Vec<_> = (0..3).map(|n| pane.show().page(n)).collect();
    assert!(after[1].as_ref().unwrap().exact);
    assert_eq!(after[2], Err(QueryError::NoSuchPlace));
    assert_ne!(before, after);
    assert_ne!(held.stamp, next.stamp);
}

#[test]
fn other_columns_are_held_too() {
    let mut pane = short_link();
    // To the sheet, which is in the second column.
    pane.update(Scroll::By(Delta::new(130.0, 0.0).unwrap()));
    pane.settings.flow = paper(100.0, 20.0, 3, 1.0);
    pane.size = Size::new(380.0, 10.0).unwrap();
    let first = pane.update(Scroll::Keep);
    let shown = (pane.screen(), pages(&pane));
    assert!(!shown.0.is_empty());
    let next = pane.update(Scroll::Keep);
    assert_eq!((pane.screen(), pages(&pane)), shown);
    assert_eq!((next.scroll, next.stamp), (first.scroll, first.stamp));
}

/// Another text ends what was held. The heights that waited are not lost with it.
#[test]
fn what_is_found_ahead_enters_with_another_text() {
    let mut pane = pane(80, paper(100.0, 100.0, 1, 1.0), 160.0, 150.0);
    pane.update(Scroll::Keep);
    pane.is_down = true;
    pane.update(Scroll::Keep);
    assert_eq!(advance(&mut pane, usize::MAX), 0);
    assert!(!pane.update(Scroll::Keep).scroll.pages.unwrap().exact);
    let end = pane.doc.text().len();
    pane.edit(end..end, "last");
    pane.update(Scroll::Keep);
    // The block that is new.
    assert_eq!(advance(&mut pane, 0), 1);
}

/// Its height waits for the release, but the host shall load it now.
#[test]
fn a_picture_that_comes_into_view_is_wanted_first() {
    let text = words(40) + "![a](a.png)\n\n" + &words(20) + "![b](b.png)\n\n" + &words(9);
    let mut pane = Pane::new(&text, Mode::Preview, 160.0, 150.0);
    pane.settings.flow = paper(100.0, 100.0, 1, 1.0);
    pane.update(Scroll::Keep);
    pane.is_down = true;
    let mut out = DisplayList::default();
    let mut seen = Vec::new();
    for _ in 0..400 {
        let wanted = pane.update(by(40.0)).wanted;
        pane.show().paint(&mut out);
        if let [shown] = out.externals() {
            assert_eq!(wanted[0], shown.id);
            seen.push(shown.id);
        }
    }
    seen.dedup();
    assert_eq!(seen.len(), 2);
}

/// The sheets that come in above after the change do not move the others.
#[test]
fn sheets_stay_in_their_new_columns() {
    for columns in [1, 3, 4] {
        let mut pane = pane(80, paper(100.0, 100.0, 2, 1.0), 560.0, 150.0);
        pane.update(to(&pane, "w40x0 "));
        pane.is_down = true;
        for _ in 0..12 {
            assert!(drag(&mut pane, -35.0));
        }
        pane.settings.flow = paper(100.0, 100.0, columns, 1.0);
        pane.update(Scroll::Keep);
        for _ in 0..12 {
            assert!(drag(&mut pane, -35.0));
        }
    }
}

/// All sheets are of one row, but the first of the text stands at the right.
#[test]
fn a_sheet_that_comes_in_above_stands_before_the_ones_that_were_there() {
    let mut pane = short_link();
    let right = |x| Scroll::By(Delta::new(x, 0.0).unwrap());
    pane.update(right(130.0));
    let shown = pages(&pane);
    assert_eq!(shown.len(), 1);
    assert_eq!((shown[0].number, shown[0].range.start), (0, 0));
    assert_eq!(pane.screen()[0].0, "x");
    // At the left there is no sheet, and a hit finds the nearest line: "B" is 45 below,
    // and "x" 130 to the right.
    pane.update(right(-130.0));
    assert_eq!((pages(&pane), pane.screen()), (vec![], vec![]));
    let hit = pane.show().hit(Point::new(10.0, 5.0).unwrap());
    assert_eq!(pane.show().line(hit.at).unwrap().text, "B");
}

#[test]
fn a_text_that_cannot_be_followed_ends_the_hold() {
    let table = "| a | b |\n|---|---|\n| c | d |\n\nx";
    let mut pane = Pane::new(table, Mode::Live, 200.0, 100.0);
    pane.update(Scroll::Keep);
    pane.is_down = true;
    pane.update(Scroll::Keep);
    for _ in 0..8_193 {
        let end = pane.doc.text().len();
        pane.edit(end..end, "y");
    }
    let (anchor, head) = (after(2), after(6));
    pane.selections = vec![Selection { anchor, head }];
    let next = pane.update(Scroll::Keep);
    assert_eq!(next.anchor, Anchor::Reset);
    assert!(!pane.show().revealed().is_empty());
    // And a new one begins.
    let shown = pane.show().revealed().to_vec();
    pane.selections = vec![caret(after(pane.doc.text().len()))];
    pane.update(Scroll::Keep);
    assert_eq!(pane.show().revealed(), shown);
}

#[test]
fn what_was_found_with_the_first_numbers_stays_until_the_release() {
    let text = "$$\\begin{equation}x\\end{equation}$$\n\n".repeat(65);
    let mut pane = Pane::new(&text, Mode::Source, 200.0, 100.0);
    pane.update(Scroll::Keep);
    pane.is_down = true;
    pane.update(Scroll::Keep);
    pane.settings.mode = Mode::Preview;
    pane.settings.flow = paper(100.0, 100.0, 1, 1.0);
    let first = pane.update(Scroll::Keep);
    assert_eq!(first.unread, 1);
    pane.finish();
    for _ in 0..3 {
        let next = pane.update(Scroll::Keep);
        assert_eq!((next.remaining, next.unread), (0, 0));
        assert_eq!((next.scroll, &next.stamp), (first.scroll, &first.stamp));
        pane.view.assert_sound();
    }
    pane.is_down = false;
    pane.update(Scroll::Keep);
    assert_eq!(sheets(&mut pane), plain(&pane));
}
