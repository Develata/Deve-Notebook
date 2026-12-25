//! Equation numbers and references through a document, whatever happened before
//! and however much is read.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use proptest::prelude::*;

use super::{
    numbered,
    pane::{Pane, after, by, resources},
};
use crate::{
    frame::{Progress, Report, Scroll},
    geometry::Size,
    math::{
        Census, Place, State, Value,
        tests::{names::Plain, signs},
    },
    numbers::Used,
    query::QueryError,
    settings::Mode::{self, Live, Preview, Source},
    shown::Thing,
    source::{model::What, tests::runner},
};

/// The formulas that are laid out in a pane, in the order of the text: what is
/// drawn, and whether they have the error mark.
fn formulas(pane: &Pane) -> Vec<(String, bool)> {
    let blocks = 0..pane.view.slots().len();
    let laid = blocks.filter_map(|block| pane.view.laid(block));
    let formulas = laid.flat_map(|laid| {
        let things = laid.shown.objects.iter().map(|object| &object.thing);
        things.filter_map(|thing| match thing {
            Thing::Formula(formula) => {
                Some((signs(&formula.items), formula.state == State::Marked))
            }
            _ => None,
        })
    });
    formulas.collect()
}

fn drawn(pane: &Pane) -> Vec<String> {
    formulas(pane).into_iter().map(|(signs, _)| signs).collect()
}

fn advance(pane: &mut Pane, portions: usize) -> Progress {
    let res = Rc::clone(&pane.res);
    let res = &mut res.borrow_mut();
    pane.view.advance(&pane.doc, res, portions).unwrap()
}

/// How often a formula was parsed.
fn parses(pane: &Pane) -> u64 {
    pane.res.borrow().math.work().parses
}

fn left(report: &Report) -> (usize, usize, bool) {
    (report.remaining, report.unread, report.scroll.exact)
}

/// `count` equations with the labels `e0`, `e1`, …, and a letter each.
fn equations(count: usize) -> String {
    let all: Vec<String> = (0..count)
        .map(|i| format!("$$\n\\begin{{equation}}x\\label{{e{i}}}\\end{{equation}}\n$$"))
        .collect();
    all.join("\n\n")
}

/// The sequence of the work item: an equation in front of others.
#[test]
fn a_reference_waits_for_the_last_equation() {
    let text = format!("first\n\n$\\eqref{{e199}}$\n\n{}", equations(200));
    let mut pane = Pane::new(&text, Live, 100.0, 120.0);
    let report = pane.update(Scroll::Keep);
    assert_eq!((report.unread, report.scroll.exact), (136, false));
    // The numbers are filled from the top, and the reference is empty.
    let before = drawn(&pane);
    assert_eq!(before[..3], ["", "x(1)", "x(2)"]);

    let progress = advance(&mut pane, 200);
    assert_eq!(progress.unread, 0);
    assert_eq!(pane.view.stamp(), Some(&report.stamp));
    assert_eq!(drawn(&pane), before);
    // It has laid out 64 blocks beside the 136 formulas. The one with the
    // reference is another one now, and counts again.
    assert!(progress.remaining > 100);

    let report = pane.update(Scroll::Keep);
    assert_eq!(report.unread, 0);
    assert_eq!(drawn(&pane)[..3], ["(200)", "x(1)", "x(2)"]);
    pane.finish();
    let report = pane.update(Scroll::Keep);
    assert_eq!(left(&report), (0, 0, true));

    // One more at the top, with the label of the last one.
    let read = parses(&pane);
    let new = "$$\n\\begin{equation}y\\label{e199}\\end{equation}\n$$\n\n";
    pane.edit(0..0, new);
    let report = pane.update(Scroll::To {
        at: after(0),
        align: crate::frame::Align::Start,
    });
    assert_eq!(report.unread, 0);
    let shown = formulas(&pane);
    let expected = ["y(1)", "(1)", "x(2)", "x(3)"].map(|signs| (signs.to_owned(), false));
    assert_eq!(shown[..4], expected);
    assert!(parses(&pane) - read <= 1 + shown.len() as u64);
    // The equations below read otherwise, and nothing else does.
    assert!(!report.scroll.exact && report.remaining > 190 && report.remaining <= 201);
    let end = pane.doc.text().len();
    pane.update(Scroll::To {
        at: after(end),
        align: crate::frame::Align::End,
    });
    assert_eq!(formulas(&pane).last(), Some(&("x(201)".to_owned(), true)));
}

