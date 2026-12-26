//! Commands and environments that mean what they mean in LaTeX.

use super::*;

fn drawn(source: &str) -> (State, String) {
    let formula = draw(source);
    (formula.state, signs(&formula.items))
}

#[track_caller]
fn is_clean(source: &str, expected: &str) {
    assert_eq!(
        drawn(source),
        (State::Clean, expected.to_owned()),
        "{source}"
    );
}

#[test]
fn provide_defines_only_what_is_not_defined() {
    is_clean(r"\newcommand{\foo}{x}\providecommand{\foo}{y}\foo", "x");
    is_clean(r"\def\foo{x}\providecommand{\foo}{y}\foo", "x");
    is_clean(r"\providecommand{\foo}{y}\foo", "y");
    is_clean(r"\providecommand\foo{y}\providecommand\foo{z}\foo", "y");
    is_clean(r"\providecommand{\sin}{y}\sin", "sin");
    // Its arguments are read all the same.
    is_clean(
        r"\newcommand{\foo}{x}\providecommand*{\foo}[2][d]{y#1#2}\foo",
        "x",
    );
    is_clean(
        r"\providecommand{\foo}[2][d]{y#1#2}\foo{e}\foo[f]g",
        "ydeyfg",
    );
    // A definition ends with its group.
    is_clean(
        r"{\newcommand{\foo}{x}\foo}\providecommand{\foo}{y}\foo",
        "xy",
    );
    // The others replace it.
    is_clean(r"\newcommand{\foo}{x}\renewcommand{\foo}{y}\foo", "y");
    assert_eq!(
        signs(&with(r"\providecommand{\sin}{x}\providecommand{\a}{y}", r"\sin\a").items),
        "siny"
    );
}

/// RaTeX has short names of its own, and this crate those of `physics`. LaTeX
/// does not know them, so a document that provides one means its own.
#[test]
fn provide_replaces_what_latex_does_not_have() {
    is_clean(r"\providecommand{\R}{\mathcal{F}}\R", "F");
    is_clean(r"\providecommand{\order}[1]{|#1|}\order{G}", "∣G∣");
    is_clean(r"\providecommand{\abs}[1]{(#1)}\abs{x}", "(x)");
    // This is so for each of them, and each is a command here.
    let mut parser = ratex_parser::Parser::new("");
    macros::install(&mut parser.gullet);
    for name in macros::LATEX_LACKS.split(' ') {
        assert!(parser.gullet.is_defined(name), "{name}");
        let drawn = drawn(&format!(r"\providecommand{{{name}}}{{x}}{name}+y"));
        assert_eq!(drawn, (State::Clean, "x+y".to_owned()), "{name}");
    }
    // Unless the document has defined it, in whatever way.
    is_clean(r"\def\R{x}\providecommand{\R}{y}\R", "x");
    is_clean(r"\let\R=\alpha\providecommand{\R}{y}\R", "α");
    is_clean(r"\let\R=\dots\providecommand{\R}{y}\R", "…");
    is_clean(r"\let\R=\mbox\providecommand{\R}[1]{y}\R{x}", "x");
    is_clean(
        r"\let\qty=\ensuremath\providecommand{\qty}[1]{y}\qty{x}",
        "x",
    );
    is_clean(r"\providecommand{\R}{x}\providecommand{\R}{y}\R", "x");
    // The names of the packages of the dialect stay.
    for name in [r"\iddots", r"\mathbbm", r"\binom", r"\implies", r"\square"] {
        let provided = drawn(&format!(r"\providecommand{{{name}}}{{y}}{name}{{x}}{{x}}"));
        assert_eq!(provided, drawn(&format!("{name}{{x}}{{x}}")), "{name}");
    }
}

/// `\cr` ends a row as `\\` does.
#[test]
fn both_row_ends_are_the_same() {
    for rows in [
        r"\begin{eqnarray}a&=&b\\c&=&d\end{eqnarray}",
        r"\begin{eqnarray*}a&=&b\\c&=&d\\e&=&f\end{eqnarray*}",
        r"\begin{cases*}a&if b\\c&if d\end{cases*}",
        r"\begin{multline}a\\b\\c\end{multline}",
    ] {
        let (slashes, cr) = (draw(rows), draw(&rows.replace(r"\\", r"\cr ")));
        assert_eq!(cr.items, slashes.items, "{rows}");
        assert_eq!((cr.state, cr.counted), (slashes.state, slashes.counted));
    }
}

/// amsmath reports a second one.
#[test]
fn one_formula_has_one_tag() {
    is_clean(r"x\tag{1}", "x(1)");
    assert_eq!(drawn(r"x\tag{1}\tag{2}").0, State::Marked);
    assert_eq!(
        drawn(r"\begin{equation}x\tag{1}\tag{2}\end{equation}+y").0,
        State::Marked
    );
}

/// The size of a paired delimiter is one command, such as `\big`.
#[test]
fn a_paired_delimiter_has_a_size() {
    let paired = |size: &str| {
        drawn(&format!(
            r"\DeclarePairedDelimiter\p{{(}}{{)}}\p{size}{{x}}+y"
        ))
    };
    assert_eq!(paired(r"[\big]"), (State::Clean, "(x)+y".to_owned()));
    for wrong in ["[]", "[x]", r"[\big\big]", "[+]", "[中]"] {
        let (state, signs) = paired(wrong);
        assert_eq!(state, State::Marked, "{wrong}: {signs}");
        assert!(signs.ends_with("+y"), "{wrong}: {signs}");
    }
}

