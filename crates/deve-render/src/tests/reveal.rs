//! What the selections show as source.

#![allow(clippy::single_range_in_vec_init, reason = "lists of ranges")]

use std::ops::Range;

use proptest::prelude::*;

use super::{
    document,
    pane::{Pane, after, any_page, any_touches, caret, offset},
    shown::{check, check_names, touched, units_of},
};
use crate::{
    frame::{Scroll, Selection},
    reveal::Reveal,
    settings::Mode::{Live, Preview, Source},
    source::{
        model::{Body, Kind, MarkKind, What},
        tests::runner,
    },
    text::Style,
};

/// The units of all blocks if the place of `¦` in `text` is touched, or all
/// between two of them.
fn units(text: &str) -> String {
    let parts: Vec<&str> = text.split('¦').collect();
    let at = parts[0].len();
    let touch = match parts[..] {
        [_, _] => at..at,
        [_, between, _] => at..at + between.len(),
        _ => panic!("one or two marks"),
    };
    units_of(touched(&parts.concat(), Live, &[touch]))
}

#[test]
fn a_line_is_source_if_a_caret_touches_it() {
    assert_eq!(units("*a* `b`\n*c¦*\n*d*"), "a b|*c*|d");
    assert_eq!(units("*a*¦\n*c*"), "*a*|c");
    assert_eq!(units("*a*\n¦*c*"), "a|*c*");
    assert_eq!(units("*a*\n*¦c*\n*d¦*\n*e*"), "a|*c*|*d*|e");
    // The end of a block is not the start of the next one.
    assert_eq!(units("*a*\n¦\n*b*\n"), "a//b/");
    assert_eq!(units("*a*¦\n\n*b*\n"), "*a*//b/");
    assert_eq!(units("*a*\n\n¦*b*\n"), "a//*b*/");
    // A line ending of two bytes is one, also with a caret inside of it.
    assert_eq!(units("*a*\r¦\n*b*"), "*a*|b");
    assert_eq!(units("*a*\r\n¦*b*"), "a|*b*");
    assert_eq!(units("*a*\r¦*b*"), "a|*b*");
    // The blanks and the sign of a hard line ending are there too.
    assert_eq!(units("a¦  \nb"), "a  |b");
    assert_eq!(units("a¦\\\nb"), "a\\|b");
    assert_eq!(units("a¦<br>b\nc"), "a<br>b|c");
    assert_eq!(units("a&amp;\\*¦ <!-- b -->"), "a&amp;\\* <!-- b -->");
    assert_eq!(units("a\0¦"), "a\u{fffd}");
    assert_eq!(
        units("[a](u)¦ ![b](v) [^1]\n\n[^1]: c"),
        "[a](u) ![b](v) [^1]//c"
    );
}

#[test]
fn nothing_is_shown_in_half() {
    // What crosses a line ending takes the next line along, and so on.
    assert_eq!(
        units("*a¦ **b\nc** d* *e\nf* g\n*h*"),
        "*a **b|c** d* *e|f* g|h"
    );
    assert_eq!(
        units("*x*\n*a **b\nc** d* *e\nf* ¦g\n*h*"),
        "x|*a **b|c** d* *e|f* g|h"
    );
    assert_eq!(units("a¦ $x\n+y$ *b*\n*c*"), "a $x|+y$ *b*|c");
    assert_eq!(
        units("*a*\n$$\n\\frac{a}{b}¦\n$$\n*c*"),
        "a|$$|\\frac{a}{b}|$$|c"
    );
    assert_eq!(units("a <!-- b\n¦c --> d\n*e*"), "a <!-- b|c --> d|e");
    assert_eq!(units("*a*\n[b](¦\nu)\n*c*"), "a|[b](|u)|c");
    // A heading has its marks, on either side.
    assert_eq!(units("# a¦ #"), "# a #");
    assert_eq!(units("*a¦*\nb\n==="), "*a*|b|===");
}

#[test]
fn blocks_are_source_as_a_whole() {
    assert_eq!(units("```rs\na¦\n\n```"), "```rs|a||```");
    assert_eq!(units("    a¦\n    b"), "    a|    b");
    assert_eq!(units("```math\nx¦\n```"), "```math|x|```");
    assert_eq!(units("<!-- a¦ -->"), "<!-- a -->");
    assert_eq!(units("***¦\n*a*"), "***/a");
    assert_eq!(units("> [!TIP]¦\n> *a*"), "> [!TIP]/a");
    assert_eq!(units("> [!TIP]\n> *a*¦"), "Tip/> *a*");
    assert_eq!(units("---\na: b¦\n---\n[c]: d"), "---|a: b|---/[c]: d");
    assert_eq!(units("- [x] a¦\n- *b*"), "- [x] a/b");
    assert_eq!(units("> *a*\n>¦\n> *b*"), "a/>/b");
    assert_eq!(units("¦- a\n\n***\n<!-- b -->\n¦"), "- a//***/<!-- b -->/");
}

