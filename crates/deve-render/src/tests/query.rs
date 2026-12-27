//! Questions about places, on blocks that are laid out.

use std::{cell::RefCell, collections::BTreeSet, ops::Range, rc::Rc};

use proptest::prelude::*;

use super::{
    pane::{Pane, after, any_page, any_state, any_touches, before, point, resources},
    shown::is_text,
};
use crate::{
    changes::Affinity,
    changes::Pos,
    externals::ExternalState,
    frame::Scroll,
    geometry::{Rect, Size},
    query::{Layout, ObjectKind, Passage, QueryError, Step},
    settings::Mode::{self, Live, Preview, Source},
    shown::Thing,
    source::tests::runner,
    target::TargetClass,
    view::View,
};

fn step(pane: &Pane, from: Pos, step: Step) -> Pos {
    pane.show().step(from, step).unwrap()
}

/// The left edge, the upper edge and the width.
fn place(rect: Rect) -> (f32, f32, f32) {
    (rect.x, rect.y, rect.width)
}

fn rects(layout: &Layout<'_>, range: Range<usize>) -> Vec<(f32, f32, f32)> {
    let mut out = Vec::new();
    layout.rects(range, &mut out).unwrap();
    out.into_iter().map(place).collect()
}

fn pane(text: &str, mode: Mode, width: f32) -> Pane {
    let mut pane = Pane::new(text, mode, width, 1000.0);
    pane.update(crate::frame::Scroll::Keep);
    pane
}

#[test]
fn hidden_syntax_is_crossed_in_one_step() {
    let pane = pane("a**b**c", Live, 120.0);
    let layout = pane.show();
    let all = [after(0), before(1), before(4), before(7)];
    let mut at = all[0];
    for next in &all[1..] {
        at = step(&pane, at, Step::Next);
        assert_eq!(at, *next);
        assert_eq!(step(&pane, at, Step::Next) == at, at == all[3]);
    }
    let back = [after(6), after(3), after(0), after(0)];
    for previous in back {
        at = step(&pane, at, Step::Previous);
        assert_eq!(at, previous);
    }
    // Both names have one place, and the offsets between them go to it.
    let x = |at| layout.caret(at).unwrap().rect.x;
    assert_eq!(
        [x(before(1)), x(after(3)), x(before(2)), x(after(2))],
        [15.0; 4]
    );
    assert_eq!(layout.snap(before(3)), Ok(before(1)));
    assert_eq!(layout.snap(after(2)), Ok(after(3)));
    assert_eq!(layout.snap(before(1)), Ok(before(1)));
    // The side that was hit decides.
    let y = 10.0;
    assert_eq!(layout.hit(point(14.0, y)).at, before(1));
    assert_eq!(layout.hit(point(16.0, y)).at, after(3));
    // Every point has the nearest place.
    assert_eq!(layout.hit(point(-1e30, -1e30)).at, after(0));
    assert_eq!(layout.hit(point(f32::MAX, f32::MAX)).at, before(7));
}

/// B5.
#[test]
fn a_replacement_is_one_piece() {
    let pane = pane("x&fjlig;y", Live, 120.0);
    let layout = pane.show();
    assert_eq!(step(&pane, after(1), Step::Next), before(8));
    assert_eq!(step(&pane, before(8), Step::Previous), after(1));
    assert_eq!(step(&pane, after(1), Step::Right), before(8));
    assert_eq!(layout.hit(point(19.0, 5.0)).at, after(1));
    assert_eq!(layout.hit(point(21.0, 5.0)).at, before(8));
    assert_eq!(layout.snap(before(4)).unwrap().offset, 1);
    assert_eq!(layout.snap(after(4)).unwrap().offset, 8);
    let caret = |at| layout.caret(at).unwrap();
    assert_eq!(caret(after(4)), caret(before(8)));
    let whole = vec![(15.0, 0.0, 10.0)];
    assert_eq!(rects(&layout, 4..5), whole);
    assert_eq!(rects(&layout, 1..8), whole);
    assert_eq!(rects(&layout, 4..4), []);
}

/// The passages of a text from its start, as an editor walks over them.
fn passages(pane: &Pane) -> Vec<Passage<'_>> {
    let layout = pane.show();
    let mut all = Vec::new();
    let mut at = after(0);
    loop {
        let passage = layout.passage(at).unwrap();
        all.push(passage);
        let [_, end] = passage.places(0..usize::MAX);
        at = step(pane, end, Step::Next);
        if at == end {
            break all;
        }
        assert!(all.len() < 100, "it comes to an end");
    }
}

fn shown(pane: &Pane) -> Vec<String> {
    let all = passages(pane);
    all.iter().map(|p| p.text.to_owned()).collect()
}

