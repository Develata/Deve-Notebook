//! While the pointer is down, nothing on screen moves but by scrolling.

use std::{cell::RefCell, rc::Rc};

use proptest::prelude::*;

use super::{
    pane::{Pane, after, any_page, before, by, caret, point, resources},
    view::{Act, act, acts, seen},
};
use crate::{
    document::Edit,
    externals::{ExternalKind, ExternalState},
    frame::{Anchor, Millis, Scroll, Selection},
    geometry::Size,
    preview::PreviewState::{Current, Waiting},
    settings::{
        Mode::{Live, Preview, Source},
        TableSource,
    },
    source::tests::runner,
};

fn select(from: usize, to: usize) -> Vec<Selection> {
    vec![Selection {
        anchor: after(from),
        head: before(to),
    }]
}

/// The one range that is shown as source.
fn revealed(pane: &Pane) -> std::ops::Range<usize> {
    let show = pane.show();
    let [one] = show.revealed() else {
        panic!("{:?}", show.revealed());
    };
    one.clone()
}

fn ready(height: f32) -> ExternalState {
    let size = Size::new(30.0, height).unwrap();
    ExternalState::Ready { size }
}

/// An edit by somebody else: the selections of the host follow it, and the pane is
/// not asked.
fn edit(pane: &mut Pane, find: &str, text: &str) {
    let at = pane.doc.text().find(find).unwrap();
    pane.edit(at..at + find.len(), text);
}

/// B3: a drag that begins in a table shown whole, and an image that arrives.
#[test]
fn a_drag_moves_nothing() {
    let text = "|a|b|\n|-|-|\n|1|2|\n\nnext\n\n![x](i.png)\n\nend";
    let mut pane = Pane::new(text, Live, 300.0, 1_000.0);
    pane.settings.table = TableSource::Whole;
    let two = text.find('2').unwrap();
    pane.selections = vec![caret(after(two))];
    let image = pane.update(Scroll::Keep).wanted[0];
    let first = seen(&pane);
    assert!(pane.show().companion().is_some());
    pane.is_down = true;
    let pressed = pane.update(Scroll::Keep);
    assert_eq!(seen(&pane), first);
    let next = text.find("next").unwrap();
    pane.selections = select(two, next + 2);
    pane.res
        .borrow_mut()
        .set_external(image, ready(80.0))
        .unwrap();
    // The same answers, so also the same name for them.
    assert_eq!(pane.update(Scroll::Keep).stamp, pressed.stamp);
    assert_eq!(seen(&pane), first);

    pane.is_down = false;
    let head = pane.show().caret(before(next + 2)).unwrap().rect;
    pane.update(Scroll::Keep);
    assert_eq!(pane.show().companion(), None);
    // All of the table is source, and the line of the head.
    assert_eq!(revealed(&pane), 0..next + 5);
    assert_eq!(pane.screen()[0].0, "|a|b|");
    // The companion is gone, and the line of the head stays where it can. The
    // document is too short for that here.
    let now = pane.show().caret(before(next + 2)).unwrap().rect;
    assert!(now.y < head.y);
    assert!(pane.y("end") - pane.y("next") > 80.0);
}

#[test]
fn the_line_of_the_head_stays_when_it_is_released() {
    let many = "x\n\n".repeat(40);
    let text = format!("{many}$$\\rule{{1em}}{{9em}}$$\n\nnext\n\n{many}");
    let mut pane = Pane::new(&text, Live, 300.0, 300.0);
    let formula = text.find('$').unwrap();
    pane.selections = vec![caret(after(formula))];
    pane.update(Scroll::To {
        at: after(formula),
        align: crate::frame::Align::Center,
    });
    pane.is_down = true;
    let next = text.find("next").unwrap();
    pane.selections = select(formula, next + 2);
    pane.update(Scroll::Keep);
    let y = pane.y("next");
    pane.is_down = false;
    pane.selections = vec![caret(after(next))];
    pane.update(Scroll::Keep);
    assert_eq!(pane.y("next"), y);
    // The formula is drawn again in the place of its source and its preview.
    assert_eq!(pane.show().companion(), None);
}

/// A preview is not drawn anew either, and the host is not woken for it.
#[test]
fn a_preview_waits_for_the_release() {
    let mut pane = Pane::new("$$a$$\n\nb", Live, 300.0, 300.0);
    pane.pause = 0;
    pane.selections = vec![caret(after(3))];
    pane.update(Scroll::Keep);
    pane.edit(3..3, "b");
    assert_eq!(pane.update(Scroll::Keep).next_update, Some(Millis(100)));
    let first = seen(&pane);
    pane.is_down = true;
    pane.now = Millis(500);
    assert_eq!(pane.update(Scroll::Keep).next_update, None);
    assert_eq!(seen(&pane), first);
    // Somebody else changes the source.
    edit(&mut pane, "ab", "abc");
    let report = pane.update(Scroll::Keep);
    assert_eq!(report.next_update, None);
    assert_eq!(pane.show().companion().unwrap().state, Waiting);
    // Other settings apply at once, also to it.
    pane.settings.metrics.padding = crate::geometry::Length::new(5.0).unwrap();
    pane.selections.clear();
    pane.update(Scroll::Keep);
    assert_eq!(pane.show().companion().unwrap().state, Current);
    pane.is_down = false;
    pane.update(Scroll::Keep);
    assert_eq!(pane.show().companion(), None);
}