/// An edit elsewhere lays out nothing but its own block.
#[test]
fn source_that_stays_is_not_laid_out_again() {
    let mut pane = Pane::new("a\n\n*b*\n\nc", Live, 100.0, 500.0);
    pane.selections = vec![caret(after(4))];
    pane.update(Scroll::Keep);
    let work = pane.view.work();
    pane.edit(0..1, "x\n\ny");
    pane.update(Scroll::Keep);
    assert_eq!(pane.show().revealed(), [6..10]);
    assert_eq!(pane.view.work(), work + 3);
}

#[test]
fn only_live_reveals() {
    for (mode, text) in [(Preview, "a/"), (Source, "*a*/")] {
        assert_eq!(units_of(touched("*a*\n", mode, &[0..3])), text);
        let mut pane = Pane::new("*a*\n", mode, 100.0, 50.0);
        pane.selections = vec![caret(after(1))];
        pane.update(Scroll::Keep);
        let all = 0..4;
        let revealed = if mode == Source { &[all][..] } else { &[] };
        assert_eq!(pane.show().revealed(), revealed);
    }
}

#[test]
fn syntax_is_faint_and_text_keeps_its_style() {
    let text = "**a** `b` [c](u) $x$";
    let shown = &touched(text, Live, &[0..0])[0];
    let bits = |styles: &[Style]| styles.iter().fold(0, |a, s| a | s.0);
    let ends = shown.looks.iter().skip(1).map(|l| l.start as usize);
    let looks = shown.looks.iter().zip(ends.chain([text.len()]));
    let looks = looks.map(|(l, end)| (&text[l.start as usize..end], l.style.0));
    let faint = bits(&[Style::FAINT]);
    let want = [
        ("**", faint),
        ("a", bits(&[Style::STRONG])),
        ("**", faint),
        (" ", 0),
        ("`", faint),
        ("b", bits(&[Style::CODE])),
        ("`", faint),
        (" ", 0),
        ("[", faint),
        ("c", bits(&[Style::LINK])),
        ("](u)", faint),
        (" ", 0),
        ("$x$", bits(&[Style::CODE])),
    ];
    assert_eq!(looks.collect::<Vec<_>>(), want);
    // The link is on all of its source.
    let link = &shown.links[0];
    assert_eq!((&link.shown, &link.source), (&(10..16), &(10..16)));
}

/// The left edge of each letter of `letters` on screen.
fn lefts(pane: &Pane, letters: &str) -> Vec<f32> {
    let text = pane.doc.text();
    let at = letters.chars().map(|c| after(text.find(c).unwrap()));
    let layout = pane.show();
    at.map(|at| layout.caret(at).unwrap().x).collect()
}

/// A caret that goes through a list and a quote moves nothing.
#[test]
fn markers_hang_in_the_indentation() {
    let text = "- a w w w w w w w w w w w w w w w w w w w w w w w w w w w w\n- [ ] b\n  1. c\n\n> - d\n>   e $$\n>   x\n>   $$\n";
    let mut pane = Pane::new(text, Live, 240.0, 1000.0);
    pane.update(Scroll::Keep);
    let (all, lines) = (lefts(&pane, "abcde"), pane.screen());
    let mut moved = |letter: &str| {
        pane.selections = vec![caret(after(text.find(letter).unwrap()))];
        pane.update(Scroll::Keep);
        let now = lefts(&pane, "abcde");
        let moved = all.iter().zip(now).map(|(a, b)| b - a);
        (moved.collect::<Vec<_>>(), pane.screen())
    };
    let (still, seen) = moved("a");
    assert_eq!(still, [0.0; 5]);
    // The row begins with the marker, 5.5 further left, and nothing else moves.
    assert_eq!(seen[0].0, format!("- {}", lines[0].0));
    assert_eq!(seen[0].1.x, lines[0].1.x - 5.5);
    assert_eq!(seen[1..], lines[1..]);
    // `[ ]` with its blanks is 11 wide, and the box 12.5.
    assert_eq!(moved("b").0, [0.0, -1.5, 0.0, 0.0, 0.0]);
    assert_eq!(moved("c").0, [0.0; 5]);
    assert_eq!(moved("d").0, [0.0; 5]);
    // Inside of the formula too: `>   ` has the four bytes that hang.
    let (still, seen) = moved("x");
    assert_eq!(still, [0.0; 5]);
    let rows = seen.iter().rev().skip(1).take(3).map(|l| (&l.0[..], l.1.x));
    let rows: Vec<_> = rows.collect();
    assert_eq!(
        rows.iter().map(|r| r.0).collect::<Vec<_>>(),
        [">   $$", ">   x", ">   e $$"]
    );
    assert!(rows.iter().all(|r| r.1 == rows[0].1), "{rows:?}");
}

