//! Links inside of formulas: where they lead, and where they are.

use crate::target::TargetClass;

use super::*;

/// The targets and classes of the links of a formula.
fn targets(formula: &Formula) -> Vec<(&str, TargetClass)> {
    let links = formula.links.iter();
    links.map(|link| (&*link.target, link.class)).collect()
}

fn holds(link: &Link, x: f32, y: f32) -> bool {
    let [left, top, right, bottom] = link.place;
    (left..right).contains(&x) && (top..bottom).contains(&y)
}

/// The place of a sign: a little inside of its lower left corner.
fn inside(formula: &Formula, c: char) -> (f32, f32) {
    let item = find(formula, c);
    (item.x + 0.05, item.y - 0.05)
}

#[test]
fn a_link_keeps_its_target_and_its_place() {
    let formula = draw(r"\href{a.md}{x}+\href{https://b.example}{y}");
    assert_eq!(
        targets(&formula),
        [
            ("a.md", TargetClass::Relative),
            ("https://b.example", TargetClass::Web)
        ]
    );
    let [a, b] = &*formula.links else {
        panic!("two links");
    };
    for (sign, in_a, in_b) in [('x', true, false), ('+', false, false), ('y', false, true)] {
        let (x, y) = inside(&formula, sign);
        assert_eq!((holds(a, x, y), holds(b, x, y)), (in_a, in_b), "{sign}");
    }
    assert_eq!(find(&formula, 'x').ink, Ink::Link);
    assert_eq!(find(&formula, '+').ink, Ink::Text);
    assert_eq!(formula.state, State::Clean);
}

/// The places are those of TeX's boxes, taken from the sizes that are written.
#[test]
fn a_place_is_the_box_of_what_the_link_holds() {
    let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
    let formula = draw(r"\rule{1em}{1em}\href{a}{\rule[-0.5em]{3em}{2em}}\rule{1em}{1em}");
    let place = formula.links[0].place;
    assert!(near(place, [1.0, -1.5, 4.0, 0.5]), "{place:?}");
    // At the raised half scale of nothing: a box that is moved takes its link
    // with it.
    let formula = draw(r"\rule{1em}{1em}\raisebox{2em}{\href{a}{\rule{3em}{1em}}}");
    let place = formula.links[0].place;
    assert!(near(place, [1.0, -3.0, 4.0, -2.0]), "{place:?}");
    // In a script everything is smaller, by TeX's 7 points for 10.
    let formula = draw(r"{}^{\href{a}{\rule{1em}{1em}}}");
    let [left, top, right, bottom] = formula.links[0].place;
    assert!((right - left - 0.7).abs() < 1e-3 && (bottom - top - 0.7).abs() < 1e-3);
}

/// The space around a link is that of an ordinary sign, and its size that of
/// what it holds.
#[test]
fn a_link_changes_no_size() {
    for body in ["x", "+", "x^2_i", r"\frac{a}{b}", r"\text{ab c}", r"\sum_i"] {
        for around in ["a{}b", r"\frac{a{}}{b}", r"\mathbf{a{}}", r"\text{see {} }"] {
            let of = |inner: String| draw(&around.replacen("{}", &inner, 1));
            let (plain, linked) = (
                of(format!("{{{body}}}")),
                of(format!(r"\href{{u}}{{{body}}}")),
            );
            let size = |f: &Formula| [f.width, f.ascent, f.descent];
            assert_eq!(size(&linked), size(&plain), "{around} {body}");
            assert_eq!(signs(&linked.items), signs(&plain.items));
            assert_eq!(linked.links.len(), 1);
        }
    }
}

#[test]
fn an_address_is_drawn_and_leads_to_itself() {
    let formula = draw(r"\url{https://a.example/b_c%20d?e=f&g#h}");
    assert_eq!(formula.state, State::Clean);
    let target = "https://a.example/b_c%20d?e=f&g#h";
    assert_eq!(targets(&formula), [(target, TargetClass::Web)]);
    assert_eq!(signs(&formula.items), target);
    // The host shows what it does not open.
    let formula = draw(r"\href{javascript:alert(1)}{x}");
    assert_eq!(formula.links[0].class, TargetClass::Inert);
}