/// Text that somebody puts in elsewhere in the paragraph makes it another block.
/// Its formula is the same one, and is a picture until the release.
#[test]
fn what_is_revealed_follows_an_edit() {
    let mut pane = Pane::new("a $x$ b\n\nc\n\n- d", Live, 300.0, 300.0);
    pane.selections = select(3, 4);
    pane.update(Scroll::Keep);
    assert_eq!(revealed(&pane), 0..8);
    pane.is_down = true;
    pane.selections = vec![caret(after(9))];
    pane.update(Scroll::Keep);
    edit(&mut pane, "a $", "a\n\naaa $");
    pane.update(Scroll::Keep);
    let text = pane.doc.text().to_owned();
    assert_eq!(revealed(&pane), 3..13);
    let float = pane.show().float().unwrap();
    assert_eq!((&text[float.range], float.state), ("$x$", Waiting));
    // A place in it is the one of now.
    pane.is_down = false;
    pane.update(Scroll::Keep);
    let c = text.find('c').unwrap();
    assert_eq!(revealed(&pane), c..c + 2);
    assert_eq!(pane.show().float(), None);
}

/// If the way from the last text is too long, the update takes the new inputs, and
/// the next one holds what that showed.
#[test]
fn after_too_many_edits_it_is_pressed_anew() {
    let mut pane = Pane::new("a\n\nb\n\nc", Live, 300.0, 300.0);
    pane.selections = vec![caret(after(0))];
    pane.update(Scroll::Keep);
    pane.is_down = true;
    for i in 0..20_000 {
        let from = pane.doc.revision();
        let to = crate::document::TextRevision(from.0 + 1);
        let (range, text) = [(1..1, "x"), (1..2, "")][i % 2].clone();
        pane.doc.edit(from, to, &[Edit { range, text }]).unwrap();
    }
    pane.selections = vec![caret(after(3))];
    let report = pane.update(Scroll::Keep);
    assert_eq!(report.anchor, Anchor::Reset);
    assert_eq!(revealed(&pane), 3..5);
    pane.selections = vec![caret(after(6))];
    pane.update(Scroll::Keep);
    assert_eq!(revealed(&pane), 3..5);
}

/// The formulas of the blocks that stay keep their numbers, others have none, and
/// all are counted at the release.
#[test]
fn numbers_wait_for_the_release() {
    let equation = |tex: &str| format!("$$\\begin{{equation}}{tex}\\end{{equation}}$$");
    let page = |all: &[&str]| all.iter().map(|tex| equation(tex)).collect::<Vec<_>>();
    let text = page(&["a", "b", "c"]).join("\n\n");
    let mut pane = Pane::new(&text, Live, 300.0, 1_000.0);
    pane.update(Scroll::Keep);
    // How many numbers are before each formula.
    let shown = |pane: &Pane| -> Vec<Option<u32>> {
        let blocks = (0..pane.view.slots().len()).step_by(2);
        let laid = blocks.map(|block| pane.view.laid(block).unwrap());
        laid.map(|laid| laid.basis.used[0].uses().place.taken)
            .collect()
    };
    let [one, two, three] = [Some(0), Some(1), Some(2)];
    assert_eq!(shown(&pane), [one, two, three]);
    pane.is_down = true;
    pane.update(Scroll::Keep);

    let more = format!("{}\n\n", equation("d"));
    pane.edit(0..0, &more);
    let report = pane.update(Scroll::Keep);
    assert_eq!(shown(&pane), [None, one, two, three]);
    assert!(!report.scroll.exact && report.unread == 0);
    // What is found out meanwhile is for the same numbers.
    pane.finish();
    pane.view.assert_sound();
    assert!(!pane.update(Scroll::Keep).scroll.exact);
    pane.view.assert_sound();
    assert_eq!(shown(&pane), [None, one, two, three]);
    // One in the middle goes.
    let b = equation("b");
    let at = pane.doc.text().find(&b).unwrap();
    pane.edit(at..at + b.len() + 2, "");
    pane.update(Scroll::Keep);
    assert_eq!(shown(&pane), [None, one, three]);

    pane.is_down = false;
    assert!(pane.update(Scroll::Keep).scroll.exact);
    assert_eq!(shown(&pane), [one, two, three]);

    // New macros end that, since each formula is another one.
    pane.is_down = true;
    pane.update(Scroll::Keep);
    pane.edit(0..0, &more);
    pane.settings.macros = r"\newcommand{\q}{x}".into();
    assert!(pane.update(Scroll::Keep).scroll.exact);
    assert_eq!(shown(&pane)[..3], [one, two, three]);
    // In `Source` there are none that could stay.
    pane.is_down = false;
    pane.settings.mode = Source;
    pane.edit(0..0, &more);
    pane.update(Scroll::Keep);
    pane.is_down = true;
    pane.settings.mode = Preview;
    assert!(pane.update(Scroll::Keep).scroll.exact);
    assert_eq!(shown(&pane)[..3], [one, two, three]);
}

