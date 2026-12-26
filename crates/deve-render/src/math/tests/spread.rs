//! Displays whose parts move with the width of the line.
//!
//! `lines.txt` comes from `scripts/latex-places.py`, as `places.txt` does. A width
//! in em stands before each formula. x counts from the left end of such a line,
//! and y from a line before the display, so that only distances count.

use super::{
    places::{expected, is_same, place},
    *,
};

const LINES: &str = include_str!("lines.txt");

/// Displays with a sign that stands elsewhere, and why.
const DIFFERENT: &[(&str, &str)] = &[
    (
        r"\begin{multline}a\end{multline}",
        "the number of a single row stands beside it",
    ),
    (
        r"\begin{multline}\frac{a}{b}\\c\end{multline}",
        "RaTeX sets a row 0.1 em closer to a high one",
    ),
];

type Places = Vec<(char, Vec<f32>)>;

/// Moves the signs so that the first one is on the baseline.
fn from_the_first(mut signs: Places) -> Places {
    let first = signs[0].1[1];
    signs.iter_mut().for_each(|(_, at)| at[1] -= first);
    signs
}

/// The order of LaTeX is that of the rows. Ours is that of the pieces.
fn by_rows(mut signs: Places) -> Places {
    signs.sort_by(|(_, a), (_, b)| {
        let row = |at: &[f32]| (at[1] * 50.0).round();
        row(a).total_cmp(&row(b)).then(a[0].total_cmp(&b[0]))
    });
    signs
}

