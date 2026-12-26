use std::sync::Arc;

use proptest::{prelude::*, sample::select, test_runner::RngSeed};

use super::*;
use crate::math::{Engine, Formula, HostGlyph, Request, State, Uses};

fn draw(source: &str) -> Arc<Formula> {
    let mut engine = Engine::new(0);
    let definitions = engine.definitions("");
    let request = Request {
        definitions: &definitions,
        source,
        display: true,
        uses: &Uses::default(),
    };
    let glyph = HostGlyph {
        width: 1.0,
        ascent: 0.8,
        descent: 0.2,
    };
    engine.formula(request, &|_| Some(glyph))
}

/// Marks the two seams of `left`, `=` and `right`: the text and the ranges.
fn split(left: &str, blank: [&str; 2], right: &str) -> (String, [Range<usize>; 2]) {
    let at = left.len();
    let equals = at + blank[0].len();
    let text = format!("{left}{}={}{right}", blank[0], blank[1]);
    (text, [at..equals, equals + 1..equals + 1 + blank[1].len()])
}

fn may_join(left: &str, right: &str, macros: Option<&str>) -> bool {
    let (text, seams) = split(left, ["\n", "\n"], right);
    mean_nothing(&text, seams.into_iter(), macros)
}

fn words(list: &'static str) -> Vec<&'static str> {
    list.split(' ').collect()
}

/// A formula without an error, made of every command of the tables.
fn any_formula() -> impl Strategy<Value = String> {
    let letters = select(vec![
        "a", "7", "x'", "+", "(", ")", ",", "\u{2264}", "\u{4e2d}",
    ]);
    let symbols = select(vec![r"\{", r"\}", r"\|", r"\,", r"\ ", r"\!", r"\%", r"\#"]);
    let leaf = prop_oneof![
        3 => letters.prop_map(str::to_owned),
        1 => symbols.prop_map(str::to_owned),
        4 => select(words(SIGNS)).prop_map(|name| format!(r"\{name} ")),
        1 => select(words(LIMITS)).prop_map(|name| format!(r"\sum\{name}_a^b ")),
        1 => (select(words(SIZES)), select(vec!["(", r"\|", r"\rangle "]))
            .prop_filter("they come in pairs", |(name, _)| {
                !["left", "right", "middle"].contains(name)
            })
            .prop_map(|(name, sign)| format!(r"\{name}{sign}")),
    ];
    leaf.prop_recursive(3, 24, 4, |inner| {
        let many = prop::collection::vec(inner.clone(), 1..4).prop_map(|all| all.concat());
        prop_oneof![
            3 => many.clone(),
            2 => (select(words(ONE)), many.clone()).prop_map(|(name, a)| {
                // In text a command of mathematics is an error.
                let a = if name.starts_with("text") { "if  b" } else { &a };
                format!(r"\{name}{{{a}}}")
            }),
            2 => (select(words(TWO)), many.clone(), many.clone())
                .prop_map(|(name, a, b)| format!(r"\{name}{{{a}}}{{{b}}}")),
            1 => (many.clone(), many.clone())
                .prop_map(|(a, b)| format!(r"\left({a}\middle|{b}\right]")),
            1 => (select(words(ENVIRONMENTS)), many.clone(), many)
                .prop_map(|(name, a, b)| {
                    let columns = match name {
                        "array" => "{cc}",
                        "alignedat" => "{1}",
                        _ => "",
                    };
                    let rows = if name == "gathered" {
                        format!(r"{a}\\ {b}")
                    } else {
                        format!(r"{a}&{b}\\ {b}&{a}")
                    };
                    format!(r"\begin{{{name}}}{columns}{rows}\end{{{name}}}")
                }),
        ]
    })
}

/// What can stand before the first seam and wants more, and what it is part of.
const OPEN: &[&str] = &[
    "",
    "^",
    "_",
    "a'",
    r"\frac",
    r"\frac{a}",
    r"\sqrt",
    r"\sqrt[3]",
    r"\hat",
    r"\mathbb",
    r"\text",
    r"\operatorname",
    r"\dots",
    r"\cdots",
    r"\displaystyle",
    r"\sum\limits_a^",
    r"\overset{a}",
];

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 400,
        rng_seed: RngSeed::Fixed(0x6a_0053),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn a_joined_formula_is_laid_out_like_the_formula_before(
        left in any_formula(),
        open in select(OPEN),
        blank in prop::array::uniform2(select(vec!["\n", " \n", "\r\n\t ", "\r"])),
        right in any_formula(),
    ) {
        let (before, seams) = split(&format!("{left}{open}"), blank, &right);
        // A control space at the seam loses its space.
        let is_cut = open.is_empty() && left.ends_with(r"\ ");
        if is_cut {
            return Ok(());
        }
        prop_assert!(mean_nothing(&before, seams.into_iter(), Some("")), "{before:?}");
        let old = draw(&before);
        let new = draw(&format!("{left}{open}={right}"));
        // RaTeX marks `\frac` if its second argument is a command with its own.
        prop_assert!(old.state == State::Clean || open == r"\frac", "{before:?}");
        prop_assert!(!old.items.is_empty());
        prop_assert_eq!(old, new, "{:?}", before);
    }
}

