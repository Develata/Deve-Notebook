//! Previews: what has one, where it stands, and when it is drawn anew.
//!
//! `R` is a formula that is 20 wide and 30 high.

use std::{cell::RefCell, ops::Range, rc::Rc};

use proptest::prelude::*;

use super::pane::{Pane, after, any_page, any_state, before, caret, offset, point, resources};
use crate::{
    block::length,
    externals::ExternalState,
    frame::{Millis, Report, Scroll, Selection},
    geometry::{Rect, Size},
    preview::PreviewState::{self, Current, Dimmed, Failed, Waiting},
    query::{Hit, ObjectKind, Preview, Step},
    settings::{
        Mode::{self, Live, Source},
        TableSource,
    },
    source::tests::runner,
};

const R: &str = r"\rule{2em}{3em}";

fn pane(text: &str, mode: Mode, width: f32) -> Pane {
    // Beside the text are 10 at either side.
    Pane::new(text, mode, width + 20.0, 1000.0)
}

/// Puts the caret there.
fn go(pane: &mut Pane, at: usize) -> Report {
    pane.selections = vec![caret(after(at))];
    pane.update(Scroll::Keep)
}

fn select(pane: &mut Pane, range: Range<usize>) -> Report {
    pane.selections = vec![Selection {
        anchor: after(range.start),
        head: before(range.end),
    }];
    pane.update(Scroll::Keep)
}

/// The states of the companion and of the float.
fn states(pane: &Pane) -> [Option<PreviewState>; 2] {
    let show = pane.show();
    [show.companion(), show.float()].map(|one| one.map(|one| one.state))
}

fn companion(pane: &Pane) -> Preview {
    pane.show().companion().expect("a companion")
}

fn float(pane: &Pane) -> Preview {
    pane.show().float().expect("a float")
}

fn bottom(rect: Rect) -> f32 {
    rect.y + rect.height
}

/// The rectangle of the line that shows `text`.
fn line(pane: &Pane, text: &str) -> Rect {
    let lines = pane.screen();
    let line = lines.iter().find(|line| line.0 == text);
    line.unwrap_or_else(|| panic!("no {text:?} in {lines:?}")).1
}

// ---- The companion ----

#[test]
fn a_companion_stands_below_the_source_and_has_its_space() {
    let source = format!("$${R}$$");
    let text = format!("a\n{source}\nb\n\nc");
    let mut pane = pane(&text, Live, 200.0);
    pane.update(Scroll::Keep);
    let formula = line(&pane, "\u{fffc}");
    let (b, c) = (pane.y("b"), pane.y("c"));
    assert_eq!(states(&pane), [None, None]);
    for at in [2, 9, 2 + source.len()] {
        go(&mut pane, at);
        let own = companion(&pane);
        assert_eq!(own.state, Current);
        assert_eq!(own.range, 2..2 + source.len());
        // The place of the formula is now that of the source and of the preview.
        let line = line(&pane, &source);
        assert_eq!(own.rect.y, bottom(line));
        assert_eq!((own.rect.x, own.rect.width), (10.0, 200.0));
        assert_eq!(own.rect.height, formula.height);
        assert_eq!(pane.y("b"), bottom(own.rect));
        assert_eq!(pane.y("b") - b, pane.y("c") - c);
        assert_eq!(pane.y("b") - b, line.height);
    }
    // Beside it is another line.
    for at in [1, 3 + source.len()] {
        go(&mut pane, at);
        assert_eq!(states(&pane), [None, None]);
    }
}

/// Of the containers only the indentation is there, and their bars go on beside
/// it.
#[test]
fn a_companion_has_no_bullet() {
    for text in [
        format!("> - ```math\n>   {R}\n>   ```\n\nb"),
        format!("> - $${R}$$\n\nb"),
        format!("> - ```mermaid\n>   {R}\n>   ```\n\nb"),
    ] {
        let mut pane = pane(&text, Live, 200.0);
        go(&mut pane, 14);
        let own = companion(&pane);
        assert_eq!((own.rect.x, own.rect.width), (50.0, 160.0));
        let picture = pane.view.companion().unwrap().0;
        assert!(picture.last().frames.is_empty(), "{text}");
        assert!(picture.last().number.rows.is_empty());
        let block = pane.view.laid(0).unwrap();
        let bar = block.frames.iter().map(|frame| frame.height).max();
        assert_eq!(bar, Some(block.height));
    }
}

