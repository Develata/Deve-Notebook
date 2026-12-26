//! What a view shows, after whatever happened before.

use std::{cell::RefCell, ops::Range, rc::Rc};

use proptest::prelude::*;

use super::pane::{
    Pane, Touches, after, any_page, any_state, any_touches, before, by, caret, offset, point,
    resources,
};
use crate::{
    changes::{Affinity, Pos},
    document::{Document, Edit, TextRevision},
    externals::{ExternalKind, ExternalState},
    frame::{Align, Anchor, Input, Millis, Scroll, Stale, Stamp, UpdateError},
    geometry::{Length, Rect, Size},
    query::{QueryError, Step},
    resources::{Limits, Resources},
    settings::{
        Mode::{self, Live, Preview, Source},
        Type,
    },
    source::tests::runner,
    view::View,
};

/// Paragraphs of one line each: `p0`, an empty line, `p1`, ….
fn paragraphs(count: usize) -> String {
    let all: Vec<String> = (0..count).map(|i| format!("p{i}")).collect();
    all.join("\n\n")
}

/// The lines with a text, and where they are.
fn tops(pane: &Pane) -> Vec<(String, f32)> {
    let lines = pane.screen().into_iter();
    lines
        .filter(|l| !l.0.is_empty())
        .map(|l| (l.0, l.1.y))
        .collect()
}

fn find(pane: &Pane, text: &str) -> Pos {
    after(pane.doc.text().find(text).unwrap())
}

fn to(at: Pos, align: Align) -> Scroll {
    Scroll::To { at, align }
}

/// B1.
#[test]
fn a_stamp_says_what_an_answer_is_good_for() {
    let mut a = Pane::new("alpha", Live, 100.0, 50.0);
    let b = Pane::with(&a.res, "beta", Live, 100.0, 50.0);
    assert_eq!(a.view.stamp(), None);
    let first = a.update(Scroll::Keep).stamp;
    assert_eq!(first.document(), a.doc.id());
    assert_eq!(first.revision(), a.doc.revision());
    let input = Input {
        now: Millis(0),
        pointer_down: false,
        revision: b.doc.revision(),
        settings: &b.settings,
        viewport: b.size,
        scroll: Scroll::Keep,
        selections: &[],
        reveal: &[],
    };
    let mut res = resources();
    let refused = a.view.update(&b.doc, &mut res, &input);
    assert_eq!(refused, Err(UpdateError::Stale(Stale::Document)));
    assert_eq!(a.view.stamp(), Some(&first));
    let stale = |view: &View, doc: &Document, stamp: &Stamp| view.layout(doc, stamp).err();
    assert_eq!(stale(&a.view, &b.doc, &first), Some(Stale::Document));
    assert_eq!(stale(&b.view, &b.doc, &first), Some(Stale::Document));
    assert_eq!(a.view.follow(&b.doc), Err(Stale::Document));
    let advanced = a.view.advance(&b.doc, &mut res, 1);
    assert_eq!(advanced, Err(Stale::Document));

    // Nothing new, nothing to ask again.
    assert_eq!(a.update(Scroll::Keep).stamp, first);
    assert_eq!(a.view.work(), 1);
    a.size = Size::new(100.0, 60.0).unwrap();
    let second = a.update(Scroll::Keep).stamp;
    assert!(second.generation() > first.generation());
    let have = second.generation();
    let generation = Stale::Generation { have };
    assert_eq!(stale(&a.view, &a.doc, &first), Some(generation));

    a.edit(0..0, "x");
    let have = TextRevision(2);
    let revision = Stale::Revision { have };
    assert_eq!(stale(&a.view, &a.doc, &second), Some(revision));
    assert_eq!(a.view.advance(&a.doc, &mut res, 1), Err(revision));
    let refused = a.view.update(&a.doc, &mut res, &input);
    assert_eq!(refused, Err(UpdateError::Stale(revision)));
    let third = a.update(Scroll::Keep).stamp;
    assert_eq!(stale(&a.view, &a.doc, &second), Some(revision));
    assert_eq!(stale(&a.view, &a.doc, &third), None);

    let mut right = View::new(&a.doc);
    assert_eq!(stale(&right, &a.doc, &third), Some(Stale::View));
    let advanced = right.advance(&a.doc, &mut res, 1);
    assert_eq!(advanced, Err(Stale::NoLayout));
    assert_eq!(a.view.follow(&a.doc), Ok(Anchor::Kept));
    assert_eq!(stale(&a.view, &a.doc, &third), Some(Stale::NoLayout));
    assert_eq!(a.view.stamp(), None);
}