#[test]
fn a_key_reads_what_it_changes() {
    let mut pane = Pane::new(&format!("text\n\n{}", equations(100)), Live, 100.0, 60.0);
    pane.update(Scroll::Keep);
    pane.finish();
    assert_eq!(left(&pane.update(Scroll::Keep)), (0, 0, true));
    let mut key = |at: &str, new: &str| {
        let at = pane.doc.text().find(at).unwrap();
        let before = (parses(&pane), pane.view.work());
        pane.edit(at..at, new);
        let report = pane.update(Scroll::Keep);
        let after = (parses(&pane), pane.view.work());
        ((after.0 - before.0, after.1 - before.1), left(&report))
    };
    // In the paragraph: no formula is read, and one block is laid out.
    assert_eq!(key("text", "a"), ((0, 1), (0, 0, true)));
    // In the first equation: it is read once.
    assert_eq!(key("x\\label", "y"), ((1, 1), (0, 0, true)));
    // A number less: those on screen are laid out, and the others wait.
    let ((_, blocks), (remaining, unread, _)) = key("\\label{e0}", "\\notag");
    assert!(blocks < 10 && unread == 0);
    assert_eq!(remaining as u64 + blocks, 100);
}

/// A tag is the same if another part of its formula changes, wherever its signs
/// stand in the source then.
#[test]
fn a_tag_is_what_it_reads() {
    let text = "$\\ref{t}$\n\n$$x\\tag{T$^2$ b}\\label{t}$$";
    let mut pane = Pane::new(text, Live, 100.0, 100.0);
    pane.update(Scroll::Keep);
    let mut key = |at: &str, new: &str| {
        let (at, work) = (pane.doc.text().find(at).unwrap(), pane.view.work());
        pane.edit(at..at, new);
        pane.update(Scroll::Keep);
        (pane.view.work() - work, drawn(&pane)[0].clone())
    };
    assert_eq!(key("x\\tag", "yy"), (1, "T2b".to_owned()));
    assert_eq!(key(" b}", "a"), (2, "T2ab".to_owned()));
}

/// Another width or another mode does not take the numbers away, however many
/// there are.
#[test]
fn what_is_read_stays_read() {
    let mut pane = Pane::new(&equations(150), Live, 100.0, 60.0);
    assert_eq!(pane.update(Scroll::Keep).unread, 86);
    pane.finish();
    pane.update(Scroll::Keep);
    let read = parses(&pane);
    pane.size = Size::new(90.0, 60.0).unwrap();
    assert_eq!(pane.update(Scroll::Keep).unread, 0);
    pane.settings.mode = Source;
    assert_eq!(pane.update(Scroll::Keep).unread, 0);
    pane.settings.mode = Preview;
    assert_eq!(pane.update(Scroll::Keep).unread, 0);
    assert_eq!(drawn(&pane)[0], "x(1)");
    assert_eq!(parses(&pane), read);
    // Another pane finds all of it as well.
    let text = pane.doc.text().to_owned();
    let mut other = Pane::with(&pane.res, &text, Live, 100.0, 60.0);
    other.update(Scroll::Keep);
    other.finish();
    assert_eq!(parses(&pane), read);

    // Other macros can say something else.
    pane.settings.macros = r"\newcommand{\eq}{\begin{equation}}".into();
    assert_eq!(pane.update(Scroll::Keep).unread, 86);
    // In `Source` nothing is read, and nothing waits.
    let mut source = Pane::new(&text, Source, 100.0, 60.0);
    let report = source.update(Scroll::Keep);
    assert_eq!((report.unread, parses(&source)), (0, 0));
    source.finish();
    assert_eq!(left(&source.update(Scroll::Keep)), (0, 0, true));
    source.settings.mode = Live;
    assert_eq!(source.update(Scroll::Keep).unread, 86);
}

