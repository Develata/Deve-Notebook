//! What is displayed, and where it stands in the source.

use std::{ops::Range, sync::Arc};

use super::{document, settings};
use crate::{
    changes::{Affinity, Pos},
    externals::{Externals, Look as State, Of, Seen},
    math::{Engine, Formula, Uses},
    reveal::Reveal,
    settings::Mode::{self, Live, Preview, Source},
    shown::{Around, Cells, Shown, Thing, Way, is_silent},
    source::tests::{any_text, runner},
    text::{OBJECT, Style},
};

/// What each block of `text` displays.
fn shown(text: &str, mode: Mode) -> Vec<Shown> {
    touched(text, mode, &[])
}

/// The same, if these parts of the text are touched.
pub(super) fn touched(text: &str, mode: Mode, touches: &[Range<usize>]) -> Vec<Shown> {
    let mut math = Engine::new(1 << 20);
    let none = math.definitions("");
    let mut formula = |_, source: &str, display| -> Arc<Formula> {
        let request = crate::math::Request {
            definitions: &none,
            source,
            display,
            uses: &Uses::default(),
        };
        math.formula(request, &|_| None)
    };
    let alerts = settings(mode).alerts;
    let document = document(text);
    let mut externals = Externals::default();
    let mut external = |of: Of<'_>| externals.find(document.id(), of);
    let blocks = document.blocks().iter().map(|block| {
        let (at, len) = (block.at as usize, block.body.len as usize);
        let is_last = at + len == text.len();
        let own = touches
            .iter()
            .filter(|t| t.end >= at && (t.start < at + len || is_last));
        let own: Vec<_> = own.cloned().collect();
        let source = &text[at..at + len];
        let reveal = match own.is_empty() || mode != Live {
            true => Reveal::Nothing,
            false => Reveal::new(source, &block.body, at, &own, true),
        };
        let mut around = Around {
            mode,
            alerts: &alerts,
            reveal: &reveal,
            only: None,
            formula: &mut formula,
            external: &mut external,
        };
        let shown = Shown::new(source, &block.body, &mut around);
        let is_silent = is_silent(&block.body, mode, &reveal);
        assert_eq!(shown.units.is_empty(), is_silent);
        shown
    });
    blocks.collect()
}

/// The units of all blocks, with `$` for an object. Units are separated by `|`,
/// blocks by `/`, and in a table the cells by `&` and the rows by `=`. `~` is a
/// cell that the source does not have.
fn units(text: &str, mode: Mode) -> String {
    units_of(shown(text, mode))
}

pub(super) fn units_of(blocks: Vec<Shown>) -> String {
    let blocks = blocks.into_iter().map(|shown| {
        let units = shown.units.iter();
        let units = units.map(|u| &shown.text[u.shown.start as usize..u.shown.end as usize]);
        let units: Vec<_> = units.collect();
        let units = match shown.table.columns {
            0 => units.join("|"),
            columns => {
                let cells = shown
                    .table
                    .cells
                    .iter()
                    .map(|cell| match cell.units.is_empty() {
                        true => "~".to_owned(),
                        false => units[cell.units.clone()].join("|"),
                    });
                let cells: Vec<_> = cells.collect();
                let rows = cells.chunks(columns).map(|row| row.join("&"));
                rows.collect::<Vec<_>>().join("=")
            }
        };
        units.replace(OBJECT, "$")
    });
    blocks.collect::<Vec<_>>().join("/")
}

#[test]
fn lines_are_kept_in_live_and_flow_in_preview() {
    let text = "a *b*\nc  \nd\\\ne<br>f\n";
    assert_eq!(units(text, Live), "a b|c|d|e|f/");
    assert_eq!(units(text, Preview), "a b c|d|e|f/");
    assert_eq!(units(text, Source), "a *b*|c  |d\\|e<br>f/");
    // A `<br>` at the end of a line does not count twice, and two are two.
    assert_eq!(units("a<br>\nb", Live), "a|b");
    assert_eq!(units("a<br>\nb", Preview), "a|b");
    assert_eq!(units("a<br><br>b", Live), "a||b");
    assert_eq!(units("a  \n<br>b", Live), "a||b");
    // Nothing comes behind the last one.
    assert_eq!(units("a<br>", Live), "a");
    // A line that shows nothing is no line.
    assert_eq!(units("a\n[](u)\nb", Live), "a|b");
    assert_eq!(units("a\n[](u)\nb", Preview), "a b");
    assert_eq!(units("a\n[](u)", Preview), "a");
    assert_eq!(units("a\r\nb\rc", Live), "a|b|c");
}