/// B2.
#[test]
fn a_view_follows_the_edits_and_not_the_texts() {
    for (edit, first) in [(0, 50), (100, 50)] {
        // Rows of two letters, 20 high. The first one on screen begins at 50.
        let mut pane = Pane::new(&"a".repeat(100), Live, 30.0, 40.0);
        pane.update(to(after(50), Align::Start));
        assert_eq!(pane.show().lines().next().unwrap().range, 50..52);
        pane.edit(edit..edit, "a");
        assert_eq!(pane.update(Scroll::Keep).anchor, Anchor::Kept);
        assert_eq!(pane.show().lines().next().unwrap().range.start, first);
        assert_eq!(pane.view.held(), 1);
    }

    let mut pane = Pane::new(&paragraphs(40), Live, 100.0, 60.0);
    let there = find(&pane, "p20");
    pane.selections = vec![caret(there)];
    pane.update(to(there, Align::Center));
    let y = pane.y("p20");
    for _ in 0..5 {
        pane.edit(0..0, "ab\n\n");
    }
    // The host has the new place of the caret, and the view finds it as well.
    assert_eq!(pane.update(Scroll::Keep).anchor, Anchor::Kept);
    assert_eq!(pane.y("p20"), y);
    // More edits than are kept.
    let replace = |pane: &mut Pane| {
        for _ in 0..8200 {
            let from = pane.doc.revision();
            let edit = Edit {
                range: 0..1,
                text: "a",
            };
            let next = TextRevision(from.0 + 1);
            pane.doc.edit(from, next, &[edit]).unwrap();
        }
    };
    replace(&mut pane);
    assert_eq!(pane.update(Scroll::Keep).anchor, Anchor::Reset);
    assert_eq!(pane.y("p20"), y);
    // What is left of the text is shown, and no offset is out of it.
    replace(&mut pane);
    let len = pane.doc.text().len();
    pane.selections = vec![];
    pane.edit(1..len, "é");
    assert_eq!(pane.update(Scroll::Keep).anchor, Anchor::Reset);
    assert_eq!(tops(&pane), [("aé".to_owned(), 0.0)]);
}

/// B6.
#[test]
fn a_far_place_is_said_to_be_missing_and_can_be_prepared() {
    let text = paragraphs(200) + " $x$";
    let mut pane = Pane::new(&text, Live, 100.0, 60.0);
    let stamp = pane.update(Scroll::Keep).stamp;
    let end = before(text.len());
    let seen = pane.screen();
    let missing = pane.show().beside(end, Affinity::Before);
    let Err(QueryError::NotLaidOut(need)) = missing else {
        panic!("nothing is known about this block");
    };
    let work = pane.view.work();
    let res = &mut resources();
    pane.view.prepare(&pane.doc, res, &need).unwrap();
    assert_eq!(pane.view.work(), work + 1);
    assert_eq!(pane.view.stamp(), Some(&stamp));
    let formula = pane.show().beside(end, Affinity::Before);
    let formula = formula.unwrap().unwrap();
    assert_eq!(formula.range, text.len() - 3..text.len());
    assert_eq!(pane.show().beside(end, Affinity::After), Ok(None));
    let caret = pane.show().caret(end).unwrap();
    assert!(!caret.exact && caret.rect.y > 1000.0);
    assert_eq!(pane.screen(), seen);
    // The same again costs nothing, and after a change it is refused.
    assert_eq!(pane.view.prepare(&pane.doc, res, &need), Ok(()));
    assert_eq!(pane.view.work(), work + 1);
    let have = pane.update(by(1.0)).stamp.generation();
    let stale = pane.view.prepare(&pane.doc, res, &need);
    assert_eq!(stale, Err(Stale::Generation { have }));
}