#[test]
fn a_passage_is_what_is_shown_up_to_a_hard_end() {
    let text = "one **two**\nthree\\\nfour\n\n\
                | a | b |\n|---|---|\n| e<br>f | &fjlig; |\n\n- $x$ y";
    let shown = |mode| {
        // So narrow that a paragraph has several rows.
        let pane = pane(text, mode, 60.0);
        assert!(pane.show().line(after(0)).unwrap().text.len() < 11);
        shown(&pane)
    };
    let table = ["a", "b", "e", "f", "fj"];
    let all = [&["one two three", "four"][..], &table, &["\u{fffc} y"]].concat();
    assert_eq!(shown(Preview), all);
    // Here the blank lines are shown, and those of a paragraph end hard.
    let before = ["one two", "three", "four", ""];
    let all = [&before[..], &table, &["", "\u{fffc} y"]].concat();
    assert_eq!(shown(Live), all);
    // Each line of the source, also an empty one.
    let lines: Vec<_> = text.split('\n').collect();
    assert_eq!(shown(Source), lines);
}

#[test]
fn a_part_of_a_passage_has_two_places_around_it() {
    let line = "**ab** &fjlig; [^1] **e\u{301}x**";
    let pane = pane(&format!("{line}\n\n[^1]: n"), Preview, 300.0);
    let layout = pane.show();
    let whole = layout.passage(after(0)).unwrap();
    assert_eq!((whole.text, whole.at), ("ab fj 1 e\u{301}x", 0));
    let len = whole.text.len();
    // Hidden syntax at the ends of the line is outside, and so is that beside a
    // part.
    let end = line.len() - 2;
    assert_eq!(whole.places(0..len), [after(2), before(end)]);
    assert_eq!(whole.places(0..2), [after(2), before(4)]);
    assert_eq!(whole.places(2..3), [after(6), before(7)]);
    // Any part of an entity is all of it. So is that of a letter with its sign.
    for part in [3..5, 3..4, 4..5, 4..4] {
        assert_eq!(whole.places(part), [after(7), before(14)]);
    }
    assert_eq!(whole.places(6..7), [after(15), before(19)]);
    for part in [8..9, 9..11, 10..10] {
        assert_eq!(whole.places(part), [after(22), before(25)]);
    }
    // At the ends of the text there is one side only.
    assert_eq!(whole.places(0..0), [after(2); 2]);
    assert_eq!(whole.places(len..len), [before(end); 2]);
    // What a host may pass too.
    assert_eq!(whole.places(len + 1..usize::MAX), [before(end); 2]);
    #[expect(clippy::reversed_empty_ranges, reason = "it is what a host may pass")]
    let backwards = whole.places(2..0);
    assert_eq!(backwards, whole.places(2..2));
    // A place in hidden source is where `snap` puts it.
    let at = |at| layout.passage(at).unwrap().at;
    assert_eq!([at(after(1)), at(before(5)), at(after(5))], [0, 2, 2]);
    assert_eq!([at(before(10)), at(after(10))], [3, 5]);
}

#[test]
fn a_passage_has_objects_the_text_in_their_place_or_nothing() {
    let text = "- [ ] a ![alt *b*](a.png)\u{2069} c\n\n```\nx\n\ny\n```\n\n$$z$$";
    let mut pane = pane(text, Preview, 300.0);
    let mut answer = |state| {
        pane.answer(&[state]);
        pane.update(Scroll::Keep);
        let all = shown(&pane);
        assert_eq!(all[1..], ["x", "", "y", "\u{fffc}"]);
        all[0].clone()
    };
    let size = Size::new(10.0, 10.0).unwrap();
    let ready = answer(ExternalState::Ready { size });
    assert_eq!(ready, "\u{fffc}a \u{fffc}\u{2069} c");
    let blocked = answer(ExternalState::Blocked);
    assert_eq!(blocked, "\u{fffc}a \u{2068}alt b a.png\u{2069}\u{2069} c");
    let all = passages(&pane);
    let part = blocked.find("lt").unwrap();
    let image = [
        after(text.find('!').unwrap()),
        before(text.find("\u{2069}").unwrap()),
    ];
    assert_eq!(all[0].places(part..part + 2), image);
    // The image ends with the sign that closes its text. The other one is of the source.
    let signs = blocked.match_indices('\u{2069}');
    let found = signs.map(|(i, sign)| {
        let [_, end] = all[0].places(i..i + sign.len());
        let object = pane.show().beside(end, Affinity::Before).unwrap();
        object.map(|object| &text[object.range])
    });
    let found: Vec<_> = found.collect();
    assert_eq!(found, [Some("![alt *b*](a.png)"), None]);
    // An empty line is its only place.
    let home = after(text.find("\n\ny").unwrap() + 1);
    assert_eq!((all[2].text, all[2].at), ("", 0));
    assert_eq!(all[2].places(0..0), [home; 2]);
}

/// What a step by words asks for.
#[test]
fn a_passage_leads_to_words_and_objects() {
    let word = pane("&eacute;t&eacute; x", Preview, 300.0);
    let passage = word.show().passage(after(0)).unwrap();
    assert_eq!(passage.text, "\u{e9}t\u{e9} x");
    assert_eq!(passage.places(0..5), [after(0), before(17)]);

    let text = "- [ ] \u{fffc} $x$\u{fffc}![i](i.png) $y$\u{301}";
    let pane = pane(text, Preview, 300.0);
    let layout = pane.show();
    let passage = layout.passage(after(0)).unwrap();
    let signs = passage.text.match_indices('\u{fffc}');
    let found = signs.map(|(i, sign)| {
        let [_, end] = passage.places(i..i + sign.len());
        let object = layout.beside(end, Affinity::Before).unwrap();
        object.map(|object| &text[object.range])
    });
    let [task, x, image, y] = ["[ ]", "$x$", "![i](i.png)", "$y$"].map(Some);
    assert_eq!(found.collect::<Vec<_>>(), [task, None, x, None, image, y]);
}