/// A marker that is wider than the indentation moves the text, and one that is
/// source has no other marker beside it.
#[test]
fn markers_are_there_once() {
    let mut pane = Pane::new("- a\n- b\n\n***\n", Live, 240.0, 1000.0);
    pane.settings.metrics.indent = crate::Length::new(5.0).unwrap();
    pane.selections = vec![caret(after(0))];
    pane.update(Scroll::Keep);
    assert_eq!(lefts(&pane, "ab"), [5.5, 5.0]);
    let frames = |pane: &Pane, block| pane.view.laid(block).unwrap().frames.len();
    assert_eq!(
        [frames(&pane, 0), frames(&pane, 1), frames(&pane, 3)],
        [0, 1, 1]
    );
    pane.selections = vec![caret(after(9))];
    pane.update(Scroll::Keep);
    assert_eq!(
        [frames(&pane, 0), frames(&pane, 1), frames(&pane, 3)],
        [1, 1, 0]
    );
    // Code keeps its panel, and a heading its height.
    for (text, high) in [("```\na\n```", 3.0 * 16.0 + 8.0), ("# a", 60.0)] {
        let mut pane = Pane::new(text, Live, 80.0, 1000.0);
        pane.selections = vec![caret(after(0))];
        let report = pane.update(Scroll::Keep);
        assert_eq!(report.scroll.content.height(), high, "{text:?}");
        assert_eq!(frames(&pane, 0), usize::from(high < 60.0));
    }
}

/// More blanks in an empty line of a quote move the caret.
#[test]
fn blanks_in_an_empty_line_are_seen() {
    let x = |text: &str| {
        let mut pane = Pane::new(text, Live, 240.0, 100.0);
        pane.selections = vec![caret(after(text.len()))];
        pane.update(Scroll::Keep);
        pane.show().caret(after(text.len())).unwrap().x
    };
    // Behind the marker it is where the text will be.
    assert_eq!(
        (x("> a\n>"), x("> a\n> "), x("> a\n>  ")),
        (20.0, 20.0, 22.5)
    );
    assert_eq!((x("a\n\n"), x("a\n\n  ")), (0.0, 5.0));
}

/// Only the blocks that are shown otherwise are laid out again.
#[test]
fn a_caret_that_moves_lays_out_what_it_touches() {
    let mut pane = Pane::new(&"*a* b\n\n".repeat(100), Live, 80.0, 100.0);
    pane.update(Scroll::Keep);
    pane.finish();
    pane.update(Scroll::Keep);
    let mut work = |offset| {
        let before = pane.view.work();
        pane.selections = vec![caret(after(offset))];
        let report = pane.update(Scroll::Keep);
        (pane.view.work() - before, report.remaining)
    };
    assert_eq!(work(0), (1, 0));
    // In the same line there is nothing to do.
    assert_eq!(work(3), (0, 0));
    assert_eq!(work(7), (2, 0));
    // One far away is an estimate, until it is laid out.
    assert_eq!(work(7 * 90), (1, 1));
    assert_eq!(pane.show().revealed(), [630..636]);
    let all = 7 * 100;
    let every = Selection {
        anchor: after(0),
        head: after(all),
    };
    pane.selections = vec![every];
    let report = pane.update(Scroll::Keep);
    let is_open = |block: &usize| pane.view.laid(*block).is_none();
    let open = (0..200).step_by(2).filter(is_open).count();
    assert_eq!(report.remaining, open);
    assert!(open > 80);
    assert!(!report.scroll.exact);
    assert_eq!(pane.show().revealed(), [0..all]);
    pane.finish();
    assert!(pane.update(Scroll::Keep).scroll.exact);
}

/// A caret in a block that shows nothing opens it, and it closes behind the caret.
#[test]
fn a_hidden_comment_opens() {
    let mut pane = Pane::new("a\n\n<!-- b\nc -->\n\nd", Live, 80.0, 1000.0);
    let high = pane.update(Scroll::Keep).scroll.content.height();
    pane.selections = vec![caret(after(5))];
    let open = pane.update(Scroll::Keep).scroll.content.height();
    assert_eq!(open - high, 32.0);
    let at = pane.show().snap(after(5));
    assert_eq!(at, Ok(after(5)));
    pane.selections.clear();
    let closed = pane.update(Scroll::Keep);
    assert_eq!(
        (closed.scroll.content.height(), closed.remaining),
        (high, 0)
    );
}

// ---- Against a plain second reading ----

/// The lines of a text, each with its ending.
fn lines(text: &str) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut from = 0;
    let bytes = text.as_bytes();
    for i in 0..bytes.len() {
        let is_end = bytes[i] == b'\n' || bytes[i] == b'\r' && bytes.get(i + 1) != Some(&b'\n');
        if is_end {
            lines.push(from..i + 1);
            from = i + 1;
        }
    }
    if from < bytes.len() || lines.is_empty() {
        lines.push(from..bytes.len());
    }
    lines
}