/// Nothing on screen changes, and still there is news: now all is exact.
#[test]
fn the_last_formula_that_is_read_is_news() {
    let text = "$$\\begin{matrix}a\\end{matrix}$$\n\n".repeat(3);
    let mut pane = Pane::new(&text, Live, 100.0, 900.0);
    pane.view.ahead = 2;
    let first = pane.update(Scroll::Keep);
    assert_eq!(left(&first), (0, 1, false));
    let second = pane.update(Scroll::Keep);
    assert_eq!(left(&second), (0, 0, true));
    assert_ne!(first.stamp, second.stamp);
    assert_eq!(pane.update(Scroll::Keep).stamp, second.stamp);
}

/// Macros can have an environment or a reference that the formula does not show.
#[test]
fn macros_take_part() {
    let text = "$$\\eq{a}{x}$$\n\n$$\\eq{b}{y}$$\n\n$\\by{b}$";
    let mut pane = Pane::new(text, Live, 100.0, 200.0);
    pane.settings.macros =
        r"\newcommand{\eq}[2]{\begin{equation}#2\label{#1}\end{equation}}\newcommand{\by}[1]{\eqref{#1}}"
            .into();
    assert_eq!(left(&pane.update(Scroll::Keep)), (0, 0, true));
    assert_eq!(drawn(&pane), ["x(1)", "y(2)", "(2)"]);
}

/// Only what a formula depends on makes it another one.
#[test]
fn the_same_formula_is_laid_out_once() {
    let equation = "$$\\begin{equation}a\\end{equation}$$\n\n";
    let others = "$$\\begin{matrix}b\\end{matrix}$$\n\n$c$ $$x\\tag{T}$$\n\n";
    let mut pane = Pane::new(&[others, equation].concat().repeat(3), Live, 100.0, 900.0);
    pane.update(Scroll::Keep);
    let shown = ["b", "c", "x(T)", "a(1)", "b", "c", "x(T)", "a(2)"];
    assert_eq!(drawn(&pane)[..8], shown);
    assert_eq!(pane.res.borrow().math.work().layouts, 3 + 3);
}

/// A formula that the list leaves out has no number in the document, and one that
/// is not drawn takes one from the others.
#[test]
fn the_list_has_what_is_drawn() {
    let settings = super::settings(Preview);
    let some = Cell::new(0);
    let texts = prop_oneof![any_equations(12), super::pane::any_page(12)];
    let run = runner(0x6a_0082, 1_500).run(&texts, |text| {
        let mut math = crate::math::Engine::new(1 << 20);
        let definitions = math.definitions("");
        let document = super::document(&text);
        let (list, _) = numbered(&document, &mut math, &definitions);
        for (block, laid) in super::laid(&text, &settings, 100.0).iter().enumerate() {
            let used = laid.basis.used.iter().map(Used::census);
            // An inline formula can only refer.
            let speaks =
                |(_, census): &(u32, Census)| census.numbers > 0 || !census.labels.is_empty();
            let used: Vec<_> = used.filter(speaks).collect();
            let mut said = list.said(block);
            said.retain(speaks);
            prop_assert_eq!(&said, &used);
            some.set(some.get() + used.len());
        }
        Ok(())
    });
    run.unwrap();
    assert!(some.get() > 1_500, "{some:?}");
}