#[test]
fn the_rest_of_a_tab_is_one_piece_of_a_passage() {
    // Two columns of the second tab are its indentation, and two are code.
    let pane = pane("-\t\tx", Preview, 300.0);
    let passage = passages(&pane)[0];
    assert_eq!(passage.text, "  x");
    assert_eq!(passage.places(1..1), [after(2), before(3)]);
}

#[test]
fn a_caret_stands_on_either_side_of_a_soft_line_end() {
    // Two rows: "ab " and "cd", in a place for four letters.
    let pane = pane("ab cd", Live, 40.0);
    let layout = pane.show();
    let rect = |at| place(layout.caret(at).unwrap().rect);
    assert_eq!(rect(before(3)), (22.5, 5.0, 0.0));
    assert_eq!(rect(after(3)), (10.0, 25.0, 0.0));
    assert_eq!(layout.caret(before(3)).unwrap().rect.height, 10.0);
    assert_eq!(rect(before(2)), (20.0, 5.0, 0.0));
    assert_eq!(step(&pane, after(0), Step::LineEnd), before(3));
    assert_eq!(step(&pane, before(5), Step::LineStart), after(3));
    assert_eq!(step(&pane, before(3), Step::LineStart), after(0));
    // From the end of the row it goes behind the first letter of the next one.
    assert_eq!(step(&pane, before(3), Step::Right), before(4));
    assert_eq!(step(&pane, after(3), Step::Left), after(2));
    assert_eq!(step(&pane, before(1), Step::Down { x: 5.0 }), before(4));
    assert_eq!(step(&pane, before(4), Step::Up { x: 5.0 }), before(1));
    assert_eq!(step(&pane, before(4), Step::Up { x: 99.0 }), before(3));
    // At the ends of the text.
    assert_eq!(step(&pane, before(1), Step::Up { x: 5.0 }), after(0));
    assert_eq!(step(&pane, before(4), Step::Down { x: 5.0 }), before(5));
    assert_eq!(step(&pane, before(5), Step::Right), before(5));
    assert_eq!(step(&pane, after(0), Step::Left), after(0));
    let line = layout.line(after(3)).unwrap();
    assert_eq!((line.range, line.text), (3..5, "cd"));
    assert_eq!(place(line.rect), (10.0, 20.0, 10.0));
}

#[test]
fn left_and_right_are_those_on_screen() {
    // On screen: a b ג ב א c, where the Hebrew letters are 6 wide.
    let text = "ab\u{5d0}\u{5d1}\u{5d2}c";
    let pane = pane(text, Live, 120.0);
    let layout = pane.show();
    let x = |at| layout.caret(at).unwrap().rect.x;
    assert_eq!((x(before(2)), x(after(2))), (20.0, 38.0));
    assert_eq!((x(before(8)), x(after(8))), (20.0, 38.0));
    let mut at = after(0);
    let mut seen = vec![];
    for _ in 0..6 {
        at = step(&pane, at, Step::Right);
        seen.push((at, x(at)));
    }
    let want = [
        (before(1), 15.0),
        (before(2), 20.0),
        (after(6), 26.0),
        (after(4), 32.0),
        (after(2), 38.0),
        (before(9), 43.0),
    ];
    assert_eq!(seen, want);
    for want in [38.0, 32.0, 26.0, 20.0, 15.0, 10.0] {
        at = step(&pane, at, Step::Left);
        assert_eq!(x(at), want);
    }
    // A range over the change of direction has two parts.
    assert_eq!(rects(&layout, 1..4), [(15.0, 0.0, 5.0), (32.0, 0.0, 6.0)]);
}

/// A link goes with its part: a column at the right end, a number, or a word in
/// the third row of a text.
#[test]
fn links_stand_where_the_parts_of_a_formula_are() {
    let link = r"\href{u}{\rule{2em}{1em}}";
    let places = |tex: String| {
        let text = format!("$${tex}$$");
        let pane = pane(&text, Live, 100.0);
        let layout = pane.show();
        let links = layout.links().map(|link| {
            assert_eq!((link.range.clone(), link.target), (0..text.len(), "u"));
            let hit = layout.hit(point(link.rect.x + 1.0, link.rect.y + 1.0));
            assert_eq!(hit.link.as_ref(), Some(&link));
            place(link.rect)
        });
        links.collect::<Vec<_>>()
    };
    // The text area goes from 10 to 90.
    let columns = format!(r"\begin{{flalign*}}a&&{link}&\end{{flalign*}}");
    assert_eq!(places(columns)[0].0, 70.0);
    let number = format!(r"\begin{{align*}}a\tag*{{{link}}}\end{{align*}}");
    assert_eq!(places(number)[0].0, 70.0);
    let texts = format!(
        r"\begin{{gather*}}a\\ \intertext{{{link} \rule{{8em}}{{1em}} {link}}}\end{{gather*}}"
    );
    let [first, second] = places(texts)[..] else {
        panic!("two links");
    };
    assert_eq!((first.0, second.0), (10.0, 10.0));
    assert!((second.1 - first.1 - 24.0).abs() < 0.01);
}