/// Marks lines until nothing changes. `touches` are relative to the block.
fn plainly(source: &str, body: &Body, touches: &[Range<usize>]) -> Vec<bool> {
    let lines = lines(source);
    let last = lines.len() - 1;
    // At the end of a line with an ending one is in the next one.
    let ends =
        |i: usize| lines[i].end - usize::from(i < last || source[..].ends_with(['\n', '\r']));
    let is_touched = |i: usize| {
        let is_on = |t: &Range<usize>| t.start <= ends(i) && t.end >= lines[i].start;
        touches.iter().any(is_on)
    };
    let mut marked: Vec<bool> = (0..lines.len()).map(is_touched).collect();
    if !matches!(body.kind, Kind::Paragraph | Kind::Blank { .. }) {
        return vec![true; lines.len()];
    }
    let marks = body.marks.iter().filter(|m| m.kind != MarkKind::Task);
    let marks = marks.map(|m| m.start as usize..m.end as usize);
    let spans = body.spans();
    let spans = spans.filter(|(_, what)| matches!(what, What::Math { .. } | What::Comment));
    let whole: Vec<_> = marks.chain(spans.map(|(range, _)| range)).collect();
    loop {
        let before = marked.clone();
        for one in &whole {
            let own = |i: &usize| lines[*i].start < one.end && one.start < lines[*i].end;
            let own: Vec<usize> = (0..lines.len()).filter(own).collect();
            if own.iter().any(|i| marked[*i]) {
                own.iter().for_each(|i| marked[*i] = true);
            }
        }
        if marked == before {
            return marked;
        }
    }
}

fn parts_are_lines(seed: u64, cases: u32) {
    let input = (any_page(8), any_touches());
    let run = runner(seed, cases).run(&input, |(text, touches)| {
        let ranges = touches
            .iter()
            .map(|(start, long)| offset(&text, *start)..offset(&text, (start + long).min(0.9999)));
        let ranges: Vec<_> = ranges.collect();
        let doc = document(&text);
        let shown = touched(&text, Live, &ranges);
        for (block, shown) in doc.blocks().iter().zip(&shown) {
            let (at, len) = (block.at as usize, block.body.len as usize);
            let source = &text[at..at + len];
            check(source, shown);
            check_names(source, shown);
            let is_last = at + len == text.len();
            let own = ranges
                .iter()
                .filter(|r| r.end >= at && (r.start < at + len || is_last));
            let own: Vec<_> = own.cloned().collect();
            // One around a block shows all of it, also a table by its cells and
            // whatever else is selected.
            let all: Vec<_> = own.iter().cloned().chain([at..at + len]).collect();
            for (touches, cells) in [(&all[..], true), (&all, false), (&all[own.len()..], true)] {
                let reveal = Reveal::new(source, &block.body, at, touches, cells);
                prop_assert_eq!(reveal == Reveal::All, len > 0, "{:?}", source);
            }
            if own.is_empty() || matches!(block.body.kind, Kind::Table { .. }) {
                continue;
            }
            let reveal = Reveal::new(source, &block.body, at, &own, true);
            let relative = |r: &Range<usize>| r.start.saturating_sub(at)..r.end.saturating_sub(at);
            let relative: Vec<_> = own.iter().map(relative).collect();
            let marked = plainly(source, &block.body, &relative);
            for (line, marked) in lines(source).into_iter().zip(&marked) {
                for i in line {
                    prop_assert_eq!(reveal.at(i as u32).0, *marked, "{:?} {}", source, i);
                }
            }
            // Every line that is source is a unit, as it is written.
            let units = shown.units.iter();
            let units = units.map(|u| &shown.text[u.shown.start as usize..u.shown.end as usize]);
            let mut units: Vec<_> = units.collect();
            for (line, _) in lines(source).into_iter().zip(&marked).filter(|l| *l.1) {
                let line = source[line]
                    .trim_end_matches(['\n', '\r'])
                    .replace('\0', "\u{fffd}");
                let found = units.iter().position(|unit| *unit == line);
                prop_assert!(found.is_some(), "{:?} is not in {:?}", line, units);
                units.drain(..=found.unwrap());
            }
            if marked.iter().all(|m| *m) {
                // The last line of a text that ends with an empty one.
                let is_end = units.is_empty() || is_last && units == [""];
                prop_assert!(is_end, "{:?}", units);
            }
        }
        Ok(())
    });
    run.unwrap();
}

#[test]
fn parts() {
    parts_are_lines(0x6a_0050, 4_000);
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_parts() {
    parts_are_lines(0x6a_1050, 500_000);
}