#[test]
fn a_fence_has_its_companion_below_the_panel() {
    let text = "```mermaid\nx\n```\n\nb";
    let mut pane = pane(text, Live, 200.0);
    let report = go(&mut pane, 11);
    assert_eq!(states(&pane), [Some(Waiting), None]);
    assert!(!report.scroll.exact && report.next_update.is_none());
    let [id] = report.wanted[..] else {
        panic!("{report:?}");
    };
    let own = companion(&pane);
    assert_eq!(own.range, 0..16);
    // Three lines of 16 and the padding of the panel.
    assert_eq!(own.rect.y, 56.0);
    assert_eq!(pane.view.laid(0).unwrap().frames[0].height, 56 * 64);
    assert!(own.rect.height > 30.0);
    let empty = pane.y("b") - bottom(own.rect);

    let size = Size::new(80.0, 100.0).unwrap();
    let state = ExternalState::Ready { size };
    pane.res.borrow_mut().set_external(id, state).unwrap();
    let report = pane.update(Scroll::Keep);
    assert!(report.scroll.exact && report.wanted.is_empty());
    assert_eq!(states(&pane), [Some(Current), None]);
    assert!(companion(&pane).rect.height > 100.0);
    assert_eq!(pane.y("b") - bottom(companion(&pane).rect), empty);
    // It is in the middle, and names itself.
    let hit = pane.show().hit(point(110.0, 100.0));
    assert_eq!(hit.object.unwrap().kind, ObjectKind::Diagram(id));
    assert!(pane.show().hit(point(65.0, 100.0)).object.is_none());

    for (state, want) in [
        (ExternalState::Loading, Some(Waiting)),
        (ExternalState::Failed, Some(Dimmed)),
        (ExternalState::Blocked, None),
        (ExternalState::Failed, Some(Failed)),
    ] {
        pane.res.borrow_mut().set_external(id, state).unwrap();
        pane.update(Scroll::Keep);
        assert_eq!(states(&pane), [want, None], "{state:?}");
    }
    // A mark is one line high.
    assert_eq!(companion(&pane).rect.height, 20.0);
}

/// A selection that goes on behind the block is not inside of it.
#[test]
fn a_selection_over_blocks_has_no_companion() {
    let mut pane = pane("```mermaid\nx\n```\n\nb", Live, 200.0);
    select(&mut pane, 11..16);
    assert_eq!(states(&pane), [Some(Waiting), None]);
    select(&mut pane, 11..19);
    assert_eq!(states(&pane), [None, None]);
}

/// Its diagram is on screen, and so the host loads it before what is not.
#[test]
fn the_diagram_of_a_companion_comes_first() {
    let many = "x\n\n".repeat(5);
    let text = format!("![a](a.png)\n\n{many}```mermaid\ny\n```\n");
    let mut pane = pane(&text, Live, 200.0);
    pane.size = Size::new(220.0, 200.0).unwrap();
    let a = pane.update(Scroll::Keep).wanted[0];
    let at = text.find('y').unwrap();
    pane.selections = vec![caret(after(at))];
    let report = pane.update(super::pane::by(1.0e6));
    assert_eq!((report.wanted.len(), report.wanted[1]), (2, a));
}

/// An edit before the block moves it with its room, and lays out nothing of it.
#[test]
fn a_companion_that_moves_is_not_laid_out_again() {
    let mut pane = pane("a\n\n$$x$$\n\nb", Live, 200.0);
    go(&mut pane, 4);
    let work = pane.view.work();
    pane.edit(0..1, "x\n\ny");
    pane.update(Scroll::Keep);
    assert_eq!(states(&pane), [Some(Current), None]);
    assert_eq!(pane.view.work(), work + 3);
}

/// The stamp names all answers, and this one changes without anything else.
#[test]
fn a_float_that_is_drawn_late_is_news() {
    let mut pane = pane("$x$ a", Live, 200.0);
    pane.pause = 0;
    pane.now = Millis(1_000);
    go(&mut pane, 2);
    pane.now.0 += 10;
    pane.edit(2..2, "y");
    let old = pane.update(Scroll::Keep);
    assert_eq!(states(&pane), [None, Some(Waiting)]);
    pane.now = old.next_update.unwrap();
    let new = pane.update(Scroll::Keep);
    assert_eq!(states(&pane), [None, Some(Current)]);
    assert_ne!(old.stamp, new.stamp);
}