#[test]
fn objects_and_links_are_found_at_their_places() {
    let text = "a[b*c*](http://u) $x$ $\\href{a.md}{y}$\n\n- [x] d[^1]\n\n[^1]: e";
    let pane = pane(text, Live, 400.0);
    let layout = pane.show();
    let links: Vec<_> = layout.links().collect();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].range, 1..17);
    assert_eq!(
        (links[0].target, links[0].class),
        ("http://u", TargetClass::Web)
    );
    assert_eq!(place(links[0].rect), (15.0, 0.0, 10.0));
    let formula = text.find("$\\href").unwrap();
    assert_eq!(links[1].range, formula..formula + 16);
    assert_eq!(links[1].target, "a.md");
    let hit = |rect: Rect| {
        let hit = layout.hit(point(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0));
        (hit.object.map(|o| (o.range, o.kind)), hit.link)
    };
    assert_eq!(hit(links[0].rect), (None, Some(links[0].clone())));
    let (object, link) = hit(links[1].rect);
    assert_eq!(object, Some((formula..formula + 16, ObjectKind::Formula)));
    assert_eq!(link, Some(links[1].clone()));
    // Before a letter is nothing, and beside the line neither.
    assert_eq!(
        hit(Rect {
            x: 11.0,
            ..Rect::default()
        }),
        (None, None)
    );
    assert_eq!(
        hit(Rect {
            x: -5.0,
            ..Rect::default()
        }),
        (None, None)
    );

    let object = |at, side| {
        let object = layout.beside(at, side).unwrap();
        object.map(|o| (&text[o.range], o.kind))
    };
    let (before_it, after_it) = (Affinity::Before, Affinity::After);
    let x = text.find("$x$").unwrap();
    assert_eq!(
        object(before(x), after_it),
        Some(("$x$", ObjectKind::Formula))
    );
    assert_eq!(
        object(before(x + 3), before_it),
        Some(("$x$", ObjectKind::Formula))
    );
    assert_eq!(object(before(x + 3), after_it), None);
    assert_eq!(object(before(x), before_it), None);
    let task = text.find("- [x]").unwrap();
    let box_of = Some(("[x]", ObjectKind::TaskBox { checked: true }));
    assert_eq!(object(after(task + 6), before_it), box_of);
    let note = text.find("[^1]").unwrap();
    assert_eq!(
        object(before(note), after_it),
        Some(("[^1]", ObjectKind::Footnote))
    );
}

/// Beside a formula the caret goes to its end, and the formula is not hit.
#[test]
fn a_point_beside_an_object_is_not_on_it() {
    let pane = pane("a $x$", Live, 100.0);
    let layout = pane.show();
    let line = layout.lines().next().unwrap().rect;
    let hit = |x| layout.hit(point(x, line.height / 2.0));
    let end = line.x + line.width;
    let (on, off) = (hit(end - 1.0), hit(end + 1.0));
    assert_eq!((on.at, off.at), (before(5), before(5)));
    assert_eq!(on.object.map(|object| object.range), Some(2..5));
    assert_eq!(off.object, None);
}

/// In a gap the nearest line is hit, and of two as near the one above.
#[test]
fn a_gap_belongs_to_the_lines_beside_it() {
    let pane = pane("a\n\nb", Preview, 100.0);
    let layout = pane.show();
    let ys: Vec<_> = layout.lines().map(|line| line.rect.y).collect();
    assert_eq!(ys, [0.0, 32.0]);
    let hit = |y| layout.hit(point(50.0, y)).at.offset;
    assert_eq!([hit(19.0), hit(21.0), hit(26.0)], [1, 1, 1]);
    assert_eq!([hit(27.0), hit(31.0), hit(33.0)], [4, 4, 4]);
}