/// A display that shows nothing yet has a height, so it is laid out again when
/// there is something to show.
#[test]
fn a_reference_alone_waits() {
    for reference in ["$$\\eqref{b}$$", "$\\eqref{b}$"] {
        let text = format!("{reference}\n\n$$x\\tag{{T}}\\label{{b}}$$");
        for mode in [Live, Preview] {
            let mut pane = Pane::new(&text, mode, 100.0, 100.0);
            pane.view.ahead = 0;
            assert_eq!(pane.update(Scroll::Keep).unread, 1);
            assert_eq!(drawn(&pane), ["", "x(T)"]);
            assert!(pane.view.heights().get(0).height > 0);
            pane.finish();
            assert_eq!(left(&pane.update(Scroll::Keep)), (0, 0, true));
            assert_eq!(drawn(&pane), ["(T)", "x(T)"]);
        }
    }
}

// ---- After anything, the numbers are those of the text ----

/// Texts with few keys, so that labels meet their references and each other.
fn any_equations(pieces: usize) -> impl Strategy<Value = String> {
    let pieces_of = [
        "text ",
        "\n\n",
        "\n\n",
        "\n\n",
        "\n\n$$\\begin{equation}a\\label{a}\\end{equation}$$\n\n",
        "\n\n$$\\begin{equation}b\\label{b}\\end{equation}$$\n\n",
        "\n\n$$\n\\begin{align}c\\label{c}\\\\d\\notag\\\\e\\label{a}\\end{align}\n$$\n\n",
        "\n\n$$x\\tag{T}\\label{b}$$\n\n",
        "\n\n$$x\\tag{\\ref{a}$'$}\\label{c}$$\n\n",
        "$$\\begin{gather*}f\\end{gather*}$$",
        "$$\\begin{equation}h\\end{equation}$$",
        "$$\\sqrt{\\eqref{b}}$$",
        // Nothing but a reference: there is nothing to see while it waits.
        "\n\n$$\\eqref{b}$$\n\n",
        "\n\n$$\n\\ref{a}\n$$\n\n",
        "$\\ref{a}$",
        "$\\eqref{c}+\\ref{b}$",
        "$x\\begin{equation}y\\end{equation}$",
        "\n\n- $\\ref{c}$\n\n",
        "\n\n```math\n\\begin{equation}m\\label{b}\\end{equation}\n```\n\n",
        "$",
        "\\",
    ];
    let piece = prop::sample::select(pieces_of.to_vec());
    prop::collection::vec(piece, 0..pieces).prop_map(|v| v.concat())
}

#[derive(Clone, Debug)]
enum Act {
    Edit(f64, f64, String),
    Move(f32),
    Size(f32),
    Mode(Mode),
    Macros(bool),
    /// How many an update reads from now on.
    Ahead(usize),
    Advance(usize),
    Prepare(f64),
    Follow,
}

fn acts() -> impl Strategy<Value = Act> {
    let mode = prop::sample::select(vec![Live, Preview, Source]);
    prop_oneof![
        5 => (0.0..1.0f64, 0.0..0.3f64, any_equations(4)).prop_map(|(a, l, t)| Act::Edit(a, l, t)),
        2 => (-150.0..150.0f32).prop_map(Act::Move),
        1 => (60.0..150.0f32).prop_map(Act::Size),
        1 => mode.prop_map(Act::Mode),
        1 => any::<bool>().prop_map(Act::Macros),
        2 => (0usize..4).prop_map(Act::Ahead),
        4 => (0usize..8).prop_map(Act::Advance),
        3 => (0.0..1.0f64).prop_map(Act::Prepare),
        1 => Just(Act::Follow),
    ]
}

fn act(pane: &mut Pane, act: &Act) -> Scroll {
    let text = pane.doc.text().to_owned();
    let at = |part: f64| text.floor_char_boundary((part * (text.len() + 1) as f64) as usize);
    match act {
        Act::Edit(start, len, new) => {
            pane.edit(at(*start)..at((start + len).min(0.999)), new);
        }
        Act::Move(y) => return by(*y),
        Act::Size(width) => pane.size = Size::new(*width, pane.size.height()).unwrap(),
        Act::Mode(mode) => pane.settings.mode = *mode,
        Act::Macros(has) => {
            let macros = [r"\newcommand{\n}{\notag}", r"\newcommand{\t}{\tag{T}}"];
            pane.settings.macros = macros[usize::from(*has)].into();
        }
        Act::Ahead(count) => pane.view.ahead = *count,
        Act::Advance(portions) => {
            advance(pane, *portions);
        }
        Act::Prepare(part) => {
            let asked = pane.show().snap(after(at(*part)));
            if let Err(QueryError::NotLaidOut(need)) = asked {
                let res = Rc::clone(&pane.res);
                let res = &mut res.borrow_mut();
                pane.view.prepare(&pane.doc, res, &need).unwrap();
            }
        }
        Act::Follow => {
            pane.view.follow(&pane.doc).unwrap();
        }
    }
    Scroll::Keep
}