#[test]
fn a_view_moves_by_what_it_is_told() {
    // Lines at 0, 20, 40, …; the paragraphs at 0, 40, 80, ….
    let mut pane = Pane::new(&paragraphs(50), Live, 100.0, 100.0);
    let report = pane.update(Scroll::Keep);
    assert_eq!(report.scroll.content.width(), 100.0);
    assert_eq!(report.scroll.content.height(), 99.0 * 20.0);
    assert_eq!(report.scroll.offset, point(0.0, 0.0));
    let line = |text: &str, y: f32| (text.to_owned(), y);
    let want = [line("p0", 0.0), line("p1", 40.0), line("p2", 80.0)];
    assert_eq!(tops(&pane), want);

    let report = pane.update(by(30.5));
    assert_eq!(report.scroll.offset, point(0.0, 30.5));
    let want = [line("p1", 9.5), line("p2", 49.5), line("p3", 89.5)];
    assert_eq!(tops(&pane), want);
    // Not beyond the ends.
    let mut offset = |y| pane.update(by(y)).scroll.offset;
    assert_eq!(offset(-1e30), point(0.0, 0.0));
    assert_eq!(offset(f32::MAX), point(0.0, 1880.0));
    assert_eq!(offset(-f32::MAX), point(0.0, 0.0));

    let there = find(&pane, "p20");
    let edges = [
        (Align::Start, 0.0),
        (Align::Center, 40.0),
        (Align::End, 80.0),
    ];
    for (align, y) in edges {
        pane.update(to(there, align));
        assert_eq!(pane.y("p20"), y);
    }
    // The nearest edge, and no movement for a line that is on screen.
    let near = [
        ("p19", 40.0),
        ("p21", 80.0),
        ("p10", 0.0),
        ("p11", 40.0),
        ("p30", 80.0),
    ];
    for (text, y) in near {
        pane.update(to(find(&pane, text), Align::Nearest));
        assert_eq!(pane.y(text), y, "{text}");
    }
    // A line that is on screen in part is brought there as a whole.
    pane.update(to(there, Align::Start));
    pane.update(by(5.0));
    assert_eq!(pane.y("p20"), -5.0);
    pane.update(to(there, Align::Nearest));
    assert_eq!(pane.y("p20"), 0.0);
}

/// Of a block that is on screen in part, only the lines that are there.
#[test]
fn a_long_block_shows_the_lines_on_screen() {
    let text: Vec<_> = (0..40).map(|i| format!("l{i}")).collect();
    let mut pane = Pane::new(&text.join("\n"), Live, 100.0, 100.0);
    pane.update(Scroll::Keep);
    let names = |pane: &Pane| tops(pane).into_iter().map(|l| l.0).collect::<Vec<_>>();
    assert_eq!(names(&pane), ["l0", "l1", "l2", "l3", "l4"]);
    pane.update(by(210.0));
    assert_eq!(names(&pane), ["l10", "l11", "l12", "l13", "l14", "l15"]);
    assert_eq!(pane.y("l10"), -10.0);
}

/// The estimate of a block above the screen can be wrong by any amount.
#[test]
fn the_nearest_edge_is_that_of_the_layout_and_not_of_the_estimate() {
    let long = "a\\\n".repeat(50) + "b";
    let formula = "$\\rule{1em}{90em}$";
    let text = format!("{formula}\n\n{long}\n\n{}", paragraphs(30));
    let mut pane = Pane::new(&text, Live, 100.0, 100.0);
    pane.update(to(find(&pane, "p10"), Align::Start));
    pane.update(to(before(formula.len()), Align::Nearest));
    let line = pane.show().line(after(0)).unwrap();
    assert_eq!(line.rect.y, 0.0);
    assert!(line.rect.height > 800.0);
}

#[test]
fn a_zoom_keeps_what_is_under_the_point() {
    let mut pane = Pane::new(&paragraphs(50), Live, 100.0, 100.0);
    pane.update(to(find(&pane, "p20"), Align::Center));
    assert_eq!(pane.y("p20"), 40.0);
    // A quarter of the line is above the point.
    let twice = Type::new("Text", 20.0, 40.0, 400).unwrap();
    pane.settings.metrics.text = twice;
    pane.update(Scroll::Around(point(20.0, 45.0)));
    assert_eq!(pane.y("p20"), 35.0);
    pane.update(Scroll::Around(point(f32::MAX, f32::MAX)));
    pane.update(Scroll::Around(point(-f32::MAX, -f32::MAX)));
    assert_eq!(pane.y("p20"), 35.0);
}