#[test]
fn what_is_no_place_is_said_to_be_none() {
    let pane = pane("é\n\n[a]: b\n", Preview, 100.0);
    let layout = pane.show();
    let none = Err(QueryError::NoSuchPlace);
    for bad in [1, 13, usize::MAX] {
        assert_eq!(layout.snap(before(bad)), none);
        assert_eq!(layout.step(before(bad), Step::Next), none);
        assert_eq!(layout.caret(after(bad)), Err(QueryError::NoSuchPlace));
        assert_eq!(layout.line(after(bad)), Err(QueryError::NoSuchPlace));
        assert_eq!(layout.passage(after(bad)).err(), none.clone().err());
        let beside = layout.beside(after(bad), Affinity::After);
        assert_eq!(beside, Err(QueryError::NoSuchPlace));
        let rects = layout.rects(0..bad, &mut Vec::new());
        assert_eq!(rects, Err(QueryError::NoSuchPlace));
    }
    #[expect(clippy::reversed_empty_ranges, reason = "it is what a host may pass")]
    let backwards = layout.rects(2..0, &mut Vec::new());
    assert_eq!(backwards, Err(QueryError::NoSuchPlace));
    // What shows nothing sends its places to the nearest one that is shown.
    assert_eq!(layout.snap(after(8)), Ok(before(2)));
    assert_eq!(layout.snap(before(11)), Ok(before(2)));

    // A document that shows nothing at all.
    let pane = pane_of_nothing();
    let layout = pane.show();
    assert_eq!(layout.snap(after(0)), none);
    assert_eq!(layout.step(after(0), Step::Next), none);
    let hit = layout.hit(point(1.0, 1.0));
    assert_eq!((hit.at, hit.object, hit.link), (after(0), None, None));
    assert_eq!((layout.lines().count(), layout.links().count()), (0, 0));
    assert_eq!(rects(&layout, 0..6), []);
}

fn pane_of_nothing() -> Pane {
    pane("[a]: b\n", Preview, 100.0)
}

/// Lines that stand one below the other: those of a block, or of a cell.
struct Shelf {
    /// By their numbers in the list of all lines.
    rows: Range<usize>,
    block: usize,
    /// The row of a table.
    band: usize,
    /// From the left edge of the text area.
    left: f32,
    right: f32,
    /// Something in it is as wide as it, or wider.
    is_narrow: bool,
}

impl Shelf {
    fn holds(&self, x: f32) -> bool {
        self.left <= x && x < self.right
    }
}

fn shelves(view: &View) -> Vec<Shelf> {
    let mut shelves = Vec::new();
    let mut at = 0;
    for block in 0..view.slots().len() {
        // One that shows nothing has no layout.
        let Some(laid) = view.laid(block) else {
            continue;
        };
        let from = at;
        at += laid.lines.len();
        let Some(grid) = &laid.grid else {
            if at > from {
                shelves.push(Shelf {
                    rows: from..at,
                    block,
                    band: 0,
                    left: f32::NEG_INFINITY,
                    right: f32::INFINITY,
                    is_narrow: false,
                });
            }
            continue;
        };
        let columns = grid.edges.len() - 1;
        for (i, rows) in grid.cells.iter().enumerate().filter(|c| !c.1.is_empty()) {
            let (left, right) = (grid.edges[i % columns], grid.edges[i % columns + 1]);
            let rows = rows.start as usize..rows.end as usize;
            let mut cells = rows.clone().flat_map(|row| laid.cells(row));
            shelves.push(Shelf {
                rows: from + rows.start..from + rows.end,
                block,
                band: i / columns,
                left,
                right,
                is_narrow: right <= left || cells.any(|c| c.left <= left || c.right >= right),
            });
        }
    }
    shelves
}

/// The next line that is seen from `row` above or below, where `x` is.
fn beyond(shelves: &[Shelf], row: usize, x: f32, is_down: bool) -> Option<usize> {
    let own = shelves.iter().position(|s| s.rows.contains(&row)).unwrap();
    let rows = &shelves[own].rows;
    let next = if is_down {
        row + 1
    } else {
        row.wrapping_sub(1)
    };
    if rows.contains(&next) {
        return Some(next);
    }
    let level = |s: &Shelf| (s.block, s.band);
    let here = level(&shelves[own]);
    let mut others: Vec<_> = shelves.iter().map(level).collect();
    others.dedup();
    let there = match is_down {
        true => others.into_iter().find(|level| *level > here),
        false => others.into_iter().rfind(|level| *level < here),
    }?;
    // The last one that begins at the left of it, or else the first one.
    let cells: Vec<_> = shelves.iter().filter(|s| level(s) == there).collect();
    let cell = cells.iter().rfind(|s| s.left <= x).unwrap_or(&cells[0]);
    Some(if is_down {
        cell.rows.start
    } else {
        cell.rows.end - 1
    })
}