#[test]
fn links_are_found_wherever_they_stand() {
    // The inner one comes first, so the first that holds a point is the one.
    let formula = draw(r"\href{outer}{a\href{inner}{b}c}");
    assert_eq!(formula.links[0].target, "inner".into());
    let (x, y) = inside(&formula, 'b');
    assert!(formula.links.iter().all(|link| holds(link, x, y)));
    let (x, y) = inside(&formula, 'c');
    assert!(!holds(&formula.links[0], x, y) && holds(&formula.links[1], x, y));
    // Drawn more than once, it is one link.
    for source in [
        r"\pmb{\href{u}{x}}",
        r"\boldsymbol{\href{u}{\mathcal{F}}}",
        r"\mathchoice{\href{u}{a}}{\href{u}{b}}{\href{u}{c}}{\href{u}{d}}",
        r"\begin{pmatrix}\href{u}{x}\end{pmatrix}",
        r"\def\a#1{\href{u}{#1}}\a{x}",
    ] {
        assert_eq!(targets(&draw(source)).len(), 1, "{source}");
    }
    // What is not drawn is no place to click on.
    for source in [r"\phantom{\href{u}{x}}y", r"\href{u}{}y"] {
        assert_eq!(targets(&draw(source)).len(), 0, "{source}");
    }
    // A known limit: these are drawn, but their boxes are empty.
    for source in [r"\href{u}{\smash{x}}", r"\href{u}{\mathllap{x}}"] {
        let formula = draw(source);
        assert_eq!(
            (signs(&formula.items).as_str(), targets(&formula).len()),
            ("x", 0),
            "{source}"
        );
    }
    // A number has a column of its own.
    let formula = draw(r"\href{u}{x}\tag{\href{v}{1}}");
    let seen = formula.links.iter().map(|l| (&*l.target, l.in_numbers));
    assert_eq!(seen.collect::<Vec<_>>(), [("u", false), ("v", true)]);
    // The place is that of all its copies.
    let formula = draw(r"\pmb{\href{u}{x}}");
    let [left, top, right, _] = formula.links[0].place;
    let copies = formula.items.iter().map(|item| (item.x, item.y));
    let copies: Vec<_> = copies.collect();
    let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
    let (first, raised, last) = (copies[0], copies[1], copies[2]);
    assert!(first.0 < raised.0 && raised.0 < last.0 && raised.1 < last.1);
    let plain = draw("x");
    assert!(near(left, first.0) && near(right, last.0 + plain.width));
    assert!(near(top, raised.1 - plain.ascent));
    // The second layout, for a sign that the fonts lack, has them once as well,
    // and where they are then.
    let host = |_| {
        Some(HostGlyph {
            width: 3.0,
            ascent: 1.0,
            descent: 0.0,
        })
    };
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    let formula = engine.formula(ask(&none, r"中\href{u}{x}\tag*{中\href{v}{1}}"), &host);
    let [body, number] = &*formula.links else {
        panic!("two links");
    };
    for link in [body, number] {
        assert!((link.place[0] - 3.0).abs() < 1e-5, "{:?}", link.place);
    }
    // And what can be read of a formula with an error.
    let formula = draw(r"\foo+\href{u}{x}");
    assert_eq!((formula.state, formula.links.len()), (State::Marked, 1));
}

/// A colour that a writer chooses is no link, and nothing red is without a mark.
#[test]
fn no_colour_makes_a_link() {
    for source in [
        r"\colorbox{#00000002}{y}\href{u}{x}",
        r"\fcolorbox{#00000002}{#00000002}{y}\href{u}{x}",
        r"\htmlStyle{background-color:#00000002}{y}\href{u}{x}",
        r"\htmlStyle{color:red; background: #00000002 ;}{y}\href{u}{x}",
        r"\textcolor{#00000101}{y}\href{u}{x}",
    ] {
        let formula = draw(source);
        assert_eq!(targets(&formula).len(), 1, "{source}");
        let (x, y) = inside(&formula, 'y');
        assert!(!holds(&formula.links[0], x, y), "{source}");
        assert_ne!(find(&formula, 'y').ink, Ink::Link, "{source}");
        assert_eq!(formula.state, State::Clean, "{source}");
    }
    assert_eq!(draw(r"x\textcolor{#00000001}{y}").state, State::Marked);
}

#[test]
fn a_target_is_in_the_budget() {
    let long = format!(r"\href{{{}}}{{x}}", "a".repeat(1000));
    assert!(draw(&long).bytes() >= draw(r"\href{a}{x}").bytes() + 999);
}

/// A `%` in an address is an ordinary character, wherever the address is read.
#[test]
fn an_address_may_hold_a_percent_sign() {
    for (source, state, drawn) in [
        (r"\href{a%20b}{x}", State::Clean, "x"),
        (r"\href{a%20b}{x}\verb|y|", State::Clean, "xy"),
        (r"\href{a%20b}{x}+\foo", State::Marked, r"x+⟨\foo⟩"),
        (r"\url{a%20b}+\foo", State::Marked, r"a%20b+⟨\foo⟩"),
        (r"\href %{x}+\foo", State::Marked, r"x+⟨\foo⟩"),
        (r"\href{a{2}%b}{x}+\foo", State::Marked, r"x+⟨\foo⟩"),
        (
            r"\begin{cases*}\href{a%20b}{x}&yes\end{cases*}",
            State::Clean,
            "{xyes",
        ),
        (
            r"\begin{eqnarray}\href{a%20b}{x}&=&y\end{eqnarray}",
            State::Clean,
            "x=y(1)",
        ),
        // Behind it, it begins a comment again.
        ("\\href{a%{2}0b}{x}% y\n+\\foo", State::Marked, r"x+⟨\foo⟩"),
        (
            "\\begin{cases*}\\href{a%20b}{x}% y\n&yes\\end{cases*}",
            State::Clean,
            "{xyes",
        ),
    ] {
        let formula = draw(source);
        let seen = (formula.state, signs(&formula.items));
        assert_eq!(seen, (state, drawn.to_owned()), "{source}");
        assert_eq!(formula.links.len(), 1, "{source}");
        assert!(formula.links[0].target.contains('%'), "{source}");
    }
}