/// The line of the caret stays while it is on screen, else the first one.
#[test]
fn one_line_stays_while_the_others_change() {
    let change = (0usize..60, 0usize..60, 0usize..9);
    let input = (any::<bool>(), prop::collection::vec(change, 1..8));
    let run = runner(0x6a_0041, 300).run(&input, |(has_caret, changes)| {
        let mut pane = Pane::new(&paragraphs(60), Live, 60.0, 100.0);
        let there = find(&pane, "p30");
        if has_caret {
            pane.selections = vec![caret(there)];
        }
        let align = if has_caret {
            Align::Center
        } else {
            Align::Start
        };
        pane.update(to(there, align));
        pane.update(by(3.0));
        let y = pane.y("p30");
        for (one, words, blocks) in changes {
            if one != 30 {
                // Behind the name, so that each paragraph keeps its own.
                let name = format!("p{one}");
                let at = pane.doc.text().find(&name).unwrap() + name.len();
                pane.edit(at..at, &" word".repeat(words));
            } else {
                let res = Rc::clone(&pane.res);
                let res = &mut res.borrow_mut();
                pane.view.advance(&pane.doc, res, blocks).unwrap();
            }
            pane.update(Scroll::Keep);
            prop_assert_eq!(pane.y("p30"), y);
        }
        Ok(())
    });
    run.unwrap();
}

#[test]
fn a_hidden_pane_comes_back_to_its_place() {
    let mut pane = Pane::new(&paragraphs(60), Live, 60.0, 100.0);
    pane.update(to(find(&pane, "p30"), Align::Start));
    pane.update(by(7.0));
    let seen = pane.screen();
    for _ in 0..3 {
        // Together these are more than the document keeps.
        for _ in 0..3000 {
            pane.edit(0..0, "a");
        }
        assert_eq!(pane.view.follow(&pane.doc), Ok(Anchor::Kept));
        assert_eq!(pane.view.held(), 0);
    }
    assert_eq!(pane.update(Scroll::Keep).anchor, Anchor::Kept);
    assert_eq!(pane.screen(), seen);
    // A line that is gone leaves its place to what follows it.
    let (start, end) = (find(&pane, "p30").offset, find(&pane, "p32").offset);
    pane.edit(start..end, "");
    pane.view.follow(&pane.doc).unwrap();
    pane.update(Scroll::Keep);
    assert_eq!(pane.y("p32"), -7.0);
}

/// What a frame costs, in blocks that are laid out.
#[test]
fn a_frame_costs_what_is_on_screen() {
    let mut pane = Pane::new(&paragraphs(50_000), Live, 100.0, 100.0);
    pane.update(Scroll::Keep);
    // One screen and one more, in lines of 20.
    assert_eq!((pane.view.work(), pane.view.held()), (10, 10));
    pane.update(Scroll::Keep);
    assert_eq!(pane.view.work(), 10);
    // Jumps over thousands of blocks, and three screens there.
    let middle = pane.doc.text().len() / 2;
    pane.update(to(after(middle), Align::Start));
    let jump = pane.view.work() - 10;
    assert!(jump <= 16 && pane.view.held() <= 16, "{jump}");
    let work = pane.view.work();
    pane.update(by(400_000.0));
    let jump = pane.view.work() - work;
    assert!(jump <= 17 && pane.view.held() <= 16, "{jump}");
    // A line further is one block more.
    let work = pane.view.work();
    pane.update(by(-20.0));
    assert_eq!(pane.view.work(), work + 1);
    // One letter is one block, and one outside of the screen is none.
    let first = pane.show().lines().next().unwrap().range;
    pane.edit(first.start..first.start, "x");
    pane.update(Scroll::Keep);
    assert_eq!(pane.view.work(), work + 2);
    pane.edit(0..0, "x");
    pane.update(Scroll::Keep);
    assert_eq!(pane.view.work(), work + 2);

    // Blocks that show nothing are passed over at once.
    let text = format!("a\n\n{}b\n", "[a]: b\n".repeat(50_000));
    let mut pane = Pane::new(&text, Preview, 100.0, 100.0);
    pane.update(Scroll::Keep);
    assert_eq!(tops(&pane).len(), 2);
    assert!(pane.view.work() < 10, "{}", pane.view.work());
}