/// Checks all answers about one text that is laid out as a whole. `is_exact` says
/// that no image waits for its size.
fn check(pane: &Pane, is_exact: bool) {
    let (view, layout) = (&pane.view, pane.show());
    let text = pane.doc.text();
    let lines: Vec<_> = layout.lines().collect();
    let shelves = shelves(view);
    assert_eq!(shelves.last().map_or(0, |s| s.rows.end), lines.len());
    for shelf in &shelves {
        for two in lines[shelf.rows.clone()].windows(2) {
            assert!(two[0].rect.y + two[0].rect.height <= two[1].rect.y);
        }
    }
    // The number of the line that a place is in.
    let row_of = |at: Pos| {
        let spot = view.spot(at).unwrap();
        let row = view.laid(spot.block).unwrap().row_of(spot.stop);
        let first = shelves.iter().find(|s| s.block == spot.block).unwrap();
        let rect = layout.caret(at).unwrap().rect;
        let y = rect.y + rect.height / 2.0;
        let line = lines[first.rows.start + row].rect;
        assert!((line.y..line.y + line.height).contains(&y));
        first.rows.start + row
    };
    let offsets = (0..=text.len()).filter(|i| text.is_char_boundary(*i));
    let offsets: Vec<usize> = offsets.collect();
    if lines.is_empty() {
        for offset in offsets {
            assert_eq!(layout.snap(after(offset)), Err(QueryError::NoSuchPlace));
            let passage = layout.passage(after(offset));
            assert_eq!(passage.err(), Some(QueryError::NoSuchPlace));
        }
        return;
    }

    // Every offset has a stop, in the order of the offsets.
    let stop = |at| {
        let spot = view.spot(at).unwrap();
        (spot.block, spot.stop.at)
    };
    let mut stops = BTreeSet::new();
    let mut names = Vec::new();
    let mut last = [(0, 0); 2];
    for &offset in &offsets {
        let both = [stop(before(offset)), stop(after(offset))];
        assert!(both[0] <= both[1] && last[0] <= both[0] && last[1] <= both[1]);
        last = both;
        for at in [before(offset), after(offset)] {
            let name = layout.snap(at).unwrap();
            assert_eq!(layout.snap(name), Ok(name));
            assert_eq!(stop(name), stop(at));
            assert_eq!(layout.caret(name), layout.caret(at));
            assert_eq!(layout.line(name), layout.line(at));
            match at.affinity {
                Affinity::Before if name.offset > offset => {
                    // Hidden syntax at the start of a line, or no place before it.
                    assert_eq!(layout.step(name, Step::LineStart), Ok(name));
                }
                Affinity::After if name.offset < offset => {
                    assert_eq!(layout.step(name, Step::LineEnd), Ok(name));
                }
                _ => {}
            }
            stops.insert(stop(at));
            names.push(name);
        }
    }

    // `Next` meets each of them once, and `Previous` the same ones.
    let walk = |from, by| {
        let mut at = from;
        let mut all = vec![stop(at)];
        loop {
            let next = layout.step(at, by).unwrap();
            if stop(next) == stop(at) {
                break all;
            }
            all.push(stop(next));
            assert!(all.len() <= stops.len(), "it goes around in {text:?}");
            at = next;
        }
    };
    let forth = walk(after(0), Step::Next);
    let mut back = walk(before(text.len()), Step::Previous);
    back.reverse();
    assert_eq!(forth, stops.iter().copied().collect::<Vec<_>>());
    assert_eq!(back, forth);

    let is_ltr = !text.contains(|c| ('\u{590}'..'\u{600}').contains(&c));
    names.dedup();

    let mut known: Vec<&str> = Vec::new();
    for &at in &names {
        let passage = layout.passage(at).unwrap();
        let spot = view.spot(at).unwrap();
        // It is the text of the lines that wrap into each other.
        let laid = view.laid(spot.block).unwrap();
        let own = laid.row_of(spot.stop);
        let is_soft = |row: &usize| laid.sheet.rows[*row].soft;
        let first = (0..own).rev().take_while(is_soft).last().unwrap_or(own);
        let last = (own..).find(|row| !is_soft(row)).unwrap();
        let above = row_of(at) - own;
        let rows = &lines[above + first..=above + last];
        let joined: String = rows.iter().map(|line| line.text).collect();
        assert_eq!(passage.text, joined);
        if known.iter().any(|text| std::ptr::eq(*text, passage.text)) {
            continue;
        }
        known.push(passage.text);
        // From every byte of it a way leads to the stop beside it, and back.
        let from = spot.stop.at as usize - passage.at;
        let to = passage.text.len();
        let near = |range: Range<usize>| {
            let of = |at: usize| (spot.block, (from + at) as u32);
            stops.range(of(range.start)..=of(range.end))
        };
        for i in 0..=to {
            let start = (passage.places(i..to)[0], near(0..i).next_back());
            let end = (passage.places(0..i)[1], near(i..to).next());
            for (is_end, (name, expected)) in [(false, start), (true, end)] {
                assert_eq!(Some(&stop(name)), expected, "{i} in {text:?}");
                assert_eq!(layout.snap(name), Ok(name));
                let again = layout.passage(name).unwrap();
                assert!(std::ptr::eq(again.text, passage.text));
                let is_after = again.at == 0 || !is_end && again.at < to;
                assert_eq!(name.affinity == Affinity::After, is_after);
            }
        }
        // From either end one step leads to another passage, and further on in the
        // source, but at the ends of the document.
        for (end, by) in [(0, Step::Previous), (to, Step::Next)] {
            let [edge, _] = passage.places(end..end);
            let next = layout.step(edge, by).unwrap();
            let (last, on) = match by {
                Step::Previous => (stops.first(), next.offset < edge.offset),
                _ => (stops.last(), next.offset > edge.offset),
            };
            if last == Some(&stop(edge)) {
                assert_eq!(next.offset, edge.offset, "{by:?} in {text:?}");
            } else {
                assert!(on, "{by:?} from {edge:?} in {text:?}");
                let there = view.spot(next).unwrap();
                let is_other = there.block != spot.block
                    || laid.unit_of(there.stop) != laid.unit_of(spot.stop);
                assert!(is_other, "{by:?} from {edge:?} in {text:?}");
            }
        }
        // The sign for an object leads to it, and so does one in the text in place of
        // an image. The text can have that sign itself, and so can the source of a
        // diagram that cannot be drawn.
        for (i, sign) in passage.text.match_indices('\u{fffc}') {
            let [_, end] = passage.places(i..i + sign.len());
            let found = layout.beside(end, Affinity::Before).unwrap();
            let shown = (from + i) as u32..(from + i + sign.len()) as u32;
            let own = laid.shown.objects.iter().find(|o| {
                let is_source = matches!(o.thing, Thing::Diagram(_)) && is_text(&o.thing);
                let is_in = o.shown.start <= shown.start && shown.end <= o.shown.end;
                is_in && !is_source
            });
            let start = view.slots()[spot.block].at as usize;
            let own = own.map(|o| start + o.source.start as usize);
            assert_eq!(found.map(|o| o.range.start), own, "{i} in {text:?}");
        }
    }

    // The places in a row are sums of widths, which are rounded.
    let is_near = |a: f32, b: f32| (a - b).abs() < 0.01;
    // A row in the middle of a long replacement has no stop, and is passed over.
    let rows: BTreeSet<usize> = names.iter().map(|at| row_of(*at)).collect();
    for at in names {
        let caret = layout.caret(at).unwrap();
        assert!(caret.exact || !is_exact);
        assert_eq!(caret.rect.x, caret.x + view.left());
        let row = row_of(at);
        let shelf = shelves.iter().position(|s| s.rows.contains(&row)).unwrap();
        assert_eq!(layout.line(at).as_ref(), Ok(&lines[row]));

        // A click on a caret gives its place.
        let middle = caret.rect.y + caret.rect.height / 2.0;
        let hit = layout.hit(point(caret.rect.x, middle)).at;
        assert_eq!(layout.snap(hit), Ok(hit));
        let same = layout.caret(hit).unwrap().rect;
        let is_same = is_near(same.x, caret.rect.x)
            && Rect {
                x: same.x,
                ..caret.rect
            } == same;
        // The half of a replacement at the end of a row has a stop on one side only.
        // Between signs of the other direction, that is not the side it looks like.
        let spot = view.spot(at).unwrap();
        let laid = view.laid(spot.block).unwrap();
        let text_of = &laid.sheet.rows[laid.row_of(spot.stop)].text;
        let ends = [text_of.start, text_of.end];
        let [cut_start, cut_end] = ends.map(|at| laid.shown.whole_around(at).is_some());
        // What is wider than its column stands in the next one too.
        let is_narrow = shelves[shelf].is_narrow;
        let is_cut = !is_ltr && (cut_start || cut_end) || is_narrow;
        assert!(is_cut || is_same, "{at:?}, {hit:?}, {text:?}");

        // Movements within a row and to the next one.
        let go = |step| layout.step(at, step).unwrap();
        let rect = |at| layout.caret(at).unwrap().rect;
        let (start, end) = (go(Step::LineStart), go(Step::LineEnd));
        assert_eq!((row_of(start), row_of(end)), (row, row));
        assert!(rect(start).x <= caret.rect.x || !is_ltr);
        assert!(rect(end).x >= caret.rect.x || !is_ltr);
        let range = &lines[row].range;
        assert!(cut_start || range.start == start.offset);
        assert!(cut_end || range.end == end.offset);
        assert!(range.start <= start.offset && end.offset <= range.end);
        for (is_down, step) in [
            (true, Step::Down { x: caret.x }),
            (false, Step::Up { x: caret.x }),
        ] {
            let next = |row: &usize| beyond(&shelves, *row, caret.x, is_down);
            let mut all = std::iter::successors(next(&row), next);
            match all.find(|row| rows.contains(row)) {
                Some(next) => assert_eq!(row_of(go(step)), next, "{at:?} {step:?} {text:?}"),
                None => assert_eq!(go(step), if is_down { end } else { start }),
            }
        }
        for (by, back, along) in [
            (Step::Right, Step::Left, Step::Next),
            (Step::Left, Step::Right, Step::Previous),
        ] {
            let next = go(by);
            let to = rect(next);
            if row_of(next) == row && stop(next) != stop(at) {
                let is_right = by == Step::Right;
                assert!(is_near(to.x, caret.rect.x) || (to.x > caret.rect.x) == is_right);
                let back = rect(layout.step(next, back).unwrap());
                assert!(
                    is_cut || is_near(back.x, caret.rect.x),
                    "{at:?} {by:?} in {text:?}"
                );
            }
            if is_ltr {
                assert_eq!(stop(next), stop(go(along)), "{at:?} {by:?} in {text:?}");
            }
        }
    }

    // The whole text covers the whole lines.
    let mut all = Vec::new();
    layout.rects(0..text.len(), &mut all).unwrap();
    for (row, line) in lines.iter().enumerate() {
        // In the same column, if it is in a table.
        let shelf = shelves.iter().find(|s| s.rows.contains(&row)).unwrap();
        let is_own = |r: &&Rect| r.y == line.rect.y && shelf.holds(r.x - view.left());
        let parts = all.iter().filter(is_own);
        let ends = parts.map(|r| (r.x, r.x + r.width));
        let all = ends.fold((f32::MAX, f32::MIN), |a, b| (a.0.min(b.0), a.1.max(b.1)));
        let is_empty = line.text.is_empty() || shelf.is_narrow;
        assert!(is_empty || all.0 <= line.rect.x + 0.01, "{line:?}");
        let right = line.rect.x + line.rect.width;
        assert!(is_empty || all.1 >= right - 0.01, "{line:?}");
    }
}