/// CommonMark replaces it, and no font draws it. The text of a row is what a
/// screen reader gets, so it stands there in every kind of block.
#[test]
fn nul_is_shown_as_the_sign_for_it() {
    for (text, shown) in [
        ("a\0b", "a\u{fffd}b"),
        ("|\0|\n|-|", "|\u{fffd}|||-|"),
        ("`\0`", "`\u{fffd}`"),
        ("\0", "\u{fffd}"),
    ] {
        assert_eq!(units(text, Source), shown, "{text:?}");
    }
    assert_eq!(units("a\0b", Live), "a\u{fffd}b");
    assert_eq!(units("|\0|\n|-|", Live), "\u{fffd}");
}

#[test]
fn every_kind_of_block_has_its_lines() {
    assert_eq!(units("```rs\na\n\nb\n\n```", Live), "a||b|");
    assert_eq!(units("```rs\n```", Live), "");
    assert_eq!(units("    a\n     b", Preview), "a| b");
    assert_eq!(units("# a\nb\n===", Live), "a/b");
    assert_eq!(units("#\n***\n- \n", Live), "///");
    assert_eq!(units("<div>\n<!-- x -->\n</div>", Live), "<div>||</div>");
    assert_eq!(units("> [!TIP]\n> a", Live), "Tip/a");
    assert_eq!(units("- [x] a\n- b", Live), "$a/b");
    assert_eq!(units("a[^1]\n\n[^1]: b", Live), "a1//b");
    assert_eq!(units("|a|b|\n|-|-|\n|c|\n||d|e|", Live), "a&b=c&~=&d");
    assert_eq!(units("---\na: b\n---\n[c]: d", Live), "---|a: b|---/[c]: d");
    assert_eq!(units("---\na: b\n---\n[c]: d", Preview), "/");
    assert_eq!(units("a\n\n\n", Live), "a/||");
    assert_eq!(units("a\n\n\n", Preview), "a/");
    assert_eq!(units("", Live), "");
    let all = [("", Live), ("\n", Source), ("#", Live), ("[](u)", Live)];
    for (text, mode) in all {
        assert!(!shown(text, mode)[0].units.is_empty(), "{text:?}");
    }
    for (text, mode) in [
        ("<!-- a\nb -->", Live),
        ("\n", Preview),
        ("[a]: b", Preview),
    ] {
        assert!(shown(text, mode)[0].units.is_empty(), "{text:?}");
    }
}

#[test]
fn a_display_formula_is_a_line_of_its_own() {
    assert_eq!(units("a $x$ b", Live), "a $ b");
    for mode in [Live, Preview] {
        assert_eq!(units("a $$x$$ b", mode), "a |$|b");
        assert_eq!(units("$$x$$ $$y$$", mode), "$|$");
        assert_eq!(units("a\n$$x$$\nb", mode), "a|$|b");
        assert_eq!(units("$$x$$<br>b", mode), "$|b");
        assert_eq!(units("```math\nx\n```", mode), "$");
    }
    // Between it and the text beside it is no `\n`, and beside a line ending is
    // one.
    let text = |s: &str| shown(s, Live)[0].text.replace(OBJECT, "$");
    assert_eq!(text("a $$x$$ b"), "a $b");
    assert_eq!(text("a\n$$x$$\nb"), "a\n$\nb");
    assert_eq!(
        shown("a\n$$x$$\nb", Preview)[0].text.replace(OBJECT, "$"),
        "a$b"
    );
    // One that cannot be drawn is its source.
    assert_eq!(units("a $\\begin{x}$ b", Live), "a $\\begin{x}$ b");
    assert_eq!(units("$$\n\\begin{x}\n$$", Live), "$$|\\begin{x}|$$");
    assert_eq!(units("$\\def\\a{b}$", Preview), "$\\def\\a{b}$");
}