#[test]
fn estimates_become_exact_in_portions() {
    let words = "word ".repeat(30);
    let text = vec![words.trim_end(); 100].join("\n\n");
    let mut pane = Pane::new(&text, Live, 100.0, 100.0);
    let report = pane.update(Scroll::Keep);
    assert!(!report.scroll.exact && report.remaining > 90);
    let res = Rc::clone(&pane.res);
    let mut left = report.remaining;
    while left > 0 {
        let work = pane.view.work();
        let stamp = pane.view.stamp().cloned();
        let progress = pane.view.advance(&pane.doc, &mut res.borrow_mut(), 7);
        let now = progress.unwrap().remaining;
        assert_eq!((left - now) as u64, pane.view.work() - work);
        assert!(now == left.saturating_sub(7));
        assert_eq!(pane.view.stamp().cloned(), stamp);
        left = now;
        if left.is_multiple_of(2) {
            assert_eq!(pane.update(Scroll::Keep).remaining, left);
        }
    }
    let report = pane.update(Scroll::Keep);
    assert!(report.scroll.exact && report.remaining == 0);
    // Three words of 20 with their blanks are 67.5 wide, and a fourth has no
    // place in 80.
    let height = 100.0 * 10.0 * 20.0 + 99.0 * 20.0;
    assert_eq!(report.scroll.content.height(), height);
    let work = pane.view.work();
    let none = pane.view.advance(&pane.doc, &mut res.borrow_mut(), 7);
    assert_eq!(none.unwrap().remaining, 0);
    assert_eq!(pane.view.work(), work);
}

#[test]
fn an_offset_that_is_none_is_refused_and_nothing_changes() {
    let mut pane = Pane::new("é", Live, 100.0, 50.0);
    let stamp = pane.update(Scroll::Keep).stamp;
    let res = Rc::clone(&pane.res);
    let mut refused = |scroll, selections: &[_], reveal: &[_]| {
        let input = Input {
            now: Millis(0),
            pointer_down: false,
            revision: pane.doc.revision(),
            settings: &pane.settings,
            viewport: pane.size,
            scroll,
            selections,
            reveal,
        };
        let refused = pane.view.update(&pane.doc, &mut res.borrow_mut(), &input);
        assert_eq!(pane.view.stamp(), Some(&stamp));
        refused.unwrap_err()
    };
    let at = |offset| UpdateError::Offset { offset };
    assert_eq!(refused(to(after(1), Align::End), &[], &[]), at(1));
    let selections = [caret(before(2)), caret(before(3))];
    assert_eq!(refused(by(9.0), &selections, &[]), at(3));
    assert_eq!(refused(by(9.0), &[], &[0..2, 0..1]), at(1));
    let backwards = Range { start: 2, end: 0 };
    let refused = refused(by(9.0), &[], &[0..2, backwards]);
    assert_eq!(refused, UpdateError::Backwards { index: 1 });
}

/// With nothing to draw with and nowhere to draw.
#[test]
fn no_fonts_and_no_room() {
    let limits = Limits::default();
    let none = Resources::new(Vec::new(), limits).unwrap();
    let none = Rc::new(RefCell::new(none));
    let text = "# a中\n\n- $x^2$ word\n\n$$\\frac{a}{b}$$\n\n> אב c\n";
    let most = 65_536.0;
    for size in [(0.0, 0.0), (0.0, 50.0), (50.0, 0.0), (most, most)] {
        for mode in [Live, Preview, Source] {
            let mut pane = Pane::with(&none, text, mode, size.0, size.1);
            pane.settings.metrics.space = Length::new(most).unwrap();
            for _ in 0..4 {
                pane.update(by(10.0));
                let hit = pane.show().hit(point(0.0, 0.0)).at;
                assert_eq!(pane.show().snap(hit), Ok(hit));
            }
            pane.finish();
            pane.update(to(before(text.len()), Align::Nearest));
        }
    }
}

// ---- After anything, a view is as a new one ----