fn all_answers_agree(seed: u64, cases: u32) {
    let res = Rc::new(RefCell::new(resources()));
    let modes = prop::sample::select(vec![Live, Preview, Source]);
    let width = prop::sample::select(vec![0.0, 30.0, 45.0, 90.0, 300.0]);
    let states = prop::collection::vec(any_state(), 1..5);
    let input = (any_page(12), modes, width, any_touches(), states);
    let run = runner(seed, cases).run(&input, |(text, mode, width, touches, states)| {
        let mut pane = Pane::with(&res, &text, mode, width, 60_000.0);
        pane.touch(&touches);
        let mut report = pane.update(Scroll::Keep);
        if pane.answer(&states) > 0 {
            report = pane.update(Scroll::Keep);
        }
        let blocks = 0..pane.view.slots().len();
        let is_waiting = |i| pane.view.laid(i).is_some_and(|l| l.basis.is_waiting());
        let is_waiting = { blocks }.any(is_waiting);
        prop_assert_eq!(report.remaining, 0);
        prop_assert_eq!(report.scroll.exact, !is_waiting);
        check(&pane, !is_waiting);
        Ok(())
    });
    run.unwrap();
}

#[test]
fn visual_step_returns_past_a_zero_width_cell_at_a_bidi_boundary() {
    let pane = pane("אבג![](#a)a\u{feff}😀", Preview, 90.0);
    let layout = pane.show();
    let at = before("אבג".len());
    let left = step(&pane, at, Step::Left);
    let back = step(&pane, left, Step::Right);
    let rect = |pos| layout.caret(pos).unwrap().rect;
    assert!(rect(left).x < rect(at).x);
    assert_eq!(rect(back), rect(at));
    check(&pane, false);
}

