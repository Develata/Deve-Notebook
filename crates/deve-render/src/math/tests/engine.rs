//! The store of results, its keys, and what the host gives.

use std::cell::RefCell;

use super::*;

const NOT_YET: Work = Work {
    hits: 0,
    parses: 0,
    layouts: 0,
    looks: 0,
};

/// An engine and an empty text of definitions, with nothing counted.
fn engine() -> (Engine, Definitions) {
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    assert_eq!(engine.work(), NOT_YET);
    (engine, none)
}

#[test]
fn a_stored_formula_is_neither_parsed_nor_laid_out() {
    let (mut engine, none) = engine();
    let first = engine.formula(ask(&none, r"\frac{a}{b}"), &bare);
    let once = Work {
        parses: 1,
        layouts: 1,
        ..NOT_YET
    };
    assert_eq!(engine.work(), once);
    // Another text with the same formula, as after an edit elsewhere.
    let source = String::from(r"\frac{a}{b}");
    let second = engine.formula(ask(&none, &source), &bare);
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(engine.work(), Work { hits: 1, ..once });
    engine.clear();
    let third = engine.formula(ask(&none, &source), &bare);
    assert_eq!(first, third);
    assert_eq!(engine.work().parses, 2);
}

#[test]
fn the_budget_is_kept() {
    let mut engine = Engine::new(0);
    let none = engine.definitions("");
    for _ in 0..2 {
        engine.formula(ask(&none, "a"), &bare);
    }
    assert_eq!(engine.work().hits, 0);
    let bytes = draw(r"\mathbb{1}").bytes();
    assert!(bytes > draw("1").bytes() + 15 * size_of::<Segment>());
}

/// Everything that a formula depends on is in the key.
#[test]
fn a_formula_depends_on_its_style_and_its_definitions() {
    let (mut engine, none) = engine();
    let source = r"\sum_n \a";
    let request = ask(&none, source);
    let display = engine.formula(request, &bare);
    let line = engine.formula(
        Request {
            display: false,
            ..request
        },
        &bare,
    );
    assert!(display.descent > line.descent);
    let one = engine.definitions(r"\newcommand{\a}{x}");
    let two = engine.definitions(r"\newcommand{\a}{y}");
    let mut seen = |definitions| {
        let formula = engine.formula(ask(definitions, source), &bare);
        signs(&formula.items)
    };
    assert_eq!(
        (seen(&none), seen(&one), seen(&two), seen(&one)),
        (
            r"∑n⟨\a⟩".to_owned(),
            "∑nx".to_owned(),
            "∑ny".to_owned(),
            "∑nx".to_owned(),
        )
    );
    assert_eq!(engine.work().hits, 2);
}

#[test]
fn definitions_with_an_error_are_not_used() {
    let (mut engine, _) = engine();
    for text in [
        r"\newcommand{\a}",
        r"\newcommand{\a}{x",
        r"\newcommand{\a}{x} y",
        r"\foo",
        "}",
        // Not finished, as while they are typed: each would take the first sign
        // of a formula, or change it.
        r"\let\a=",
        r"\let\a",
        r"\let",
        r"\futurelet",
        r"\noexpand",
        r"\deve@optional",
        r"\def\a",
        r"\newcommand{\a}[1]",
        r"\providecommand\a",
        r"\DeclareMathOperator{\a}",
        r"\DeclarePairedDelimiter\a{(}",
        r"\def\a{x}\mathbf",
        r"\displaystyle",
        r"\color{red}",
        "^",
        // It draws nothing, and every formula would have an error mark.
        r"\cline{1-2}",
    ] {
        let definitions = engine.definitions(text);
        assert!(definitions.error.is_some(), "{text}");
        let formula = engine.formula(ask(&definitions, "b"), &bare);
        assert_eq!(formula.state, State::Clean, "{text}");
        assert_eq!(signs(&formula.items), "b", "{text}");
    }
    let good = r"\def\R{\mathbb{R}} % the reals";
    let formula = with(good, r"\R^n");
    assert_eq!(signs(&formula.items), "Rn");
}