#[test]
fn styles_are_those_of_the_marks_around() {
    let looks = |text: &str| -> Vec<(String, u8)> {
        let shown = &shown(text, Live)[0];
        let ends = shown.looks.iter().skip(1).map(|l| l.start as usize);
        let ends = ends.chain([shown.text.len()]);
        let looks = shown.looks.iter().zip(ends);
        looks
            .map(|(l, end)| (shown.text[l.start as usize..end].to_owned(), l.style.0))
            .collect()
    };
    let bits = |styles: &[Style]| styles.iter().fold(0, |a, s| a | s.0);
    let (strong, slanted) = (Style::STRONG, Style::SLANTED);
    let want = [
        ("a ", bits(&[])),
        ("b ", bits(&[strong])),
        ("c", bits(&[strong, slanted])),
        ("d", bits(&[strong, slanted, Style::CODE])),
        (" e", bits(&[])),
    ];
    let want = want.map(|(text, style)| (text.to_owned(), style));
    assert_eq!(looks("a **b *c`d`*** e"), want);
    let link = looks("[a ~~b~~](u)");
    assert_eq!(link[0].1, bits(&[Style::LINK]));
    assert_eq!(link[1].1, bits(&[Style::LINK, Style::STRIKE]));
    assert_eq!(looks("a <b>")[1].1, bits(&[Style::CODE, Style::FAINT]));
    let failed = looks("a $\\begin{x}$ b");
    assert_eq!(failed[1].1, bits(&[Style::CODE, Style::ERROR]));
    assert_eq!(failed[2].1, 0);
}

#[test]
fn hidden_syntax_is_one_stop_with_two_names() {
    let shown = &shown("a**b** &fjlig; $x$", Live)[0];
    assert_eq!(shown.text.replace(OBJECT, "$"), "ab fj $");
    let name = |at, affinity| shown.name(0, at, affinity).offset;
    let names = |at| (name(at, Affinity::Before), name(at, Affinity::After));
    assert_eq!(names(1), (1, 3));
    assert_eq!(names(2), (4, 6));
    assert_eq!(names(3), (7, 7));
    assert_eq!(names(5), (14, 14));
    // At the ends there is one name.
    assert_eq!(names(0), (0, 0));
    assert_eq!(names(9), (18, 18));
    // Inside of a replacement no name is asked for, and a place goes to its ends.
    assert_eq!(shown.whole_around(4), Some(3..5));
    assert_eq!((shown.whole_around(3), shown.whole_around(9)), (None, None));
    assert_eq!(shown.place(9, Affinity::Before), 3);
    assert_eq!(shown.place(9, Affinity::After), 5);
    for affinity in [Affinity::Before, Affinity::After] {
        assert_eq!(shown.place(2, affinity), 1);
        assert_eq!(shown.place(5, affinity), 2);
        assert_eq!(shown.place(18, affinity), 9);
    }
    // A range that touches a replacement has all of it.
    assert_eq!(shown.cover(9..10), 3..5);
    assert_eq!(shown.cover(1..3), 1..1);
    assert_eq!(shown.cover(1..4), 1..2);
    assert_eq!(shown.cover(9..9), 3..3);
}

#[test]
fn hidden_syntax_at_the_ends_of_a_line_stays_with_it() {
    let shown = &shown("> *a*\n> b", Live)[0];
    assert_eq!(shown.text, "a\nb");
    let place = |at| shown.place(at, Affinity::After);
    let places: Vec<_> = (0..=9).map(place).collect();
    assert_eq!(places, [0, 0, 0, 0, 1, 1, 2, 2, 2, 3]);
    let name = |unit, at, affinity| shown.name(unit, at, affinity);
    let pos = |offset, affinity| Pos { offset, affinity };
    use Affinity::{After, Before};
    assert_eq!(name(0, 0, Before), pos(3, After));
    assert_eq!(name(0, 1, After), pos(4, Before));
    assert_eq!(name(1, 2, Before), pos(8, After));
    // An empty line has its end as the only place.
    let shown = &super::shown::shown("> a\n>  \n> b", Live)[1];
    assert_eq!(shown.name(0, 0, Before), pos(3, After));
}

#[test]
fn a_box_and_the_task_command_have_the_same_target_without_item_text() {
    for mode in [Live, Preview] {
        for (marker, checked) in [("[ ]", false), ("[X]", true), ("[x]", true)] {
            let plain = format!("- {marker}");
            let line = &shown(&plain, mode)[0];
            assert!(line.objects.is_empty());
            assert_eq!(line.text, marker);
            for sep in [" ", "\t", "\n", "\r", "\r\n", "\n  - child", "\r- next"] {
                let text = format!("{plain}{sep}");
                let line = &shown(&text, mode)[0];
                let [task] = line.objects.as_slice() else {
                    panic!("missing task in {mode:?} for {text:?}")
                };
                assert_eq!(task.thing, Thing::TaskBox { checked });
                let doc = document(&text);
                let range = task.source.start as usize..task.source.end as usize;
                assert_eq!(&text[range.clone()], marker);
                let plan = doc.set_checked(range, !checked).unwrap();
                assert_eq!(plan.edits(&doc).unwrap()[0].range, 3..4);
            }
        }
    }
}