/// A source that shows nothing ends the picture before it, also if only the host
/// can say so.
#[test]
fn a_blocked_diagram_forgets_the_last_picture() {
    let mut pane = pane("```mermaid\na\n```\n\nb", Live, 200.0);
    let state = |pane: &Pane, id, state| pane.res.borrow_mut().set_external(id, state).unwrap();
    let size = Size::new(50.0, 100.0).unwrap();
    let first = go(&mut pane, 11).wanted[0];
    let room = companion(&pane).rect.height;
    state(&pane, first, ExternalState::Ready { size });
    pane.update(Scroll::Keep);
    let height = companion(&pane).rect.height;
    assert!(height > room);
    pane.edit(11..11, "x");
    let second = pane.update(Scroll::Keep).wanted[0];
    assert_eq!(companion(&pane).rect.height, height);
    state(&pane, second, ExternalState::Blocked);
    pane.update(Scroll::Keep);
    assert_eq!(states(&pane), [None, None]);
    pane.edit(11..11, "y");
    pane.update(Scroll::Keep);
    let own = companion(&pane);
    assert_eq!((own.state, own.rect.height), (Waiting, room));

    // The same if the source is newer than the answer.
    let third = pane.update(Scroll::Keep).wanted[0];
    state(&pane, third, ExternalState::Ready { size });
    pane.update(Scroll::Keep);
    pane.edit(11..11, "z");
    let fourth = pane.update(Scroll::Keep).wanted[0];
    pane.pause = 10;
    pane.edit(11..11, "z");
    pane.update(Scroll::Keep);
    assert_eq!(companion(&pane).rect.height, height);
    state(&pane, fourth, ExternalState::Blocked);
    pane.update(Scroll::Keep);
    assert_eq!(states(&pane), [None, None]);
    pane.pause = 100;
    pane.update(Scroll::Keep);
    let own = companion(&pane);
    assert_eq!((own.state, own.rect.height), (Waiting, room));
}

/// The room goes with the companion, also if the block moves at the same time and
/// stays source.
#[test]
fn a_block_without_the_caret_has_no_room() {
    let mut pane = pane("a\n\n$$x$$\n\nb", Live, 200.0);
    pane.reveal.push(3..8);
    go(&mut pane, 4);
    pane.edit(0..1, "c\n\nd");
    go(&mut pane, 0);
    pane.view.assert_sound();
    let mut new = self::pane(pane.doc.text(), Live, 200.0);
    new.reveal = pane.reveal.clone();
    go(&mut new, 0);
    assert_eq!(pane.y("b"), new.y("b"));
}

/// The image of a table is loaded for the companion alone. With another address
/// nobody shows the first one.
#[test]
fn a_companion_lets_go_of_the_one_before() {
    let text = "|![](a.png)|\n|-|\n";
    let mut pane = pane(text, Live, 200.0);
    pane.settings.table = TableSource::Whole;
    let a = go(&mut pane, 6).wanted;
    pane.edit(6..6, "b");
    let b = pane.update(Scroll::Keep).wanted;
    assert_eq!((a.len(), b.len()), (1, 1));
    assert_ne!(a, b);
}

/// In a text area without a width a line from right to left is beside it.
#[test]
fn a_float_is_never_left_of_the_text() {
    let mut pane = pane("\u{5d0}\u{5d1}$x$", Live, 0.0);
    for at in 4..7 {
        go(&mut pane, at);
        assert_eq!(float(&pane).rect.x, 10.0);
    }
}

/// Another place in it is the place in the source that it shows. Its links and
/// images are there, and no other question leads into it.
#[test]
fn a_companion_can_be_asked() {
    let text = "a\n\n|a [b](u)|![](c.png)|\n|-|-|\n|d|$\\href{v}{e}$|\n\nf";
    let mut pane = pane(text, Live, 300.0);
    pane.settings.table = TableSource::Whole;
    let report = go(&mut pane, 4);
    // It shows the source, and its image can still get another size.
    assert_eq!(states(&pane), [Some(Current), None]);
    let own = companion(&pane);
    assert_eq!(report.wanted.len(), 1);
    assert!(!report.scroll.exact);
    let links: Vec<_> = pane.show().links().map(|link| link.target).collect();
    assert_eq!(links, ["u", "v"]);
    let lines: Vec<_> = pane.screen().into_iter().map(|line| line.0).collect();
    assert_eq!(lines.len(), 7);

    // The second band begins below the image, which is 32 above the baseline.
    let hit = |x: f32, y: f32| pane.show().hit(point(10.0 + x, own.rect.y + y));
    let d = text.find('d').unwrap();
    let second = own.rect.height - 12.0;
    assert_eq!(hit(5.0, second).at.offset, d);
    assert_eq!(hit(9.0, second).at.offset, d + 1);
    let first = 32.0;
    assert_eq!(hit(5.0, first).at.offset, text.find("a [").unwrap());
    let link = hit(14.0, first).link.unwrap();
    assert_eq!((link.target, link.range), ("u", 6..12));
    let image = text.find('!').unwrap();
    let object = hit(50.0, first).object.unwrap();
    assert_eq!(object.range, image..image + 10);
    assert_eq!(object.kind, ObjectKind::Image(report.wanted[0]));
    // Up and down pass it by.
    let last = text.find("|d|").unwrap();
    let down = Step::Down { x: 0.0 };
    let next = pane.show().step(after(last), down).unwrap();
    assert_eq!(next.offset, text.find("\n\nf").unwrap() + 1);
    let up = pane.show().step(next, Step::Up { x: 0.0 }).unwrap();
    assert_eq!(up.offset, last);
}