/// Two engines, each with a first text of its own, and each asked with both.
#[test]
fn definitions_mean_the_same_to_every_engine() {
    let mut engines = [Engine::new(1 << 20), Engine::new(1 << 20)];
    let x = engines[0].definitions(r"\newcommand{\a}{x}");
    let y = engines[1].definitions(r"\newcommand{\a}{y}");
    for engine in &mut engines {
        for _ in 0..2 {
            for (definitions, sign) in [(&x, "x"), (&y, "y")] {
                let formula = engine.formula(ask(definitions, r"\a"), &bare);
                assert_eq!(signs(&formula.items), sign);
            }
        }
        let work = engine.work();
        assert_eq!((work.hits, work.layouts), (2, 2));
    }
}

/// Eight texts are held. The ninth takes the place of the one that was used
/// longest ago, and of its formulas.
#[test]
fn the_formulas_of_old_definitions_go_with_them() {
    let (mut engine, _) = engine();
    let text = |n: usize| format!(r"\def\a{{{n}}}");
    let layouts = |engine: &mut Engine, n: usize| {
        let definitions = engine.definitions(&text(n));
        let before = engine.work().layouts;
        let formula = engine.formula(ask(&definitions, r"\a"), &bare);
        assert_eq!(signs(&formula.items), n.to_string());
        engine.work().layouts - before
    };
    let all = |range: std::ops::Range<usize>| vec![1; range.len()];
    let first: Vec<_> = (0..8).map(|n| layouts(&mut engine, n)).collect();
    assert_eq!(first, all(0..8));
    // Used again, so the second one is the oldest.
    assert_eq!(layouts(&mut engine, 0), 0);
    let [newest, second] = [0, 1].map(|n| Arc::downgrade(&engine.definitions(&text(n)).text.0));
    assert_eq!(layouts(&mut engine, 0), 0);
    (2..8).for_each(|n| assert_eq!(layouts(&mut engine, n), 0));
    assert_eq!((layouts(&mut engine, 0), layouts(&mut engine, 8)), (0, 1));
    assert_eq!(engine.definitions.len(), 8);
    // No key of a formula holds the text any more.
    assert_eq!(
        (newest.strong_count() > 0, second.strong_count()),
        (true, 0)
    );
    assert_eq!((layouts(&mut engine, 0), layouts(&mut engine, 1)), (0, 1));
}

#[test]
fn a_text_of_definitions_has_a_bound() {
    let (mut engine, _) = engine();
    let text = |len: usize| r"\def\a{x}".to_owned() + &" ".repeat(len - 9);
    assert_eq!(engine.definitions(&text(65_536)).error, None);
    assert!(engine.definitions(&text(65_537)).error.is_some());
}

/// A definition in a formula is local to it.
#[test]
fn a_formula_defines_nothing_for_the_next() {
    let (mut engine, none) = engine();
    engine.formula(ask(&none, r"\newcommand{\a}{x}\a"), &bare);
    engine.formula(ask(&none, r"\gdef\b{x}\b"), &bare);
    for source in [r"y\a", r"y\b"] {
        let formula = engine.formula(ask(&none, source), &bare);
        assert_eq!(formula.state, State::Marked, "{source}");
    }
}

