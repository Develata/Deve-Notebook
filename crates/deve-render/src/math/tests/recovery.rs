//! Formulas with errors draw what can be read (D84).

use super::*;

/// The formula, and how often it was parsed.
fn read(source: &str) -> (Arc<Formula>, u64) {
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    let before = engine.work().parses;
    let formula = engine.formula(ask(&none, source), &bare);
    (formula, engine.work().parses - before)
}

/// Every source gives the signs, with what is red in `⟨…⟩`, after so many
/// readings. The words of RaTeX's messages decide what is repaired, so a new
/// version that says something else fails here.
fn check(cases: &[(&str, &str, u64)]) {
    let mut wrong = Vec::new();
    for &(source, expected, parses) in cases {
        let (formula, count) = read(source);
        let seen = signs(&formula.items);
        if seen != expected || count != parses || formula.state != State::Marked {
            wrong.push(format!("{source}: {seen} {count} {:?}", formula.state));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn an_unknown_command_is_red_and_the_rest_is_drawn() {
    check(&[
        (r"x+\foo y", r"x+⟨\foo⟩y", 3),
        (r"\foo{x}+\bar{y}", r"⟨\foo⟩x+yˉ", 3),
        (r"\frac{\foo}{b}", r"⟨\foo⟩b-", 3),
        (r"x^{\foo}_\foo", r"x⟨\foo\foo⟩", 3),
        // One reading for all of them.
        (r"\foo\frac{a}{\baz}^{\qux}", r"⟨\foo⟩a⟨\baz⟩-⟨\qux⟩", 3),
        (r"\def\a{x\foo}\a+y", r"x⟨\foo⟩+y", 3),
        (r"\ce{H2O}", r"⟨\ce⟩H2O", 3),
    ]);
}

#[test]
fn what_is_open_is_closed() {
    check(&[
        (r"\frac{a}{b", "ab-", 2),
        (r"\sqrt{x", "√-x", 2),
        (r"x^{a", "xa", 2),
        (r"\text{if $x", "ifx", 2),
        (r"\mathbb{R", "R", 2),
        (r"\left(\frac{a}{b}", "(ab-", 2),
        (r"\left\{x\middle|y", "{x∣y", 2),
        (r"\left(a\right", "(a", 2),
        (r"\left(a\right\", r"(a⟨\⟩", 2),
        (r"x+\left", "x+", 2),
        (r"\begin{pmatrix}a&b\\c&d", "(abcd)", 2),
        (r"\begin{align}a&=b\\c&=d", "a=bc=d(1)(2)", 2),
        // In a comment the end would not be read.
        ("\\frac{a}{b % c", "ab-", 2),
    ]);
}

/// A cell that is not closed must not swallow the next.
#[test]
fn what_is_open_ends_with_its_cell() {
    check(&[
        (r"\begin{pmatrix}a&\frac{b\\c&d\end{pmatrix}", "(ab-cd)", 3),
        (r"\begin{cases}1&x\\\frac{1&y\end{cases}", "{1x1-y", 3),
        // RaTeX reads these ends as arguments, without an error.
        (r"\begin{cases}\sqrt&y\end{cases}", "{√y", 3),
        (r"\frac{1}\\x", "1-x", 3),
        (r"\begin{cases}\frac\\\alpha&y\end{cases}", "{αy", 4),
        (r"\begin{pmatrix}\left(a&b\end{pmatrix}", "((ab)", 2),
    ]);
}

#[test]
fn a_missing_argument_is_empty() {
    check(&[
        (r"\frac{a}", "a-", 3),
        (r"\frac{a}{b}+\frac", "ab-+", 4),
        (r"x+\sqrt", "x+√", 3),
        (r"\hat", "^", 3),
        (r"{\frac{1}}+x", "1-+x", 3),
        (r"\left(\frac{1}\right)", "(1-)", 3),
        (r"\begin{cases}\frac{1}&y\end{cases}", "{1-y", 3),
        (r"\newcommand{\a}[1]{x#1}\a", "x", 3),
        (r"\binom{n}", "(n)", 3),
    ]);
}

#[test]
fn what_cannot_be_read_is_its_source_in_red() {
    check(&[
        ("}x", "⟨}⟩x", 2),
        ("x}y", "x⟨}⟩y", 2),
        (r"a\right)+b", r"a⟨\right)⟩+b", 2),
        (r"\end{pmatrix}x", r"⟨\end{pmatrix}⟩x", 2),
        (r"x+\begin{pmat", r"x+⟨\begin{pmat⟩", 2),
        (r"x+\begin", r"x+⟨\begin⟩", 2),
        (r"\begin{matrix}x\end{mat", r"x⟨\end{mat⟩", 2),
        ("x^", "x⟨^⟩", 3),
        (r"\sum_{i=1}^", "∑i=1⟨^⟩", 3),
        ("x^a^b+y", "xa⟨^⟩b+y", 3),
        ("a & b", "a⟨&⟩b", 3),
        ("x$y", "x⟨$⟩y", 3),
        (r"\begin{foo}x\end{foo}+y", r"⟨\begin{foo}x\end{foo}⟩+y", 3),
        (r"\rule{x}{y}+z", r"⟨\rule{x}{y}⟩+z", 4),
        (r"x+\verb|a", r"x+⟨\verb|a⟩", 1),
        (r"x\", r"x⟨\⟩", 2),
        (r"\textcolor{nocolour}{x}+y", "⟨x⟩+y", 1),
        (r"\eqref{a}+x", "⟨(a)⟩+x", 1),
    ]);
}

/// These messages come without a place, so it is searched for.
#[test]
fn an_error_without_a_place_is_found() {
    check(&[
        (r"x+\big+y", r"x+⟨\big+⟩y", 10),
        (r"a+\middle|x", r"a+⟨\middle|⟩x", 10),
        (r"x+\sqrt[3", "x+√-⟨[⟩3", 9),
    ]);
}

#[test]
fn repeated_columns_have_a_bound() {
    let array = |n| format!(r"\begin{{array}}{{*{{{n}}}{{c}}}}x\end{{array}}");
    assert_eq!(read(&array(256)).0.state, State::Clean);
    let (formula, _) = read(&format!("{}+y", array(257)));
    assert_eq!(formula.state, State::Marked);
    assert_eq!(signs(&formula.items), format!("⟨{}⟩+y", array(257)));
}

/// Where nothing but red would be drawn, the source is shown (ADR 0023).
#[test]
fn a_formula_without_anything_to_draw_fails() {
    for source in [
        r"\foo",
        r"\foo\baz",
        r"\left",
        r"\begin",
        r"\begin{pmatrix",
        r"\newcommand",
        r"\color{nocolour}x+y",
        r"\verb|a",
        r"\ref{a}",
        "}",
        "$",
        "&",
        r"\",
        r"\def\a{\a}\a",
    ] {
        let (formula, parses) = read(source);
        assert_eq!(formula.state, State::Failed, "{source}");
        assert!(formula.items.is_empty(), "{source}");
        assert!(parses <= 6, "{source}: {parses}");
    }
}

#[test]
fn a_formula_that_draws_nothing_is_no_error() {
    for source in ["", " ", "%", r"\label{a}", r"\newcommand{\a}{b}", r"\,"] {
        assert_eq!(read(source).0.state, State::Blank, "{source:?}");
    }
}

/// While a formula is typed, most of what stands there already is drawn. Counts
/// the beginnings of every formula of the corpus by what becomes of them.
#[test]
fn beginnings_are_drawn() {
    let (mut counts, mut most) = ([0; 4], 0);
    for (_, source) in corpus::formulas() {
        for (end, _) in source.char_indices().skip(1) {
            let (formula, parses) = read(&source[..end]);
            // Drawn is what puts something on the page that is not red.
            let has_ink = formula.items.iter().any(|item| item.ink != Ink::Error);
            let is_drawn = matches!(formula.state, State::Clean | State::Marked);
            assert_eq!(has_ink, is_drawn, "{}", &source[..end]);
            counts[formula.state as usize] += 1;
            most = most.max(parses);
        }
    }
    let [clean, marked, blank, failed] = counts;
    println!("{clean} clean, {marked} marked, {blank} blank, {failed} failed; {most} readings");
    assert_eq!(counts.iter().sum::<i32>(), 7_375);
    assert!(clean + marked >= 6_165, "{counts:?}");
    assert!(most <= 11, "{most}");
}