/// The formulas of a text and where they stand, from the top. The table has no part
/// in it.
struct Plainly {
    plain: Plain,
    places: HashMap<(usize, u32), Place>,
    tags: HashMap<(usize, u32, usize), Value>,
}

impl Plainly {
    fn read(pane: &Pane) -> Self {
        let math = &mut pane.res.borrow_mut().math;
        let definitions = math.definitions(&pane.settings.macros);
        let (mut plain, mut places) = (Plain::default(), HashMap::new());
        let mut tags = HashMap::new();
        for (i, block) in pane.doc.blocks().iter().enumerate() {
            for span in &block.body.spans {
                if let What::Math { display: true, tex } = span.what
                    && let Some(census) = math.census(&definitions, block.body.get(tex), true)
                {
                    for (j, value) in plain.scoped(&census) {
                        tags.insert((i, span.start, j), value);
                    }
                    places.insert((i, span.start), plain.take(&census));
                }
            }
        }
        Self {
            plain,
            places,
            tags,
        }
    }

    /// Whether what a block was drawn with is right: all of it if everything is
    /// read, and otherwise each part that is not empty.
    fn check(&self, block: usize, used: &[Used], is_whole: bool) -> Result<(), TestCaseError> {
        for own in used {
            let (at, census) = own.census();
            let place = self.places.get(&(block, at)).copied();
            let mut right = census.uses(place.unwrap_or_default(), &|key| self.plain.value(key));
            for (j, value) in right.values.iter_mut().enumerate() {
                if let Some(tag) = self.tags.get(&(block, at, j)) {
                    *value = tag.clone();
                }
            }
            let seen = own.uses();
            if is_whole {
                prop_assert_eq!(seen, &right);
                continue;
            }
            let nowhere = Place {
                taken: None,
                again: false,
            };
            let nothing = census.uses(nowhere, &|_| Value::Unknown);
            prop_assert!(seen.place == right.place || seen.place == nothing.place);
            prop_assert_eq!(seen.values.len(), right.values.len());
            for (value, right) in seen.values.iter().zip(&right.values) {
                prop_assert!(value == right || *value == Value::Unknown);
            }
        }
        Ok(())
    }
}

/// Checks everything that a pane keeps.
fn all_right(pane: &Pane, report: &Report) -> Result<(), TestCaseError> {
    let plainly = Plainly::read(pane);
    prop_assert!(pane.settings.mode != Source || report.unread == 0);
    for block in 0..pane.view.slots().len() {
        plainly.check(block, pane.view.used(block), report.unread == 0)?;
        if let Some(laid) = pane.view.laid(block) {
            plainly.check(block, &laid.basis.used, report.unread == 0)?;
        }
    }
    Ok(())
}