/// The first `\foo` has no meaning, and the repair that draws its name does not
/// give it one.
#[test]
fn provide_defines_an_unknown_command() {
    assert_eq!(
        drawn(r"\foo+\providecommand{\foo}{y}\foo"),
        (State::Marked, r"⟨\foo⟩+y".to_owned())
    );
}

#[test]
fn a_wrong_number_of_columns_is_an_error() {
    let array = |times: &str| format!(r"\begin{{array}}{{c*{{{times}}}{{r}}}}x\end{{array}}");
    for times in ["0", "1", " 3 ", "256"] {
        is_clean(&(array(times) + "+y"), "x+y");
    }
    for times in ["oops", "", "-1", "1.5", "99999999999999999999", "257"] {
        let source = array(times);
        let (state, signs) = drawn(&format!("{source}+y"));
        assert_eq!(state, State::Marked, "{source}");
        assert!(
            signs.starts_with('⟨') && signs.ends_with("⟩+y"),
            "{source}: {signs}"
        );
    }
}

/// An alias and what it is drawn as, or two aliases of one environment, make no
/// pair. All pairs of all names are tried.
#[test]
fn both_ends_of_an_environment_have_one_name() {
    let names = [
        "matrix",
        "cases",
        "cases*",
        "dcases",
        "dcases*",
        "rcases",
        "rcases*",
        "gathered",
        "multlined",
        "gather",
        "gather*",
        "multline",
        "multline*",
        "align",
        "align*",
        "flalign",
        "flalign*",
        "eqnarray",
        "eqnarray*",
    ];
    // Those that are drawn only near to what LaTeX draws carry a mark anyway.
    let near = ["multline", "multline*", "multlined", "flalign", "flalign*"];
    for begin in names {
        for end in names {
            let source = format!(r"y+\begin{{{begin}}}1&a\end{{{end}}}");
            let (state, signs) = drawn(&source);
            assert!(signs.starts_with("y+"), "{source}: {signs}");
            if begin != end {
                assert_eq!(state, State::Marked, "{source}");
                assert!(signs.contains('⟨'), "{source}: {signs}");
            } else if !near.contains(&begin) {
                assert_eq!(state, State::Clean, "{source}: {signs}");
            }
        }
    }
}

#[test]
fn the_ends_of_environments_are_found_in_macros_and_in_each_other() {
    let other = r"\def\e{\end{cases}}\begin{cases*}1&a\e+y";
    assert_eq!(drawn(other).0, State::Marked);
    let inner = r"\begin{matrix}\begin{cases*}1&a\end{cases}\end{matrix}";
    assert_eq!(drawn(inner).0, State::Marked);
    is_clean(
        r"\begin{cases}\begin{cases*}1&a\end{cases*}&2\end{cases}",
        "{{1a2",
    );
    is_clean(
        r"\def\b{\begin{align*}}\def\e{\end{align*}}\b a&=b\e",
        "a=b",
    );
}

/// RaTeX drops a last row whose last cell is empty, with all its other cells.
#[test]
fn a_row_that_ends_in_an_empty_cell_is_drawn() {
    for (rows, signs) in [
        (r"a&", "a"),
        (r"a&b\\c&", "abc"),
        (r"a&b\\c& ", "abc"),
        (r"a&b\\c&&&", "abc"),
        (r"a&b\\&", "ab"),
        (r"a&b\\", "ab"),
        (r"a&b\\\multicolumn{1}{c}{c}&", "abc"),
        (r"a&b\\\multicolumn{2}{c}{c}", "abc"),
    ] {
        for name in ["matrix", "align*", "flalign*", "cases*", "eqnarray*"] {
            let source = format!(r"\begin{{{name}}}{rows}\end{{{name}}}+y");
            let drawn = drawn(&source).1;
            let drawn = drawn.trim_start_matches('{');
            assert_eq!(drawn, format!("{signs}+y"), "{source}");
        }
    }
}

/// Wherever it stands, and whatever its key is. LaTeX has no atom for it either.
#[test]
fn a_label_draws_nothing_and_has_no_space() {
    for key in [
        "a",
        "eq:a_1",
        "a b",
        "α",
        "a;background-color:red",
        "",
        "1em",
    ] {
        for source in [
            r"=@-b",
            r"a+@b",
            r"@\sum_i@x_i",
            r"\text{a@ b}",
            r"\sqrt{x@}",
            r"\begin{align}@a&=b\\c&=d@\end{align}",
            r"\begin{align}a\tag{T}@\\b\notag @\\c@\end{align}",
            r"\begin{align}a\tag*{T} @\\b\nonumber@\end{align}",
            r"\begin{multline}a@\\b\end{multline}@",
            r"@\begin{flalign}a&=b\end{flalign}@",
            r"\begin{align}a\\\intertext{b@}c\end{align}",
            r"x\tag{T}@",
        ] {
            let mut parts = source.split('@');
            let mut with = parts.next().unwrap_or_default().to_owned();
            for (i, part) in parts.enumerate() {
                with += &format!(r"\label{{{key}{i}}}{part}");
            }
            let with = draw(&with);
            let without = draw(&source.replace('@', ""));
            assert_eq!(without.state, State::Clean, "{source}");
            assert_eq!(with, without, "{source} with {key:?}");
        }
    }
}
