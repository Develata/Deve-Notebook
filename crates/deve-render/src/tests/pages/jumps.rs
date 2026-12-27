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

/// A report that differs has another stamp, also if nothing on screen moves.
#[test]
fn a_jump_that_begins_or_ends_is_news() {
    let mut pane = Pane::new("abc", Mode::Source, 120.0, 36.0);
    pane.settings.flow = paper(100.0, 16.0, 1, 1.0);
    pane.update(Scroll::Keep);
    pane.finish();
    let old = pane.update(Scroll::Keep);
    assert_eq!(pane.update(Scroll::Keep), old);
    let with = pane.update(Scroll::Page(0));
    let without = pane.update(by(0.0));
    assert_eq!(with.scroll.offset, old.scroll.offset);
    assert!(with.scroll.jump.is_some() && without.scroll.jump.is_none());
    assert!(with.stamp != old.stamp && without.stamp != with.stamp);
}

#[test]
fn a_pending_jump_goes_on_in_another_text_area() {
    let mut pane = Pane::new(&words(80), Mode::Preview, 160.0, 150.0);
    pane.settings.flow = paper(100.0, 100.0, 1, 1.0);
    let waits = Some((20, JumpState::Pending));
    assert_eq!(jump(&mut pane, Scroll::Page(20)), waits);
    pane.settings.flow = paper(101.0, 100.0, 1, 1.0);
    assert_eq!(jump(&mut pane, Scroll::Keep), waits);
    pane.finish();
    let there = Some((20, JumpState::Arrived));
    assert_eq!(jump(&mut pane, Scroll::Keep), there);
    assert_eq!(pane.show().page(20).unwrap().rect.y, 0.0);
}

/// Another flow is another setting, and no movement.
#[test]
fn a_pending_jump_waits_while_there_are_no_pages() {
    for end in [None, Some(by(0.0)), Some(Scroll::Keep)] {
        let mut pane = Pane::new(&words(80), Mode::Preview, 160.0, 150.0);
        pane.settings.flow = paper(100.0, 100.0, 1, 1.0);
        let pages = pane.settings.flow;
        pane.update(Scroll::Page(20));
        pane.settings.flow = crate::Flow::Scroll;
        // There is no page to go to, and none is reported.
        assert_eq!(jump(&mut pane, Scroll::Keep), None);
        // A movement ends it here too, and so does a press.
        if let Some(scroll) = end {
            pane.is_down = scroll == Scroll::Keep;
            assert_eq!(jump(&mut pane, scroll), None);
            pane.is_down = false;
        }
        pane.settings.flow = pages;
        let state = end.is_none().then_some((20, JumpState::Pending));
        assert_eq!(jump(&mut pane, Scroll::Keep), state);
        pane.finish();
        let state = end.is_none().then_some((20, JumpState::Arrived));
        assert_eq!(jump(&mut pane, Scroll::Keep), state);
        let is_there = pane.show().page(20).unwrap().rect.y == 0.0;
        assert_eq!(is_there, end.is_none());
    }
}