fn numbers_are_those_of_the_text(seed: u64, cases: u32) {
    let res = Rc::new(RefCell::new(resources()));
    let modes = prop::sample::select(vec![Live, Preview, Source]);
    let all = prop::collection::vec((acts(), any::<bool>()), 1..16);
    let input = (any_equations(20), modes, 0usize..4, all, 1usize..6);
    let run = runner(seed, cases).run(&input, |(text, mode, ahead, all, portion)| {
        let mut pane = Pane::with(&res, &text, mode, 100.0, 60.0);
        pane.view.ahead = ahead;
        let mut last = pane.update(Scroll::Keep);
        for (one, is_seen) in &all {
            let is_shown = !matches!(one, Act::Edit(..) | Act::Follow);
            let before = (pane.view.stamp().cloned(), drawn(&pane));
            let scroll = act(&mut pane, one);
            if is_shown {
                // No answer changes before the next update. More can be there.
                prop_assert_eq!(&pane.view.stamp().cloned(), &before.0);
                let now = drawn(&pane);
                let mut now = now.iter();
                prop_assert!(before.1.iter().all(|one| now.any(|new| new == one)));
            }
            pane.view.assert_sound();
            if !is_seen && matches!(one, Act::Advance(_) | Act::Prepare(_)) {
                // Several of them under one stamp, in any order.
                continue;
            }
            let report = pane.update(scroll);
            pane.view.assert_sound();
            all_right(&pane, &report)?;
            // The same stamp has the same report.
            let said = |report: &Report| (report.scroll, left(report));
            prop_assert!(report.stamp != last.stamp || said(&report) == said(&last));
            last = report.clone();
            if report.unread == 0 {
                let work = pane.view.work();
                prop_assert_eq!(pane.update(Scroll::Keep).stamp, report.stamp);
                prop_assert_eq!(pane.view.work(), work);
            }
        }

        // Portions of any size come to an end, and then all of it is exact.
        let stamp = pane.view.stamp().cloned();
        let mut most = 4 * (pane.view.slots().len() + pane.doc.text().len()) + 1;
        loop {
            let Progress {
                remaining, unread, ..
            } = advance(&mut pane, portion);
            pane.view.assert_sound();
            if (remaining, unread) == (0, 0) {
                break;
            }
            most -= 1;
            prop_assert!(most > 0, "it does not end");
        }
        prop_assert_eq!(&pane.view.stamp().cloned(), &stamp);
        let report = pane.update(Scroll::Keep);
        prop_assert_eq!(left(&report), (0, 0, true));
        all_right(&pane, &report)?;

        // The same as in a new pane that reads all at once.
        let mut new = Pane {
            view: pane.view.again(&pane.doc),
            doc: super::document(""),
            res: Rc::clone(&res),
            settings: pane.settings.clone(),
            size: pane.size,
            selections: Vec::new(),
            reveal: Vec::new(),
            is_down: false,
            now: pane.now,
            pause: pane.pause,
        };
        std::mem::swap(&mut new.doc, &mut pane.doc);
        new.update(Scroll::Keep);
        new.finish();
        new.update(Scroll::Keep);
        prop_assert_eq!(formulas(&new), formulas(&pane));
        prop_assert_eq!(new.screen(), {
            std::mem::swap(&mut new.doc, &mut pane.doc);
            let screen = pane.screen();
            std::mem::swap(&mut new.doc, &mut pane.doc);
            screen
        });
        for block in 0..new.view.slots().len() {
            let heights = [&new, &pane].map(|pane| pane.view.heights().get(block));
            prop_assert_eq!(heights[0], heights[1]);
        }
        Ok(())
    });
    run.unwrap();
}

#[test]
fn numbers_after_anything() {
    numbers_are_those_of_the_text(0x6a_0081, 1_500);
}

#[test]
#[ignore = "heavy: run in release at acceptance"]
fn heavy_numbers_after_anything() {
    numbers_are_those_of_the_text(0x6a_1081, 150_000);
}

fn d130_display(text: &str) -> Vec<(String, bool)> {
    let mut pane = Pane::new(text, Preview, 350.0, 600.0);
    pane.update(Scroll::Keep);
    formulas(&pane)
}

#[test]
fn d130_a_duplicate_cannot_change_the_first_label() {
    let text = "$$a\\tag{A}\\label{k}$$\n\n$$b\\tag{B}\\label{k}$$\n\n$\\ref{k}$";
    assert_eq!(
        d130_display(text),
        [
            ("a(A)".into(), false),
            ("b(B)".into(), true),
            ("A".into(), false)
        ]
    );
}