#[test]
fn a_display_stands_in_its_line_as_in_latex() {
    let (mut wrong, mut compared) = (Vec::new(), 0);
    for line in LINES.lines() {
        let (source, places) = line.split_once('\t').expect("a display and its places");
        let (width, source) = source.split_once('|').expect("a width");
        let formula = draw(source);
        assert_eq!(formula.state, State::Clean, "{source}");
        let items = placed(&formula, width.parse().expect("a width"));
        let ours = from_the_first(by_rows(items.iter().filter_map(place).collect()));
        let latex = from_the_first(by_rows(places.split(';').map(expected).collect()));
        compared += latex.len();
        let is_known = DIFFERENT.iter().any(|(known, _)| *known == source);
        if is_same(&ours, &latex, false) == is_known {
            wrong.push(format!("{source}\n  ours  {ours:?}\n  latex {latex:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(compared > 150, "{compared}");
}

/// The texts are ragged at the right, and what follows them moves down.
#[test]
fn a_text_between_rows_is_broken_to_the_line() {
    let formula = draw(
        r"\begin{align}a&=b\\ \intertext{so $x$ and thus}c&=d\\ \shortintertext{u v}e&=f\end{align}",
    );
    assert_eq!((formula.state, formula.counted), (State::Clean, 3));
    let rows = |line: f32| {
        let mut rows: Vec<(f32, String)> = Vec::new();
        for item in placed(&formula, line) {
            assert!(item.x >= -1e-4 && item.x < line, "{item:?} in {line}");
            let sign = signs(std::slice::from_ref(&item));
            match rows.iter_mut().find(|(y, _)| (y - item.y).abs() < 1e-3) {
                Some((_, row)) => row.push_str(&sign),
                None => rows.push((item.y, sign)),
            }
        }
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        let first = rows[0].0;
        let rows = rows.into_iter();
        let rows = rows.map(|(y, row)| (((y - first) * 10.0).round() as i32, row));
        rows.collect::<Vec<_>>()
    };
    let is = |rows: &[(i32, &str)]| {
        let rows = rows.iter().map(|(y, row)| (*y, (*row).to_owned()));
        rows.collect::<Vec<_>>()
    };
    assert_eq!(
        rows(20.0),
        is(&[
            (0, "a=b(1)"),
            (22, "soxandthus"),
            (44, "c=d(2)"),
            (59, "uv"),
            (74, "e=f(3)"),
        ])
    );
    // "so x and" is 3.6 em wide, and the rows are 4.7 em with their numbers.
    assert_eq!(
        rows(formula.width),
        is(&[
            (0, "a=b(1)"),
            (22, "soxand"),
            (34, "thus"),
            (56, "c=d(2)"),
            (71, "uv"),
            (86, "e=f(3)"),
        ])
    );
    let down = |line| formula.place(line, &mut Vec::new()).down;
    assert_eq!((down(20.0), down(formula.width)), (0.0, 1.2));
    // The narrowest line has room for the longest word.
    let long = draw(r"\begin{align*}a\\ \intertext{\rule{9em}{1em} b}c\end{align*}");
    assert_eq!((long.width, long.ascent > 0.0), (9.0, true));
}

/// A row ends between two Chinese signs, but not before a comma.
#[test]
fn a_chinese_text_is_broken_between_its_signs() {
    let host = |_| {
        Some(HostGlyph {
            width: 1.0,
            ascent: 0.8,
            descent: 0.2,
        })
    };
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    let source = "\\begin{align*}a\\\\ \\intertext{由此，$x$（甲）ab乙}b\\end{align*}";
    let formula = engine.formula(ask(&none, source), &host);
    let words = formula
        .parts()
        .filter(|(p, _)| matches!(p.way, Way::Word { .. }));
    let words: Vec<_> = words.map(|(_, items)| signs(items)).collect();
    assert_eq!(words, ["由", "此，", "x", "（甲）", "ab", "乙"]);
}

/// Where LaTeX has no such display, it is drawn and marked.
#[test]
fn a_display_in_the_wrong_place_is_marked() {
    for source in [
        r"x\begin{multline}a\\b\end{multline}",
        r"\begin{multline}a\\b\end{multline}+\begin{matrix}c\end{matrix}",
        r"\begin{matrix}\begin{flalign*}a\end{flalign*}\end{matrix}",
        r"\begin{align}\begin{flalign*}a\end{flalign*}\end{align}",
        r"\begin{flalign}\begin{multline*}a\end{multline*}\end{flalign}",
        r"\begin{aligned}a\\ \intertext{t}b\end{aligned}",
        r"\begin{multline}a\\ \intertext{t}b\end{multline}",
        r"x\begin{align}a\\ \intertext{t}b\end{align}",
        r"\begin{matrix}a\\ \intertext{t}b\end{matrix}",
        r"\intertext{t}",
        r"\begin{multline*}a\\\shoveleft{b}\\c\end{multline*}",
    ] {
        assert_eq!(draw(source).state, State::Marked, "{source}");
    }
    // Nor has it one in a line of text.
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    for (source, state) in [
        (r"\begin{multline*}a\end{multline*}", State::Marked),
        (r"\begin{gather*}a\end{gather*}", State::Clean),
    ] {
        let request = Request {
            display: false,
            ..ask(&none, source)
        };
        assert_eq!(engine.formula(request, &bare).state, state, "{source}");
    }
}

#[test]
fn links_and_colours_are_in_the_texts() {
    let formula = draw(
        r"\begin{gather}a\\ \intertext{b \href{u}{\textcolor{red}{c}} \textcolor{none}{d}}e\end{gather}",
    );
    assert_eq!(formula.state, State::Marked);
    let link = &formula.links[0];
    let (piece, items) = formula.parts().nth(link.piece as usize).expect("a piece");
    assert!(matches!(piece.way, Way::Word { .. }));
    assert_eq!((signs(items).as_str(), &*link.target), ("c", "u"));
}

/// A row that is nothing but its text goes, and its rules stay.
#[test]
fn a_rule_above_a_text_is_drawn() {
    for (rows, rules) in [
        (r"a\\ \intertext{t}b", 0),
        (r"a\\ \hline\intertext{t}b", 1),
        (r"a\\ \hline\intertext{t}\hline b", 2),
        (r"\hline\intertext{t}\hline\intertext{u}b\\ \hline", 3),
        (r"a\\ \hline\intertext{t}", 1),
    ] {
        let formula = draw(&format!(r"\begin{{align*}}{rows}\end{{align*}}"));
        assert_eq!(formula.state, State::Clean, "{rows}");
        let drawn = signs(&formula.items);
        assert_eq!(drawn.matches('-').count(), rules, "{rows}");
    }
}

/// An array is put together again as RaTeX draws it. With something beside it, it
/// is not taken apart.
#[test]
fn an_array_in_parts_is_the_same_array() {
    let mut compared = 0;
    let more = [
        r"\begin{array}{|c:c|r}\hline a&b&c\\ \hline\hline d&\frac{e}{f}\\[1em] \hdashline g\\ \hline\end{array}",
        r"\begin{align*}a&=b&c\\ \hline &=d\end{align*}",
        r"\begin{darray}{rl}a&b\end{darray}",
    ];
    let sources = super::corpus::formulas().map(|(_, source)| source);
    for source in sources.chain(more).filter(|s| s.starts_with(r"\begin")) {
        let (parts, whole) = (draw(source), draw(&format!("{source}{{}}")));
        if parts.pieces.len() != 1 || whole.pieces.len() != 1 {
            continue;
        }
        compared += 1;
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert_eq!(parts.items.len(), whole.items.len(), "{source}");
        for (a, b) in parts.items.iter().zip(&whole.items) {
            assert!(near(a.x, b.x) && near(a.y, b.y), "{source}: {a:?} {b:?}");
            let sign = |item: &Item| signs(std::slice::from_ref(item));
            assert_eq!(sign(a), sign(b), "{source}");
        }
        let sizes = |f: &Formula| (f.ascent, f.descent);
        assert_eq!(sizes(&parts), sizes(&whole), "{source}");
    }
    assert!(compared > 12, "{compared}");
}

/// D130. Each of two pairs moves a third of the extra line width. Flalign
/// still touches the ends, and a single pair and alignat still centre.
#[test]
fn d130_pairs_share_the_line() {
    let x = |source: &str, c: char| {
        let formula = draw(source);
        assert_eq!(formula.state, State::Clean, "{source}");
        let at = |line| {
            placed(&formula, line)
                .into_iter()
                .find(|item| signs(std::slice::from_ref(item)) == c.to_string())
                .unwrap()
                .x
        };
        at(42.0) - at(30.0)
    };
    for (source, shifts) in [
        (r"\begin{align}a&=b&c&=d\end{align}", [4.0, 8.0]),
        (r"\begin{align}a&=b&c\end{align}", [4.0, 8.0]),
        (r"\begin{align}a&=b&c\\e&=f\end{align}", [4.0, 8.0]),
        (r"\begin{align*}a&=b&c&=d\end{align*}", [4.0, 8.0]),
        (r"\begin{align*}a&=b&c&=d&e&=f\end{align*}", [3.0, 6.0]),
        (r"\begin{align}a&=b\\c&=d\end{align}", [6.0, 6.0]),
        (r"\begin{alignat}{2}a&=b&c&=d\end{alignat}", [6.0, 6.0]),
        (r"\begin{flalign}a&=b&c&=d\end{flalign}", [0.0, 12.0]),
    ] {
        for (name, shift) in ['a', 'c'].into_iter().zip(shifts) {
            let actual = x(source, name);
            assert!((actual - shift).abs() < 1e-4, "{source} {name}: {actual}");
        }
    }
}

#[test]
fn d130_approximations_are_marked() {
    for source in [
        r"\begin{multlined}a\\b\end{multlined}",
        r"\begin{multline*}a\\\shoveleft{b}\\c\end{multline*}",
        r"\begin{multline*}a\\\shoveright{b}\\c\end{multline*}",
    ] {
        let formula = draw(source);
        assert_eq!(formula.state, State::Marked, "{source}");
        assert!(signs(&formula.items).contains('a'));
        if source.contains("shove") {
            assert!(formula.items.iter().any(|i| i.ink == Ink::Error));
        }
    }
    assert_eq!(
        draw(r"\begin{multline}a\\b\end{multline}").state,
        State::Clean
    );
}