/// B4: with both settings, and the cell with a formula.
#[test]
fn a_table_and_a_formula_in_it() {
    let text = "|a $x^2$ b|c|\n|-|-|\n|1|2|\n";
    let x = text.find("x^2").unwrap();
    for (table, want) in [
        (TableSource::Whole, Some(Current)),
        (TableSource::Cell, None),
    ] {
        let mut pane = pane(text, Live, 300.0);
        pane.settings.table = table;
        let float = Some(Current);
        for at in [x - 1, x, x + 4] {
            go(&mut pane, at);
            assert_eq!(states(&pane), [want, float]);
        }
        select(&mut pane, x..x + 1);
        assert_eq!(states(&pane), [want, float]);
        // From the formula to the text beside it, in the same cell.
        select(&mut pane, x..x + 6);
        assert_eq!(states(&pane), [want, None]);
        // From cell to cell.
        select(&mut pane, x..text.find('c').unwrap() + 1);
        assert_eq!(states(&pane), [None, None]);
    }
}

/// A caret between the cells.
#[test]
fn a_caret_is_inside_of_a_table_anywhere() {
    let text = "| a |\n|---|\n| 1 |\n\nb";
    let mut pane = pane(text, Live, 300.0);
    pane.settings.table = TableSource::Whole;
    let y = {
        go(&mut pane, 2);
        pane.y("b")
    };
    for at in 0..text.len() - 3 {
        go(&mut pane, at);
        assert_eq!((states(&pane), pane.y("b")), ([Some(Current), None], y));
    }
    for range in [2..14, 8..9, 0..1] {
        select(&mut pane, range.clone());
        assert_eq!(states(&pane), [None, None], "{range:?}");
        // All of it is source.
        assert_eq!(pane.show().revealed().first(), Some(&(0..18)));
    }
    // By cells it is source as a whole only outside of them.
    pane.settings.table = TableSource::Cell;
    for (at, want) in [(2, None), (8, Some(Current)), (0, Some(Current))] {
        go(&mut pane, at);
        assert_eq!(states(&pane), [want, None], "{at}");
    }
}

/// Only in `Live`, and only by the main selection.
#[test]
fn others_have_no_preview() {
    let text = "$$x$$\n\n$y$";
    let mut pane = pane(text, Live, 300.0);
    pane.selections = vec![caret(after(6)), caret(after(3)), caret(after(9))];
    pane.reveal = vec![1..2, 8..9];
    pane.update(Scroll::Keep);
    assert_eq!(states(&pane), [None, None]);
    pane.selections.swap(0, 1);
    pane.update(Scroll::Keep);
    assert_eq!(states(&pane), [Some(Current), None]);
    pane.selections.swap(0, 2);
    pane.update(Scroll::Keep);
    assert_eq!(states(&pane), [None, Some(Current)]);
    for mode in [Mode::Preview, Source] {
        pane.settings.mode = mode;
        pane.update(Scroll::Keep);
        assert_eq!(states(&pane), [None, None]);
    }
    // One in an alternative text is none.
    let mut pane = self::pane("![$x$ $$y$$](u)", Live, 300.0);
    for at in 0..15 {
        go(&mut pane, at);
        assert_eq!(states(&pane), [None, None]);
    }
}

/// Its numbers are those of the document, also when they change.
#[test]
fn a_companion_has_the_number_of_its_equation() {
    let equation = |tex: &str| format!("$$\\begin{{equation}}{tex}\\end{{equation}}$$");
    let text = format!("x\n\n{}", equation("a"));
    let mut pane = pane(&text, Live, 300.0);
    go(&mut pane, 5);
    let shown = |pane: &Pane| {
        let picture = pane.view.companion().unwrap().0;
        picture.last().shown.objects.clone()
    };
    let first = shown(&pane);
    let more = equation("b");
    pane.edit(0..1, &more);
    let report = pane.update(Scroll::Keep);
    assert_eq!(
        (report.next_update, states(&pane)[0]),
        (None, Some(Current))
    );
    let second = shown(&pane);
    assert_ne!(first, second);
    let alone = self::pane(&format!("{more}\n\n{}", equation("a")), Live, 300.0);
    let mut alone = alone;
    alone.update(Scroll::Keep);
    assert_eq!(alone.view.laid(2).unwrap().shown.objects, second);
}