/// An image that was not shown before comes with the state that it has, and keeps
/// that.
#[test]
fn what_comes_into_view_is_held_too() {
    let many = "x\n\n".repeat(200);
    let text = format!("![a](a.png)\n\n{many}![a](a.png) ![b](b.png)");
    let mut pane = Pane::new(&text, Live, 300.0, 300.0);
    pane.update(Scroll::Keep);
    let ids = |pane: &Pane| -> Vec<_> { pane.res.borrow().externals(pane.doc.id()).collect() };
    let a = ids(&pane)[0];
    pane.res.borrow_mut().set_external(a, ready(50.0)).unwrap();
    pane.is_down = true;
    pane.update(Scroll::Keep);
    pane.update(by(1.0e6));
    let b = ids(&pane)[1];
    let high = |pane: &Pane| pane.screen().last().unwrap().1.height;
    let open = high(&pane);
    pane.res.borrow_mut().set_external(b, ready(90.0)).unwrap();
    pane.update(Scroll::Keep);
    assert_eq!(high(&pane), open);
    pane.view.assert_sound();
    pane.is_down = false;
    pane.update(Scroll::Keep);
    assert!(high(&pane) >= 90.0);
}

/// `seen` with the images by their names, since two stores can count otherwise.
fn named(pane: &Pane) -> String {
    let mut seen = seen(pane);
    let res = pane.res.borrow();
    for id in res.externals(pane.doc.id()) {
        let name = match res.external(id).unwrap().kind {
            ExternalKind::Image { target, .. } => target,
            ExternalKind::Diagram { source } => source,
        };
        seen = seen.replace(&format!("{id:?}"), name);
    }
    seen
}

/// A view with the pointer down shows the same as one that gets nothing but the
/// inputs from before.
#[test]
fn a_held_view_is_as_before() {
    let modes = prop::sample::select(vec![Live, Live, Preview, Source]);
    let one = || prop::collection::vec(acts(), 0..8);
    let input = (any_page(20), modes, one(), any::<bool>(), one());
    let run = runner(0x6a_0061, 500).run(&input, |(text, mode, first, is_known, second)| {
        let new = || Pane::with(&Rc::new(RefCell::new(resources())), &text, mode, 80.0, 60.0);
        let mut both = [new(), new()];
        for pane in &mut both {
            pane.update(Scroll::Keep);
            for one in &first {
                if !matches!(one, Act::Pointer(_)) {
                    let scroll = act(pane, one);
                    pane.update(scroll);
                }
            }
            if is_known {
                pane.finish();
            }
            // Every preview has its turn before the press.
            pane.pause = 100;
            pane.update(Scroll::Keep);
        }
        let [held, free] = &mut both;
        prop_assert_eq!(named(held), named(free));
        held.is_down = true;
        held.update(Scroll::Keep);
        for one in &second {
            let mut scroll = Scroll::Keep;
            match one {
                Act::Caret(_) | Act::Touch(_) => _ = act(held, one),
                Act::State(which, state) => {
                    let mut res = held.res.borrow_mut();
                    let all = res.externals(held.doc.id());
                    let all: Vec<_> = all.filter(|id| held.view.is_held(*id)).collect();
                    if !all.is_empty() {
                        let _ = res.set_external(all[which.index(all.len())], *state);
                    }
                }
                // Far away the heights are estimates, and then it counts from which
                // line one goes.
                Act::Move(y) if !is_known && y.abs() > held.size.height() => {}
                Act::Move(_) | Act::Around(..) | Act::To(..) | Act::Advance(_) => {
                    act(held, one);
                    scroll = act(free, one);
                }
                _ => {}
            }
            held.update(scroll);
            free.update(scroll);
            held.view.assert_sound();
            prop_assert_eq!(named(held), named(free), "after {:?}", one);
        }
        Ok(())
    });
    run.unwrap();
}

/// A point that is not on the text any more is no reason to move.
#[test]
fn it_scrolls() {
    let text = "x\n\n".repeat(100);
    let mut pane = Pane::new(&text, Live, 300.0, 300.0);
    pane.selections = vec![caret(after(0))];
    pane.update(Scroll::Keep);
    pane.is_down = true;
    let mut place = after(0);
    for i in 1..=10 {
        pane.selections = select(0, place.offset);
        let report = pane.update(by(25.0));
        assert_eq!(report.scroll.offset.y(), 25.0 * i as f32);
        assert_eq!(revealed(&pane), 0..2);
        place = pane.show().hit(point(20.0, 299.0)).at;
    }
    pane.is_down = false;
    pane.selections = select(0, place.offset);
    pane.update(Scroll::Keep);
    assert_eq!(pane.show().revealed().last().unwrap().end, place.offset + 1);
}