#[test]
fn objects_and_links_know_their_source() {
    let text = "- [X] [a**b**](u) $x$[^1] [](v)\n\n[^1]: c";
    let shown = &shown(text, Live)[0];
    let source = |r: &std::ops::Range<u32>| &text[r.start as usize..r.end as usize];
    let objects = shown.objects.iter().map(|o| (source(&o.source), &o.thing));
    let objects: Vec<_> = objects.collect();
    assert!(matches!(
        objects[0],
        ("[X]", Thing::TaskBox { checked: true })
    ));
    assert!(matches!(objects[1], ("$x$", Thing::Formula(_))));
    assert!(matches!(objects[2], ("[^1]", Thing::Footnote)));
    assert_eq!(objects.len(), 3);
    // One without text is not shown.
    assert_eq!(shown.links.len(), 1);
    let link = &shown.links[0];
    // An address in the text of a link is no link of its own.
    assert_eq!(super::shown::shown("[www.a.b](u)", Live)[0].links.len(), 1);
    assert_eq!(source(&link.source), "[a**b**](u)");
    assert_eq!(
        &shown.text[link.shown.start as usize..link.shown.end as usize],
        "ab"
    );
}

/// The invariants of [`Shown`].
pub(super) fn check(source: &str, shown: &Shown) {
    let Cells { columns, cells } = &shown.table;
    if *columns > 0 {
        assert_eq!(cells.len() % columns, 0);
        let mut at = 0;
        for (i, cell) in cells.iter().enumerate() {
            assert_eq!(cell.units.start, at);
            at = cell.units.end;
            let is_after_none = i % columns > 0 && cells[i - 1].units.is_empty();
            assert!(!is_after_none || cell.units.is_empty(), "{cells:?}");
            assert!(i % columns > 0 || !cell.units.is_empty());
        }
        assert_eq!(at, shown.units.len());
    }
    if shown.units.is_empty() {
        assert!(shown.text.is_empty() && shown.pieces.is_empty());
        return;
    }
    let end = (source.len(), shown.text.len(), Way::Nothing);
    let pieces = shown.pieces.iter();
    let pieces = pieces.map(|p| (p.source as usize, p.shown as usize, p.way));
    let pieces: Vec<_> = pieces.chain([end]).collect();
    assert_eq!((pieces[0].0, pieces[0].1), (0, 0));
    for pair in pieces.windows(2) {
        let (of, to) = (pair[0], pair[1]);
        assert!(of.0 < to.0, "a piece of nothing");
        let (written, displayed) = (&source[of.0..to.0], &shown.text[of.1..to.1]);
        match of.2 {
            Way::Same => assert_eq!(written, displayed),
            Way::Whole => assert!(!displayed.is_empty()),
            Way::Nothing => assert_eq!(displayed, ""),
        }
    }
    for two in shown.links.windows(2) {
        assert!(two[0].shown.end <= two[1].shown.start, "one in another");
    }
    let mut at = 0;
    for (i, unit) in shown.units.iter().enumerate() {
        let between = &shown.text[at..unit.shown.start as usize];
        assert!(between.is_empty() || (between == "\n" && i > 0));
        at = unit.shown.end as usize;
        let text = &shown.text[unit.shown.start as usize..at];
        assert!(text.is_char_boundary(unit.hang as usize), "{text:?}");
        if text.is_empty() {
            assert!(i == 0 || between == "\n");
            assert!(shown.text[at..].is_empty() || shown.text[at..].starts_with('\n'));
            assert!(source.is_char_boundary(unit.home as usize));
        }
        if let Some(object) = unit.alone {
            assert_eq!(shown.objects[object as usize].shown, unit.shown);
            assert_eq!(text, "\u{fffc}");
        }
    }
    assert_eq!(at, shown.text.len());
    for object in &shown.objects {
        let text = &shown.text[object.shown.start as usize..object.shown.end as usize];
        assert!(is_text(&object.thing) || text == "\u{fffc}");
        assert_eq!(shown.cover(object.source.clone()), object.shown);
    }
}

/// Whether it is shown as text, and not as an [`OBJECT`].
pub(super) fn is_text(thing: &Thing) -> bool {
    let drawn = |seen: &Seen| matches!(seen.look, State::Open | State::Ready(_));
    match thing {
        Thing::Footnote => true,
        thing => thing.external().is_some_and(|seen| !drawn(seen)),
    }
}