#[test]
fn every_command_of_the_tables_is_drawn_without_a_mark() {
    let one = words(ONE).into_iter().map(|n| format!(r"\{n}{{A}}=b"));
    let two = words(TWO).into_iter().map(|n| format!(r"\{n}{{a}}{{b}}=b"));
    let signs = words(SIGNS).into_iter().map(|n| format!(r"a\{n}=b"));
    let limits = words(LIMITS).into_iter().map(|n| format!(r"\sum\{n}_a=b"));
    let sizes = words(SIZES).into_iter().map(|n| match n {
        "left" | "right" | "middle" => r"\left(a\middle|b\right)=b".to_owned(),
        _ => format!(r"\{n}(=b"),
    });
    let symbols = SYMBOLS.chars().map(|n| format!(r"a\{n}=b"));
    let kinds = words(ENVIRONMENTS).into_iter().map(|n| {
        let columns = match n {
            "array" => "{c}",
            "alignedat" => "{1}",
            _ => "",
        };
        format!(r"\begin{{{n}}}{columns}a\\b\end{{{n}}}=b")
    });
    let all = one
        .chain(two)
        .chain(signs)
        .chain(limits)
        .chain(sizes)
        .chain(symbols)
        .chain(kinds);
    for source in all {
        assert_eq!(draw(&source).state, State::Clean, "{source}");
        assert!(
            mean_nothing(&source, std::iter::empty(), Some("")),
            "{source}"
        );
        // Without the macros only the signs are known.
        assert!(!mean_nothing(&source, std::iter::empty(), None), "{source}");
    }
}

#[test]
fn a_space_that_means_something_is_kept() {
    for (left, right) in [
        (r"\text{a", "b}"),
        (r"\text {a", "b}"),
        (r"\begin{matrix}a", r"b\end{matrix}"),
        (r"\begin{cases}a", r"b\end{cases}"),
        ("{a", "b}"),
        (r"a\", "b"),
        ("a%", "b"),
        ("a% c", "b"),
        (r"a\\", "b"),
        (r"\verb|a", "b|"),
        ("a", "\u{338}b"),
        ("a", "\u{345}b"),
        ("a", "\u{363}b"),
        (r"\def\a#1 {#1x}\a b", "c d"),
        (r"\unknown", "b"),
        (r"\'a", "b"),
        (r"\alpha@", "b"),
        (r"\alphax", "b"),
        (r"\begin{cases*}a&b\end{cases*}", "b"),
        (r"\begin", "{matrix}a"),
        (r"\end{matrix}a", r"b\begin{matrix}"),
        ("}a", "b{"),
        ("{a}", "b{"),
        ("a&b", "c"),
        ("#1", "b"),
        ("a$b$", "c"),
    ] {
        assert!(!may_join(left, right, Some("")), "{left} = {right}");
    }
    // These would be drawn otherwise.
    for (left, right) in [
        (r"\text{a", "b}"),
        (r"a\", "b"),
        ("a% c", "b"),
        (r"\verb|a", "b|"),
        ("a", "\u{338}b"),
    ] {
        let (before, _) = split(left, ["\n", "\n"], right);
        let after = format!("{left}={right}");
        assert_ne!(draw(&before), draw(&after), "{before:?}");
    }
}

#[test]
fn a_seam_beside_braces_is_free() {
    for (left, right) in [
        (r"\frac{a}{b}", r"\sqrt[3]{c}"),
        (r"\text{if }x", r"\text{a b}"),
        ("A", r"\begin{pmatrix}a&b\\c&d\end{pmatrix}"),
        (r"\begin{pmatrix}a&b\\[2pt]c&d\end{pmatrix}", "B"),
        (r"\left\{a\right.", r"\{b\}"),
        (r"100\%", "1"),
        (r"x\le y", "z"),
    ] {
        assert!(may_join(left, right, Some("")), "{left} = {right}");
        assert!(!may_join(left, right, None), "{left} = {right}");
    }
    assert!(may_join("a+b^2", "c_1 < 2", None));
}

#[test]
fn a_command_that_the_macros_mention_is_not_known() {
    for (macros, word, other) in [
        (r"\def\alpha#1 {#1}", r"\alpha b", r"\beta b"),
        (r"\renewcommand\frac[2]{#1/#2}", r"\frac ab", r"\sqrt b"),
        (r"\newcommand{\R}{\mathbb{R}}", r"\mathbb a", r"\mathrm a"),
        (r"\def\,{x}", r"a\,", r"a\;"),
        (r"\def\alphabet{x}", r"\alphabet", r"\alpha"),
        (r"\def\alpha@{x}", r"\alpha@", r"\alpha"),
    ] {
        assert!(!may_join(word, "b", Some(macros)), "{macros} {word}");
        assert!(!may_join("b", word, Some(macros)), "{macros} {word}");
        assert!(may_join(other, "b", Some(macros)), "{macros} {other}");
    }
}