/// A diagram that cannot be drawn is the text of its source, so a sign for an object
/// in it is a character.
#[test]
fn the_source_of_a_diagram_has_no_object_beside_it() {
    for (sign, state) in [
        ("\u{fffc}", ExternalState::Failed),
        ("\u{fffc}", ExternalState::Blocked),
        ("\u{2069}", ExternalState::Failed),
    ] {
        for text in [
            format!("\n~~~ mermaid\na{sign}"),
            format!("~~~ mermaid\n{sign}\n~~~"),
            format!("> ~~~ mermaid\n> {sign}a\n> {sign}\n> ~~~\n\nb"),
        ] {
            let mut pane = pane(&text, Preview, 300.0);
            assert_eq!(pane.answer(&[state]), 1);
            pane.update(Scroll::Keep);
            let layout = pane.show();
            for (at, _) in text.match_indices(sign) {
                let passage = layout.passage(after(at)).unwrap();
                let part = passage.at..passage.at + sign.len();
                assert_eq!(&passage.text[part.clone()], sign);
                let [start, end] = passage.places(part);
                assert_eq!([start.offset, end.offset], [at, at + sign.len()]);
                let beside = |at, side| layout.beside(at, side).unwrap();
                assert_eq!(beside(end, Affinity::Before), None, "{text:?}");
                assert_eq!(beside(start, Affinity::After), None, "{text:?}");
            }
        }
    }
}

/// The first text is from `heavy_answers`, 2026-12-27.
#[test]
fn answers_agree_on_a_sign_in_what_cannot_be_drawn() {
    for text in [
        "\n~~~ mermaid\na\u{fffc}",
        "~~~ mermaid\n\u{fffc}\n~~~",
        "a ![\u{fffc} b\u{fffc}](a.png)\u{fffc}",
        "אבג![a\u{fffc} \u{2069}](a.png)12 ",
    ] {
        for state in [ExternalState::Failed, ExternalState::Blocked] {
            for (mode, width) in [(Live, 0.0), (Live, 300.0), (Preview, 0.0), (Preview, 300.0)] {
                let mut pane = pane(text, mode, width);
                assert_eq!(pane.answer(&[state]), 1);
                pane.update(Scroll::Keep);
                check(&pane, true);
            }
        }
    }
}

/// The blank that hangs over the edge is as wide as the rounding of a sum. From
/// `heavy_answers` with another seed, 2026-12-27.
#[test]
fn answers_agree_on_a_blank_without_a_width() {
    check(&pane("אבגe\u{301}\u{3000}$\n---\n", Live, 0.0), true);
}

#[test]
fn answers() {
    all_answers_agree(0x6a_0040, 1_500);
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_answers() {
    all_answers_agree(0x6a_1040, 150_000);
}