#[test]
fn numbers_stand_aside_and_are_counted() {
    let (mut engine, none) = engine();
    let mut read = |source, taken| {
        let request = Request {
            taken,
            ..ask(&none, source)
        };
        let formula = engine.formula(request, &bare);
        let from = formula.numbers.map(|n| n.from as usize);
        let (body, aside) = formula.items.split_at(from.unwrap_or(formula.items.len()));
        (signs(body), signs(aside), formula.counted)
    };
    let is = |body: &str, aside: &str, counted| (body.to_owned(), aside.to_owned(), counted);
    let align = r"\begin{align}a\\b\end{align}";
    assert_eq!(read(align, 0), is("ab", "(1)(2)", 2));
    assert_eq!(read(align, 7), is("ab", "(8)(9)", 2));
    assert_eq!(read(r"\begin{align*}a\\b\end{align*}", 7), is("ab", "", 0));
    assert_eq!(
        read(r"\begin{align}a\nonumber\\b\end{align}", 0),
        is("ab", "(1)", 1)
    );
    assert_eq!(
        read(r"\begin{multline}a\\b\end{multline}", 0),
        is("ab", "(1)", 1)
    );
    // A tag takes no number from the count, in LaTeX either.
    assert_eq!(
        read(r"\begin{align}a\\b\tag{x}\\c\end{align}", 7),
        is("abc", "(8)(x)(9)", 2)
    );
    assert_eq!(
        read(r"\begin{align}a\tag*{(5)}\\b\\c\tag{}\end{align}", 0),
        is("abc", "(5)(1)()", 1)
    );
    assert_eq!(read(r"a\tag{x}", 0), is("a", "(x)", 0));
    assert_eq!(read(r"a\tag*{x}", 0), is("a", "x", 0));
    // Not the whole formula, so the number stays in its place.
    assert_eq!(read(r"x\begin{align}a\end{align}", 0), is("xa(1)", "", 1));
    // Without an environment the count changes nothing.
    let before = engine.work();
    for taken in [0, 1] {
        let request = Request {
            taken,
            ..ask(&none, "a+b")
        };
        engine.formula(request, &bare);
    }
    assert_eq!(engine.work().hits, before.hits + 1);
}

/// The numbers are on the lines of their rows, right-aligned in their column.
#[test]
fn a_number_is_on_the_line_of_its_row() {
    let formula = draw(r"\begin{align}\frac{a}{x}&=b\\c&=d\tag{long}\end{align}");
    let numbers = formula.numbers.expect("numbers");
    let (body, aside) = formula.items.split_at(numbers.from as usize);
    let line = |items: &[Item], sign: char| {
        let is_it = |item: &&Item| signs(std::slice::from_ref(item)) == sign.to_string();
        items.iter().find(is_it).expect("the sign").y
    };
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    assert!(near(line(body, 'b'), line(aside, '1')));
    assert!(near(line(body, 'd'), line(aside, 'o')));
    let ends = aside
        .iter()
        .filter(|item| signs(std::slice::from_ref(*item)) == ")");
    let ends: Vec<_> = ends.map(|item| item.x).collect();
    assert!(near(ends[0], ends[1]) && ends[0] < numbers.width);
    assert!(body.iter().all(|item| item.x < formula.width));
}

#[test]
fn the_host_draws_what_the_fonts_lack() {
    let asked = RefCell::new(String::new());
    let host = |c| {
        asked.borrow_mut().push(c);
        (c == '中').then_some(HostGlyph {
            width: 1.0,
            ascent: 0.88,
            descent: 0.12,
        })
    };
    let (mut engine, none) = engine();
    let formula = engine.formula(ask(&none, r"\text{中中}x"), &host);
    assert_eq!(formula.state, State::Clean);
    assert_eq!(
        formula.items[0].shape,
        Shape::Glyph {
            face: Face::Host('中'),
            scale: 1.0
        }
    );
    let x = find(&formula, 'x');
    assert!((x.x - 2.0).abs() < 1e-5, "{}", x.x);
    assert!((formula.ascent - 0.88).abs() < 1e-5 && (formula.descent - 0.12).abs() < 1e-5);
    // Asked once for each character, and not for those that are built in.
    let known = asked.take();
    assert_eq!(
        known.chars().collect::<std::collections::BTreeSet<_>>(),
        ['中'].into()
    );
    // A host without the character gets a box and an error mark.
    let formula = engine.formula(ask(&none, r"\text{文}x\mathbb{1}"), &host);
    assert_eq!(formula.state, State::Marked);
    assert_eq!(signs(&formula.items), "----x~");
    assert!(asked.take().chars().all(|c| c == '文'));
    assert_eq!(engine.work().parses, 2);
}

/// Fonts with infinite sizes exist.
#[test]
fn a_host_with_a_broken_font_is_not_believed() {
    let (mut engine, none) = engine();
    for width in [f32::INFINITY, f32::NAN, -1.0, 1e9] {
        let host = |_| {
            Some(HostGlyph {
                width,
                ascent: 1.0,
                descent: 0.0,
            })
        };
        engine.clear();
        let formula = engine.formula(ask(&none, "中"), &host);
        assert_eq!(formula.state, State::Marked);
        assert!(formula.width < 1.0);
    }
}
