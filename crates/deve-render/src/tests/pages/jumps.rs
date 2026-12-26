//! A jump to a page: how long it goes on, and what ends it.

use super::{Pane, by, caret, paper};
use crate::{JumpState, Mode, Scroll, tests::pane::after};

/// Paragraphs whose heights are not as they are estimated.
fn words(count: usize) -> String {
    let words = |i| "w ".repeat(1 + i * 7 % 30) + "\n\n";
    (0..count).map(words).collect()
}

/// The page of the jump that is reported, and how far it is.
fn jump(pane: &mut Pane, scroll: Scroll) -> Option<(u32, JumpState)> {
    let jump = pane.update(scroll).scroll.jump;
    jump.map(|jump| (jump.page, jump.state))
}

#[test]
fn a_jump_that_arrived_does_not_run_again() {
    for is_pressed in [false, true] {
        let mut pane = Pane::new("abc\ndef\nghi\njkl", Mode::Source, 120.0, 36.0);
        pane.settings.flow = paper(100.0, 16.0, 2, 1.0);
        pane.selections = vec![caret(after(5))];
        let there = Some((1, JumpState::Arrived));
        assert_eq!(jump(&mut pane, Scroll::Page(1)), there);
        pane.is_down = is_pressed;
        assert_eq!(jump(&mut pane, Scroll::Keep), there);
        // The page has another line now, and the view stays with the old one.
        pane.edit(0..0, "xyz\n");
        pane.is_down = false;
        assert_eq!(jump(&mut pane, Scroll::Keep), there);
        assert_eq!(pane.screen()[0].0, "def");
        assert_eq!(jump(&mut pane, by(0.0)), None);
    }
}

#[test]
fn a_pending_jump_goes_on_in_another_text_area() {
    for is_pressed in [false, true] {
        let mut pane = Pane::new(&words(80), Mode::Preview, 160.0, 150.0);
        pane.settings.flow = paper(100.0, 100.0, 1, 1.0);
        let waits = Some((20, JumpState::Pending));
        assert_eq!(jump(&mut pane, Scroll::Page(20)), waits);
        pane.is_down = is_pressed;
        assert_eq!(jump(&mut pane, Scroll::Keep), waits);
        pane.settings.flow = paper(101.0, 100.0, 1, 1.0);
        assert_eq!(jump(&mut pane, Scroll::Keep), waits);
        pane.is_down = false;
        pane.finish();
        let there = Some((20, JumpState::Arrived));
        assert_eq!(jump(&mut pane, Scroll::Keep), there);
        assert_eq!(pane.show().page(20).unwrap().rect.y, 0.0);
    }
}

#[test]
fn a_jump_ends_where_there_are_no_pages() {
    let mut pane = Pane::new(&words(80), Mode::Preview, 160.0, 150.0);
    pane.settings.flow = paper(100.0, 100.0, 1, 1.0);
    let pages = pane.settings.flow;
    pane.update(Scroll::Page(20));
    pane.settings.flow = crate::Flow::Scroll;
    assert_eq!(jump(&mut pane, Scroll::Keep), None);
    pane.settings.flow = pages;
    assert_eq!(jump(&mut pane, Scroll::Keep), None);
    let shown = pane.screen();
    pane.finish();
    assert_eq!(jump(&mut pane, Scroll::Keep), None);
    assert_eq!(pane.screen()[0], shown[0]);
}