/// It is what the block shows in `Preview`: as high, and with the same places,
/// objects and links at each point.
fn a_companion_is_the_same_as_its_block(seed: u64, cases: u32) {
    let found = std::cell::Cell::new(0);
    let input = (any_page(8), any_state(), 0.0..1.0f64, 40.0..300.0f32);
    let run = runner(seed, cases).run(&input, |(text, state, part, width)| {
        let res = Rc::new(RefCell::new(resources()));
        let [mut pane, mut alone] =
            [Live, Mode::Preview].map(|mode| Pane::with(&res, &text, mode, width, 5_000.0));
        alone.update(Scroll::Keep);
        alone.answer(&[state]);
        alone.update(Scroll::Keep);
        // Each has the documents of its own, so also its own images.
        pane.settings.table = TableSource::Whole;
        go(&mut pane, offset(&text, part));
        pane.answer(&[state]);
        pane.update(Scroll::Keep);
        let Some(own) = pane.show().companion() else {
            return Ok(());
        };
        let block = pane.view.block_at(own.range.start);
        let at = pane.view.slots()[block].at as usize;
        let source = pane.doc.source(&pane.doc.blocks()[block]);
        let end = at + source.trim_ascii_end().len();
        if own.state != Current || own.range != (at..end) {
            return Ok(());
        }
        found.set(found.get() + 1);
        let heights = alone.view.heights();
        prop_assert_eq!(own.rect.height, length(heights.get(block).height));
        let down = own.rect.y - length(heights.before(block).height - alone.view.top());
        for i in 0..100 {
            let x = (i % 10) as f32 * width / 10.0;
            // Not at whole units: an edge that is one is rounded otherwise further down.
            let y = own.rect.y + ((i / 10) as f32 + 0.4871) * own.rect.height / 10.0;
            let (hit, want) = (
                pane.show().hit(point(x, y)),
                alone.show().hit(point(x, y - down)),
            );
            prop_assert_eq!(hit.at, pane.show().snap(want.at).unwrap(), "{} {}", x, y);
            let link = |hit: &Hit<'_>| hit.link.as_ref().map(|l| (l.range.clone(), l.rect.x));
            prop_assert_eq!(link(&hit), link(&want));
            let object = |hit: &Hit<'_>| hit.object.as_ref().map(|o| o.range.clone());
            prop_assert_eq!(object(&hit), object(&want));
        }
        Ok(())
    });
    run.unwrap();
    assert!(found.get() > cases / 15, "{found:?}");
}