/// The names of the stops, and the places of the offsets.
pub(super) fn check_names(source: &str, shown: &Shown) {
    let both = [Affinity::Before, Affinity::After];
    for (i, unit) in shown.units.iter().enumerate() {
        let text = &shown.text[unit.shown.start as usize..unit.shown.end as usize];
        let ends = text.char_indices().map(|(at, _)| at).chain([text.len()]);
        let mut last = 0;
        for at in ends.map(|at| unit.shown.start + at as u32) {
            if shown.whole_around(at).is_some() {
                continue;
            }
            let [before, after] = both.map(|affinity| shown.name(i, at, affinity));
            assert!(last <= before.offset && before.offset <= after.offset);
            last = after.offset;
            for name in [before, after] {
                assert!(source.is_char_boundary(name.offset));
                assert_eq!(shown.place(name.offset as u32, name.affinity), at);
            }
            // Between the two names is nothing that is shown.
            let hidden = shown.cover(before.offset as u32..after.offset as u32);
            assert!(hidden.is_empty());
        }
    }
    for affinity in both {
        let places = source
            .char_indices()
            .map(|(at, _)| at)
            .chain([source.len()]);
        let places = places.map(|at| shown.place(at as u32, affinity));
        assert!(places.clone().is_sorted());
        assert!(
            places
                .clone()
                .all(|at| shown.text.is_char_boundary(at as usize))
        );
        assert!(places.clone().all(|at| shown.whole_around(at).is_none()));
    }
}

fn every_place_has_a_stop_and_every_stop_a_place(seed: u64, cases: u32) {
    let run = runner(seed, cases).run(&any_text(), |text| {
        for mode in [Live, Preview, Source] {
            let document = document(&text);
            let shown = shown(&text, mode);
            for (block, shown) in document.blocks().iter().zip(&shown) {
                let source = &text[block.at as usize..][..block.body.len as usize];
                check(source, shown);
                check_names(source, shown);
            }
            if mode == Source {
                let lines = shown.iter().flat_map(|s| &s.units).count();
                let written = text.replace("\r\n", "\n");
                assert_eq!(lines, written.matches(['\n', '\r']).count() + 1);
            }
        }
        Ok(())
    });
    run.unwrap();
}

#[test]
fn places_and_stops() {
    every_place_has_a_stop_and_every_stop_a_place(0x6a_0030, 6_000);
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_places_and_stops() {
    every_place_has_a_stop_and_every_stop_a_place(0x6a_1030, 1_000_000);
}

/// The control: both checks refuse what they should.
#[test]
fn the_checks_reject_a_wrong_mapping() {
    let text = "a**b** &amp; c";
    let good = &shown(text, Live)[0];
    let rejects = |check: fn(&str, &Shown), change: &dyn Fn(&mut Shown)| {
        let mut shown = good.clone();
        change(&mut shown);
        let run = std::panic::AssertUnwindSafe(|| check(text, &shown));
        std::panic::catch_unwind(run).is_err()
    };
    assert!(!rejects(check, &|_| ()) && !rejects(check_names, &|_| ()));
    // `b` begins one byte too early in the source.
    assert!(rejects(check, &|s| s.pieces[2].source -= 1));
    assert!(rejects(check, &|s| s.units[0].shown.end -= 1));
    assert!(rejects(check, &|s| s.pieces.truncate(4)));
    // The asterisks before it are not said to be hidden.
    assert!(rejects(check_names, &|s| {
        s.pieces.remove(1);
    }));
    assert!(rejects(check_names, &|s| s.pieces.swap(0, 2)));
}

#[test]
fn d130_only_a_soft_break_between_han_signs_closes_up() {
    for (text, visible) in [
        ("中\n文", "中文"),
        ("中\r\n文", "中文"),
        ("**中**\n*文*", "中文"),
        ("中\n[文](u)", "中文"),
        ("𠀀\n𰀀", "𠀀𰀀"),
        ("中\u{e0100}\n文", "中\u{e0100}文"),
        ("中\nabc", "中 abc"),
        ("abc\n文", "abc 文"),
        ("中\n。", "中 。"),
        ("か\n文", "か 文"),
        ("中  \n文", "中|文"),
        ("中<br>文", "中|文"),
    ] {
        assert_eq!(units(text, Preview), visible, "{text:?}");
    }
    assert_eq!(units("中\n文", Live), "中|文");
    assert_eq!(units("中\n文", Source), "中|文");
}