#[derive(Clone, Debug)]
pub(super) enum Act {
    Edit(f64, f64, String),
    /// At the head of the main selection.
    Type(&'static str),
    Move(f32),
    To(f64, Affinity, Align),
    Around(f32, f32),
    Size(f32, f32),
    Mode(Mode),
    Letters(f32),
    Caret(Option<f64>),
    Touch(Touches),
    State(prop::sample::Index, ExternalState),
    Advance(usize),
    Pause(u64),
    Pointer(bool),
    Follow,
}

pub(super) fn acts() -> impl Strategy<Value = Act> {
    let align = vec![Align::Start, Align::Center, Align::End, Align::Nearest];
    let to = (
        0.0..1.0f64,
        prop::sample::select(vec![Affinity::Before, Affinity::After]),
        prop::sample::select(align),
    );
    let around = (-10.0..100.0f32, -10.0..100.0f32);
    let size = (0.0..150.0f32, 0.0..90.0f32);
    let mode = prop::sample::select(vec![Live, Preview, Source]);
    let typed = vec!["x", "+y", "$", "$$", "\\", "\\foo ", " ", "\n", "|", "*"];
    prop_oneof![
        4 => (0.0..1.0f64, 0.0..0.3f64, any_page(4)).prop_map(|(a, l, t)| Act::Edit(a, l, t)),
        4 => prop::sample::select(typed).prop_map(Act::Type),
        3 => (-150.0..150.0f32).prop_map(Act::Move),
        2 => to.prop_map(|(at, side, align)| Act::To(at, side, align)),
        1 => around.prop_map(|(x, y)| Act::Around(x, y)),
        1 => size.prop_map(|(w, h)| Act::Size(w, h)),
        1 => mode.prop_map(Act::Mode),
        1 => (5.0..30.0f32).prop_map(Act::Letters),
        2 => prop::option::of(0.0..1.0f64).prop_map(Act::Caret),
        2 => any_touches().prop_map(Act::Touch),
        2 => (any::<prop::sample::Index>(), any_state()).prop_map(|(i, s)| Act::State(i, s)),
        1 => (0usize..5).prop_map(Act::Advance),
        2 => prop::sample::select(vec![0, 30, 99, 100, 1_000]).prop_map(Act::Pause),
        4 => any::<bool>().prop_map(Act::Pointer),
        1 => Just(Act::Follow),
    ]
}

pub(super) fn act(pane: &mut Pane, act: &Act) -> Scroll {
    let text = pane.doc.text().to_owned();
    let at = |part: f64| offset(&text, part);
    match act {
        Act::Edit(start, len, new) => {
            pane.edit(at(*start)..at((start + len).min(0.999)), new);
        }
        Act::Type(new) => {
            if let Some(main) = pane.selections.first() {
                let at = main.head.offset;
                pane.edit(at..at, new);
            }
        }
        Act::Move(y) => return by(*y),
        Act::To(part, affinity, align) => {
            let (offset, affinity) = (at(*part), *affinity);
            return to(Pos { offset, affinity }, *align);
        }
        Act::Around(x, y) => return Scroll::Around(point(*x, *y)),
        Act::Size(width, height) => pane.size = Size::new(*width, *height).unwrap(),
        Act::Mode(mode) => pane.settings.mode = *mode,
        Act::Letters(size) => {
            let text = Type::new("Text", *size, 2.0 * size, 400).unwrap();
            pane.settings.metrics.text = text;
        }
        Act::Caret(part) => {
            let carets = part.iter().map(|part| caret(after(at(*part))));
            pane.selections = carets.collect();
        }
        Act::Touch(touches) => pane.touch(touches),
        Act::State(which, state) => {
            let mut res = pane.res.borrow_mut();
            let all: Vec<_> = res.externals(pane.doc.id()).collect();
            if !all.is_empty() {
                // Some may not be loaded.
                let _ = res.set_external(all[which.index(all.len())], *state);
            }
        }
        Act::Advance(blocks) => {
            let res = Rc::clone(&pane.res);
            let res = &mut res.borrow_mut();
            pane.view.advance(&pane.doc, res, *blocks).unwrap();
        }
        Act::Pause(pause) => pane.pause = *pause,
        Act::Pointer(is_down) => pane.is_down = *is_down,
        Act::Follow => {
            pane.view.follow(&pane.doc).unwrap();
        }
    }
    Scroll::Keep
}

/// All that is on screen, as text.
pub(super) fn seen(pane: &Pane) -> String {
    let layout = pane.show();
    let lines: Vec<_> = layout.lines().collect();
    let links: Vec<_> = layout.links().collect();
    let mut rects: Vec<Rect> = Vec::new();
    let all = 0..pane.doc.text().len();
    layout.rects(all, &mut rects).unwrap();
    let (wide, high) = (pane.size.width() / 7.0, pane.size.height() / 7.0);
    let points = (0..64).map(|i| point((i % 8) as f32 * wide, (i / 8) as f32 * high));
    let hits: Vec<_> = points.map(|at| layout.hit(at)).collect();
    let carets: Vec<_> = hits.iter().map(|h| layout.caret(h.at)).collect();
    let carets = carets.iter().map(|c| c.as_ref().map(|c| (c.rect, c.x)));
    let carets: Vec<_> = carets.collect();
    // On which side the float stands depends on where it was.
    let float = layout.float();
    let float = float.map(|f| (f.range, f.state, f.rect.width, f.rect.height));
    let previews = (layout.companion(), float);
    let revealed = layout.revealed();
    format!("{lines:#?} {links:?} {rects:?} {hits:?} {carets:?} {previews:?} {revealed:?}")
}

fn a_view_is_as_a_new_one(seed: u64, cases: u32) {
    let res = Rc::new(RefCell::new(resources()));
    let modes = prop::sample::select(vec![Live, Preview, Source]);
    // Some come together, before one update.
    let all = prop::collection::vec((acts(), prop::bool::weighted(0.2)), 1..10);
    let run = runner(seed, cases).run(&(any_page(20), modes, all), |(text, mode, all)| {
        let mut pane = Pane::with(&res, &text, mode, 80.0, 60.0);

        let mut last = pane.update(Scroll::Keep).stamp;
        let mut shown = seen(&pane);
        for (i, (one, goes_on)) in all.iter().enumerate() {
            let scroll = act(&mut pane, one);
            pane.view.assert_sound();
            // A place to scroll to is one of this text, and `advance` needs an update
            // after an edit.
            let next = all.get(i + 1).map(|next| &next.0);
            let can_go_on = next.is_some_and(|next| !matches!(next, Act::Advance(_)));
            if *goes_on && can_go_on && scroll == Scroll::Keep {
                continue;
            }
            let mut report = pane.update(scroll);
            pane.view.assert_sound();
            let mut now = seen(&pane);
            // Only what the text shows is asked for.
            for id in &report.wanted {
                let (res, text) = (pane.res.borrow(), pane.doc.text());
                let is_literal = !text.contains(['\\', '&']);
                let is_there = match res.external(*id).unwrap().kind {
                    ExternalKind::Image { target, .. } => !is_literal || text.contains(target),
                    ExternalKind::Diagram { .. } => text.contains("mermaid"),
                };
                prop_assert!(is_there && pane.settings.mode != Source, "{:?}", one);
            }
            // The same name for the same answers.
            let is_same = report.stamp == last;
            prop_assert!(!is_same || now == shown, "{:?}", one);
            if report.next_update.is_some() {
                // Then every preview has its turn, and nothing is late.
                let pause = std::mem::replace(&mut pane.pause, 100);
                let old = report.stamp;
                report = pane.update(Scroll::Keep);
                pane.view.assert_sound();
                let next = seen(&pane);
                prop_assert!(report.stamp != old || next == now, "{:?}", one);
                now = next;
                pane.pause = pause;
            }
            prop_assert_eq!(report.next_update, None);
            // The previews are within the text area.
            let width = (pane.size.width() - 20.0).clamp(0.0, 400.0);
            let left = (pane.size.width() - width) / 2.0;
            let previews = [pane.show().companion(), pane.show().float()];
            for rect in previews.into_iter().flatten().map(|one| one.rect) {
                let is_in = rect.x > left - 0.01 && rect.x + rect.width < left + width + 0.01;
                prop_assert!(is_in, "{:?}", rect);
            }
            if pane.is_down {
                // It shows what was before the press, and again the same for
                // nothing.
                let work = pane.view.work();
                let again = pane.update(Scroll::Keep).stamp;
                prop_assert_eq!(&again, &report.stamp, "after {:?}", one);
                prop_assert_eq!(pane.view.work(), work);
                (last, shown) = (report.stamp, now);
                continue;
            }
            let scroll = report.scroll;
            let high = scroll.content.height().max(pane.size.height());
            let bottom = scroll.offset.y() + pane.size.height();
            let is_within = bottom <= high + 1.0 / 64.0 && scroll.offset.y() >= 0.0;
            prop_assert!(is_within);

            let mut new = Pane {
                view: pane.view.again(&pane.doc),
                doc: super::document(""),
                res: Rc::clone(&res),
                settings: pane.settings.clone(),
                size: pane.size,
                selections: pane.selections.clone(),
                reveal: pane.reveal.clone(),
                is_down: false,
                now: pane.now,
                pause: pane.pause,
            };
            std::mem::swap(&mut new.doc, &mut pane.doc);
            new.update(Scroll::Keep);
            if pane.view.is_past() {
                std::mem::swap(&mut new.doc, &mut pane.doc);
                (last, shown) = (report.stamp, now);
                continue;
            }
            prop_assert_eq!(&seen(&new), &now, "after {:?}", one);
            prop_assert_eq!(new.view.held(), pane.view.held());
            // What is known is right. What is not is the estimate, or a height with
            // other numbers or parts.
            let guesses = new.view.heights().clone();
            new.finish();
            new.update(Scroll::Keep);
            prop_assert_eq!(&seen(&new), &now, "all known, after {:?}", one);
            for block in 0..guesses.len() {
                let height = pane.view.heights().get(block);
                let exact = new.view.heights().get(block);
                let is_right = height == exact
                    || height == guesses.get(block)
                    || height.guesses > 0 && exact.height > 0;
                prop_assert!(is_right, "{:?} {:?} {:?}", block, height, exact);
            }
            std::mem::swap(&mut new.doc, &mut pane.doc);

            // Again the same, for nothing.
            let work = pane.view.work();
            let again = pane.update(Scroll::Keep).stamp;
            prop_assert_eq!(&again, &report.stamp, "after {:?}", one);
            prop_assert_eq!(pane.view.work(), work);
            (last, shown) = (report.stamp, now);
        }
        Ok(())
    });
    run.unwrap();
}

#[test]
fn as_new() {
    a_view_is_as_a_new_one(0x6a_0042, 1_000);
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_as_new() {
    a_view_is_as_a_new_one(0x6a_1042, 100_000);
}

// ---- A small screen answers as a large one ----

fn a_far_place_has_the_same_answers(seed: u64, cases: u32) {
    let res = Rc::new(RefCell::new(resources()));
    let modes = prop::sample::select(vec![Live, Preview, Source]);
    let steps = prop::sample::select(vec![
        None,
        Some(Step::Next),
        Some(Step::Previous),
        Some(Step::Left),
        Some(Step::Right),
        Some(Step::Up { x: 11.0 }),
        Some(Step::Down { x: 11.0 }),
        Some(Step::LineStart),
        Some(Step::LineEnd),
    ]);
    let asked = prop::collection::vec((0.0..1.0f64, any::<bool>(), steps), 1..12);
    let input = (any_page(24), modes, any_touches(), asked);
    let run = runner(seed, cases).run(&input, |(text, mode, touches, asked)| {
        let mut small = Pane::with(&res, &text, mode, 80.0, 0.0);
        let mut large = Pane::with(&res, &text, mode, 80.0, 60_000.0);
        small.touch(&touches);
        large.touch(&touches);
        let stamp = small.update(Scroll::Keep).stamp;
        large.update(Scroll::Keep);
        let ask = |pane: &Pane, one: &(f64, bool, Option<Step>)| {
            let (part, is_after, step) = *one;
            let at = offset(&text, part);
            let at = if is_after { after(at) } else { before(at) };
            match step {
                Some(step) => pane.show().step(at, step),
                None => pane.show().snap(at),
            }
        };
        let passage = |pane: &Pane, one: &(f64, bool, Option<Step>)| {
            let at = offset(&text, one.0);
            let at = if one.1 { after(at) } else { before(at) };
            let passage = pane.show().passage(at)?;
            let places = passage.places(0..passage.text.len());
            Ok::<_, QueryError>((passage.text.to_owned(), passage.at, places))
        };
        let first: Vec<_> = asked.iter().map(|one| ask(&small, one)).collect();
        for one in &asked {
            // The text around a place is there as soon as the place is.
            let bare = (one.0, one.1, None);
            prop_assert_eq!(passage(&small, one).err(), ask(&small, &bare).err());
            if let Err(QueryError::NotLaidOut(need)) = ask(&small, one) {
                let res = &mut res.borrow_mut();
                small.view.prepare(&small.doc, res, &need).unwrap();
            }
            prop_assert_eq!(small.view.stamp(), Some(&stamp));
            prop_assert_eq!(ask(&small, one), ask(&large, one), "{:?}", one);
            if let Ok(shown) = passage(&small, one) {
                prop_assert_eq!(shown, passage(&large, one).unwrap());
            }
            // An answer stays, and only a missing one can come.
            for (one, answer) in asked.iter().zip(&first) {
                let is_missing = matches!(answer, Err(QueryError::NotLaidOut(_)));
                prop_assert!(is_missing || ask(&small, one) == *answer);
            }
        }
        Ok(())
    });
    run.unwrap();
}

#[test]
fn far_places() {
    a_far_place_has_the_same_answers(0x6a_0043, 1_500);
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_far_places() {
    a_far_place_has_the_same_answers(0x6a_1043, 150_000);
}
