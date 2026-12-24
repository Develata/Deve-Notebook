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
        signs(&with(r"\providecommand{\R}{x}\providecommand{\a}{y}", r"\a").items),
        "y"
    );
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