#[test]
fn d130_a_tag_and_an_ordinary_reference_in_the_same_formula_have_different_scopes() {
    let text = r"$$a\tag{A}\label{a}$$

$$\ref{b}\tag{\ref{a}\ref{b}}\label{c}$$

$$b\tag{B}\label{b}$$

$\ref{c}$";
    assert_eq!(
        d130_display(text),
        [
            ("a(A)".into(), false),
            ("B(A⟨b⟩)".into(), true),
            ("b(B)".into(), false),
            ("A⟨b⟩".into(), true)
        ]
    );
    let rows = r"$$\begin{align}a\label{x}\\b\tag{\ref{x}\ref{z}}\\c\label{z}\end{align}$$";
    assert_eq!(d130_display(rows), [("abc(1)(1⟨z⟩)(2)".into(), true)]);
}

#[test]
fn a_label_cannot_supply_the_value_of_its_own_tag() {
    for row in [r"a\label{x}\tag{\ref{x}}", r"a\tag{\ref{x}}\label{x}"] {
        let text = ["$$", row, "$$\n\n$\\ref{x}$"].concat();
        assert_eq!(
            d130_display(&text),
            [("a(⟨x⟩)".into(), true), ("⟨x⟩".into(), true)],
            "{row}"
        );
    }
}

#[test]
fn references_in_cells_tags_and_text_between_rows_keep_their_own_values() {
    let text = r"$$a\tag{A}\label{a}$$

$$\begin{align}\ref{b}\tag{\ref{a}}\\\intertext{\ref{c}}\ref{a}\tag{\ref{b}}\end{align}$$

$$b\tag{B}\label{b}$$

$$c\tag{C}\label{c}$$";
    let displays = d130_display(text);
    // The text splits the display into two groups. The number of the
    // first group is drawn before the text, then comes the second group.
    assert_eq!(displays[1], ("B(A)CA(⟨b⟩)".into(), true));
}

#[test]
fn d130_only_an_unmarked_empty_last_row_loses_its_number() {
    for (last, first, next) in [
        ("", "a(1)", "b(2)"),
        (r"\label{k}", "a(1)(2)", "b(3)"),
        (r"\tag{T}", "a(1)(T)", "b(2)"),
    ] {
        let text = format!(
            "$$\\begin{{align}}a\\\\{last}\\end{{align}}$$\n\n$$\\begin{{equation}}b\\end{{equation}}$$"
        );
        assert_eq!(
            d130_display(&text),
            [(first.into(), false), (next.into(), false)],
            "{last:?}"
        );
    }
}

/// A tag at the top is already final when its key is not below it yet.
/// An ordinary forward reference still waits. Moving the definition to
/// the top changes both, with a freeze while the pointer is down.
#[test]
fn d130_the_same_tag_is_rechecked_at_a_new_position() {
    let tagged = "$$x\\tag{\\eqref{k}}\\label{t}$$\n\n";
    let label = "$$\\begin{equation}y\\label{k}\\end{equation}$$\n\n";
    let mut pane = Pane::new(
        &format!("{tagged}{label}$\\ref{{t}}$"),
        Preview,
        300.0,
        450.0,
    );
    pane.view.ahead = 1;
    let first = pane.update(Scroll::Keep);
    assert_eq!(first.unread, 1);
    assert_eq!(formulas(&pane)[0], ("x(⟨(k)⟩)".into(), true));
    pane.finish();
    pane.update(Scroll::Keep);
    assert_eq!(formulas(&pane)[0], ("x(⟨(k)⟩)".into(), true));
    pane.is_down = true;
    pane.update(Scroll::Keep);
    pane.edit(0..0, label);
    pane.update(Scroll::Keep);
    assert_eq!(formulas(&pane)[1], ("x(⟨(k)⟩)".into(), true));
    pane.is_down = false;
    pane.update(Scroll::Keep);
    pane.finish();
    pane.update(Scroll::Keep);
    assert_eq!(formulas(&pane)[1], ("x((1))".into(), false));
}