#[test]
fn a_companion_is_the_block_by_itself() {
    a_companion_is_the_same_as_its_block(0x6a_0062, 1_500);
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_a_companion_is_the_block_by_itself() {
    a_companion_is_the_same_as_its_block(0x6a_0064, 50_000);
}

/// The links come in the order of the text, and those of the companion where its
/// source ends.
#[test]
fn links_come_in_the_order_of_the_text() {
    let text = "[a](1)\n\n[b](2)\n$$\\href{3}{c}$$\n[d](4)\n\n[e](5)";
    let mut pane = pane(text, Live, 300.0);
    for at in [text.find("$$").unwrap(), 0] {
        go(&mut pane, at);
        let links: Vec<_> = pane.show().links().map(|link| link.target).collect();
        assert_eq!(links, ["1", "2", "3", "4", "5"]);
    }
}

// ---- The float ----

#[test]
fn a_float_stands_beside_its_line() {
    let text = format!("aaaa ${R}$\nb\n\n# $x$\n\n|$$x$$|\n|-|");
    let mut pane = pane(&text, Live, 200.0);
    pane.update(Scroll::Keep);
    let y = pane.y("b");
    go(&mut pane, 7);
    let own = float(&pane);
    assert_eq!((own.state, own.range), (Current, 5..7 + R.len()));
    let line = line(&pane, &format!("aaaa ${R}$"));
    assert_eq!(own.rect.y, bottom(line));
    // It begins where the source does, behind four letters and a blank. Beside
    // the formula is the padding.
    assert_eq!((own.rect.x, own.rect.width), (32.5, 28.0));
    assert!(own.rect.height > 30.0);
    // It takes no space, and `hit` looks through it.
    assert!(pane.y("b") < y);
    let under = pane.show().hit(point(33.0, own.rect.y + 5.0));
    assert_eq!(under.at.offset, text.find("b\n").unwrap() + 1);
    assert!(pane.show().links().next().is_none());

    // In a heading it has its size, and in a table a display formula has it too.
    let width = |pane: &mut Pane, text: &str, at: usize| {
        let at = pane.doc.text().find(text).unwrap() + at;
        go(pane, at);
        assert_eq!(states(pane)[0], None);
        float(pane).rect.width - 8.0
    };
    let small = width(&mut pane, "$$x$$", 2);
    let large = width(&mut pane, "# $x$", 3);
    assert!((large / small - 3.0).abs() < 0.01, "{large} {small}");
}

#[test]
fn a_float_stays_on_the_screen() {
    let by = super::pane::by;
    // Lines of 20, and the third one has the formula.
    let more = "\n\nb".repeat(10);
    let text = format!("a\n\n{}${R}${more}", "x".repeat(20));
    let mut pane = Pane::new(&text, Live, 220.0, 200.0);
    let at = text.find('$').unwrap() + 1;
    go(&mut pane, at);
    // The source has two rows. In the lower one it begins at the left.
    let own = float(&pane);
    assert_eq!(own.rect.x, 10.0);
    let height = own.rect.height;
    let rows: Vec<_> = pane.screen().into_iter().map(|line| line.1).collect();
    let [upper, lower] = [rows[2], rows[3]];
    assert!(upper.y > height);

    for (screen, is_above) in [
        // There is just room below.
        (bottom(lower) + height, false),
        (bottom(lower) + height - 1.0, true),
        // It stays there while it fits.
        (200.0, true),
    ] {
        pane.size = Size::new(220.0, screen).unwrap();
        pane.update(Scroll::Keep);
        let want = match is_above {
            true => upper.y - height,
            false => bottom(lower),
        };
        assert_eq!(float(&pane).rect.y, want, "{screen}");
    }
    pane.update(by(35.0));
    assert_eq!(float(&pane).rect.y, bottom(lower) - 35.0);
    // It fits nowhere.
    pane.size = Size::new(220.0, 60.0).unwrap();
    pane.update(Scroll::Keep);
    assert_eq!(float(&pane).rect.y, bottom(lower) - 35.0);
    // Nothing of its source is on screen.
    pane.update(by(bottom(lower) - 36.0));
    assert_eq!(float(&pane).rect.y, 1.0);
    pane.update(by(1.0));
    assert_eq!(states(&pane), [None, None]);
}

#[test]
fn a_float_is_not_wider_than_the_text() {
    // The panel is 8 wider than the formula.
    for (before, ems, width, want) in [
        ("", 10, 200.0, (10.0, 108.0)),
        ("xxxxxxxxxxx ", 10, 200.0, (67.5, 108.0)),
        ("xxxxxxxxxxx ", 18, 200.0, (22.0, 188.0)),
        ("", 20, 200.0, (10.0, 200.0)),
    ] {
        let text = format!(r"{before}$\rule{{{ems}em}}{{1em}}$");
        let mut pane = pane(&text, Live, width);
        go(&mut pane, before.len());
        let own = float(&pane).rect;
        assert_eq!((own.x, (own.width * 64.0).round() / 64.0), want, "{text}");
        let row = &pane.view.float().unwrap().0.last().sheet.rows[0];
        assert!((own.width - 8.0 - (row.right - row.left)).abs() < 0.01);
    }
}

// ---- When ----

#[test]
fn a_formula_that_is_typed_is_drawn_in_turns() {
    let mut pane = pane("$$a$$", Live, 200.0);
    pane.pause = 0;
    let at = |pane: &mut Pane, now, text: &str| {
        let end = pane.doc.text().len() - 2;
        pane.edit(2..end, text);
        pane.now = Millis(now);
        let head = pane.doc.text().len() - 2;
        let next = go(pane, head).next_update;
        (states(pane)[0], next.map(|next| next.0))
    };
    // Nothing of these can be drawn.
    let (bad, worse) = (r"\foo", r"\fooo");
    assert_eq!(at(&mut pane, 1_000, "a"), (Some(Current), None));
    // The first change after a pause is shown at once, and then nothing for a
    // while.
    assert_eq!(at(&mut pane, 1_500, "ab"), (Some(Current), None));
    assert_eq!(at(&mut pane, 1_501, "abc"), (Some(Waiting), Some(1_600)));
    assert_eq!(at(&mut pane, 1_599, "abcd"), (Some(Waiting), Some(1_600)));
    // What was tried last needs no turn.
    assert_eq!(at(&mut pane, 1_599, "ab"), (Some(Current), None));
    assert_eq!(at(&mut pane, 1_599, "abcd"), (Some(Waiting), Some(1_600)));
    assert_eq!(at(&mut pane, 1_600, "abcd"), (Some(Current), None));
    // The last good one stays until there is another one.
    assert_eq!(at(&mut pane, 1_700, bad), (Some(Dimmed), None));
    assert_eq!(at(&mut pane, 1_750, worse), (Some(Dimmed), Some(1_800)));
    assert_eq!(at(&mut pane, 1_800, worse), (Some(Dimmed), None));
    assert_eq!(at(&mut pane, 1_900, "a"), (Some(Current), None));
    // Nothing is no preview, and what was before it is forgotten.
    assert_eq!(at(&mut pane, 2_000, r"\def\a{b}"), (None, None));
    assert_eq!(at(&mut pane, 2_100, bad), (Some(Failed), None));
    // A clock that was set back stops nothing.
    assert_eq!(at(&mut pane, 50, "a"), (Some(Current), None));
}

/// What is not current is a picture: it has its size and its places, and no
/// objects.
#[test]
fn a_preview_that_waits_keeps_its_size() {
    let href = r"\href{u}{\rule{2em}{3em}}";
    let mut pane = pane(&format!("$${href}$$\nb"), Live, 200.0);
    pane.pause = 0;
    pane.now = Millis(1_000);
    go(&mut pane, 3);
    let own = companion(&pane);
    let middle = point(110.0, own.rect.y + own.rect.height - 20.0);
    let hit = pane.show().hit(middle);
    assert_eq!(hit.link.unwrap().target, "u");
    assert_eq!(hit.object.unwrap().kind, ObjectKind::Formula);
    assert_eq!(pane.show().links().count(), 1);
    let y = pane.y("b");

    pane.edit(2 + href.len()..2 + href.len(), r"\\ \rule{1em}{9em}");
    let report = pane.update(Scroll::Keep);
    assert_eq!(report.next_update, Some(Millis(1_100)));
    assert!(!report.scroll.exact);
    let late = companion(&pane);
    assert_eq!((late.state, late.rect.height), (Waiting, own.rect.height));
    let moved = late.rect.y - own.rect.y;
    assert_eq!(pane.y("b"), y + moved);
    let hit = pane
        .show()
        .hit(point(110.5, late.rect.y + late.rect.height - 20.0));
    assert!(hit.link.is_none() && hit.object.is_none());
    assert_eq!(pane.show().links().count(), 0);
    // The old end of the formula is where the new text was put in.
    assert_eq!(hit.at.offset, pane.doc.text().find("$$\nb").unwrap() + 2);

    pane.now = Millis(1_100);
    let report = pane.update(Scroll::Keep);
    assert!(report.scroll.exact && report.next_update.is_none());
    assert!(companion(&pane).rect.height > own.rect.height + 80.0);
    assert_eq!(states(&pane), [Some(Current), None]);
}

/// Of a diagram only the newest try counts, and there are not more of them than
/// turns.
#[test]
fn a_diagram_that_is_typed_keeps_its_last_picture() {
    let mut pane = pane("```mermaid\na\n```\n\nb", Live, 200.0);
    pane.pause = 0;
    pane.now = Millis(1_000);
    let ready = |height| ExternalState::Ready {
        size: Size::new(50.0, height).unwrap(),
    };
    let first = go(&mut pane, 11).wanted[0];
    pane.res
        .borrow_mut()
        .set_external(first, ready(100.0))
        .unwrap();
    pane.now = Millis(2_000);
    pane.update(Scroll::Keep);
    let height = companion(&pane).rect.height;
    let y = pane.y("b");
    // One letter every 10 milliseconds.
    let mut wanted = Vec::new();
    for i in 0..30 {
        pane.now.0 += 10;
        pane.edit(11..11, "x");
        wanted = pane.update(Scroll::Keep).wanted;
        let own = companion(&pane);
        assert_eq!((own.state, own.rect.height), (Waiting, height), "{i}");
        assert_eq!(pane.y("b"), y);
        assert!(wanted.len() <= 1);
    }
    let entries = pane.res.borrow().externals(pane.doc.id()).count();
    assert_eq!(entries, 4);
    // The answer for one that was tried before.
    let old: Vec<_> = pane.res.borrow().externals(pane.doc.id()).collect();
    assert_eq!(wanted, [old[3]]);
    pane.res
        .borrow_mut()
        .set_external(old[1], ready(10.0))
        .unwrap();
    pane.now.0 += 1;
    assert!(pane.update(Scroll::Keep).next_update.is_some());
    assert_eq!(companion(&pane).rect.height, height);
    pane.res
        .borrow_mut()
        .set_external(old[3], ready(20.0))
        .unwrap();
    pane.update(Scroll::Keep);
    // That is its picture, and the source is newer again.
    assert_eq!(states(&pane), [Some(Waiting), None]);
    assert_eq!(companion(&pane).rect.height, height - 80.0);
}

/// Whatever is no edit of the source needs no turn.
#[test]
fn another_subject_and_other_settings_begin_anew() {
    let mut pane = pane("$$a$$ b $$c$$ $d$ $e$", Live, 200.0);
    pane.pause = 0;
    let check = |pane: &mut Pane, at, want| {
        let report = go(pane, at);
        assert_eq!((states(pane), report.next_update), (want, None));
        pane.show().revealed().to_vec()
    };
    check(&mut pane, 2, [Some(Current), None]);
    check(&mut pane, 10, [Some(Current), None]);
    check(&mut pane, 15, [None, Some(Current)]);
    check(&mut pane, 19, [None, Some(Current)]);
    pane.edit(20..20, "x");
    assert_eq!(go(&mut pane, 20).next_update, Some(Millis(100)));
    pane.size = Size::new(150.0, 100.0).unwrap();
    assert_eq!(go(&mut pane, 20).next_update, None);
    assert_eq!(states(&pane), [None, Some(Current)]);
    // An edit elsewhere in the paragraph neither.
    pane.edit(6..7, "bbb");
    let head = pane.selections[0].head.offset;
    assert_eq!(go(&mut pane, head).next_update, None);
    // A hidden pane forgets them.
    pane.edit(head..head, "x");
    let head = pane.selections[0].head.offset;
    assert!(go(&mut pane, head).next_update.is_some());
    pane.view.follow(&pane.doc).unwrap();
    assert_eq!(go(&mut pane, head).next_update, None);
    assert_eq!(states(&pane), [None, Some(Current)]);
}

/// Any times and any sources, against the rule in its plainest form: the times of
/// all tries, and nothing else that is remembered.
#[test]
fn there_is_one_try_in_a_turn() {
    let step = (0u64..150, prop::option::weighted(0.6, 0usize..4));
    let input = prop::collection::vec(step, 1..40);
    let run = runner(0x6a_0060, 300).run(&input, |steps| {
        let sources = ["a", "bb", "ccc", "dddd"];
        let mut pane = pane("$$a$$", Live, 200.0);
        pane.pause = 0;
        let mut source = 0;
        let mut tries: Vec<(u64, usize)> = Vec::new();
        for (pause, next) in steps {
            pane.now.0 += pause;
            let now = pane.now.0;
            if let Some(next) = next {
                let end = pane.doc.text().len() - 2;
                pane.edit(2..end, sources[next]);
                source = next;
            }
            let work = pane.res.borrow().math.work().layouts;
            let next = go(&mut pane, 2).next_update;
            let is_done = tries.last().is_some_and(|last| last.1 == source);
            let is_near = tries.iter().any(|(at, _)| now - at < 100);
            if !is_done && !is_near {
                tries.push((now, source));
            } else {
                prop_assert_eq!(pane.res.borrow().math.work().layouts, work);
            }
            let (at, shown) = *tries.last().unwrap();
            let is_late = shown != source;
            prop_assert_eq!(next, is_late.then_some(Millis(at + 100)));
            prop_assert!(next.is_none_or(|next| next > pane.now));
            let want = if is_late { Waiting } else { Current };
            prop_assert_eq!(states(&pane), [Some(want), None]);
            let picture = pane.view.companion().unwrap().0;
            let new = self::pane(&format!("$${}$$", sources[shown]), Mode::Preview, 200.0);
            let mut new = new;
            new.update(Scroll::Keep);
            let objects = |laid: &crate::block::Laid| laid.shown.objects[0].thing.clone();
            prop_assert_eq!(objects(picture.last()), objects(new.view.laid(0).unwrap()));
        }
        // A host that only follows `next_update` sees the last one after one call.
        if tries.last().unwrap().1 != source {
            pane.now = Millis(tries.last().unwrap().0 + 100);
            prop_assert_eq!(go(&mut pane, 2).next_update, None);
            prop_assert_eq!(states(&pane), [Some(Current), None]);
        }
        Ok(())
    });
    run.unwrap();
}

/// The preview alone is on screen, so no line can stay there.
#[test]
fn a_screen_full_of_a_companion_stays() {
    let text = "```mermaid\nx\n```\n\nb";
    let mut pane = pane(text, Live, 200.0);
    go(&mut pane, 11);
    let own = companion(&pane).rect;
    pane.size = Size::new(220.0, own.height - 4.0).unwrap();
    pane.selections = vec![caret(after(11)), caret(after(18))];
    pane.update(super::pane::by(own.y + 2.0));
    for _ in 0..3 {
        assert_eq!(companion(&pane).rect.y, -2.0);
        assert_eq!(pane.show().lines().count(), 0);
        pane.update(Scroll::Keep);
    }
}
