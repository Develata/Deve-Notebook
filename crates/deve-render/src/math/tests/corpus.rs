//! Formulas beside the sizes that LaTeX gives.
//!
//! `corpus.txt` has a line for each formula of the coverage study, and
//! `commands.txt` one for each command that `macros` and `tree` add or correct.
//! The columns are the number or the source, the state, the width, ascent and
//! descent, what is drawn, and the width, height and depth of the box that
//! pdflatex makes of it, from `scripts/latex-sizes.py`. All lengths are in em.
//! The pictures of both were compared by eye when the files were written; the
//! tests keep them from getting worse.

use super::*;

const CORPUS: &str =
    include_str!("../../../../../docs/research/2026-12-21-math-coverage/corpus.txt");
const EXPECTED: &str = include_str!("corpus.txt");
const COMMANDS: &str = include_str!("commands.txt");

pub(super) fn formulas() -> impl Iterator<Item = (usize, &'static str)> {
    CORPUS.lines().enumerate().map(|(number, line)| {
        let (_, source) = line.split_once('|').expect("category and formula");
        assert!(!source.is_empty(), "missing formula {number}");
        (number, source)
    })
}

/// Formulas whose size is not that of LaTeX, by the first column of their
/// table, and why.
const DIFFERENT: &[(&str, &str)] = &[
    ("004", "what is below an arrow stands closer to it"),
    ("015", "arrows have a longest and a shortest form"),
    ("034", "a reference has no number here: its source is shown"),
    ("041", "marked: `@{…}` is not read"),
    ("047", "LaTeX draws these without \\left as pieces"),
    ("051", "the next smaller root is taken"),
    (
        "061",
        "the width of the right scripts stands on the left too",
    ),
    ("064", "\\mod has less space outside of a display in LaTeX"),
    ("065", "\\dddot has wider dots"),
    (
        "083",
        "every second one of these operators is a sign in LaTeX",
    ),
    ("088", "\\iddots has a strut in LaTeX"),
    ("089", "arrows have a longest and a shortest form"),
    ("090", "longer arrows"),
    ("091", "tikz-cd is not read: its source is shown"),
    ("107", "marked: mhchem is not built in"),
    ("113", "physics joins \\bra{a}\\ket{b} into one bracket"),
    (
        r"\sideset{_a^b}{_c^d}\sum_{i=1}^{n} x",
        "the width of the right scripts stands on the left too",
    ),
    (
        r"\begin{array}[t]{c|c}a&b\\c&d\end{array}",
        "marked: the place is not read",
    ),
    (
        r"\begin{aligned}[t]a&=b\\c&=d\end{aligned}",
        "marked: the place is not read",
    ),
    (
        r"\begin{multlined}a+b\\+c\end{multlined}",
        "marked: the rows are centred",
    ),
];

struct Line<'a> {
    name: &'a str,
    source: &'a str,
    state: &'a str,
    ours: [f32; 3],
    signs: &'a str,
    latex: Option<[f32; 3]>,
}

fn numbers(text: &str) -> [f32; 3] {
    let mut parts = text.split(' ');
    let values = std::array::from_fn(|_| {
        let n = parts
            .next()
            .expect("three numbers")
            .parse::<f32>()
            .expect("a number");
        assert!(n.is_finite(), "{text}");
        n
    });
    assert!(parts.next().is_none(), "extra dimension in {text}");
    values
}

/// The lines of a table.
fn lines(table: &str) -> impl Iterator<Item = Line<'_>> {
    table.lines().map(|line| {
        let parts: Vec<_> = line.split('\t').collect();
        let [name, state, ours, signs, latex] = parts[..] else {
            panic!("{line}");
        };
        Line {
            name,
            source: name,
            state,
            ours: numbers(ours),
            signs,
            latex: (latex != "-").then(|| numbers(latex)),
        }
    })
}

/// The table of the study, with the formulas in place of their numbers.
fn corpus() -> Vec<Line<'static>> {
    // Count both inputs before zip, which stops at the shorter one.
    assert_eq!(CORPUS.lines().count(), 115);
    assert_eq!(EXPECTED.lines().count(), 115);
    formulas()
        .zip(lines(EXPECTED))
        .map(|((number, source), line)| {
            assert_eq!(line.name, format!("{number:03}"));
            Line { source, ..line }
        })
        .collect()
}

fn size(formula: &Formula) -> [f32; 3] {
    let extent = formula.place(formula.width, &mut Vec::new());
    [extent.right - extent.left, formula.ascent, formula.descent]
}

#[test]
fn no_formula_gets_worse() {
    assert_eq!(COMMANDS.lines().count(), 88);
    for line in corpus().into_iter().chain(lines(COMMANDS)) {
        let formula = draw(line.source);
        let state = format!("{:?}", formula.state);
        assert_eq!(state, line.state, "{}", line.source);
        assert_eq!(signs(&formula.items), line.signs, "{}", line.source);
        let size = size(&formula);
        let mut pairs = size.iter().zip(line.ours);
        let is_same = pairs.all(|(a, b)| (a - b).abs() < 0.002);
        assert!(is_same, "{}: {size:?} for {:?}", line.source, line.ours);
    }
}

/// Whether the box is that of LaTeX. Scripts are letters of 10 points made
/// smaller here, and of a wider font of their own in LaTeX, so the width may be
/// less by a tenth.
fn is_near(ours: [f32; 3], latex: [f32; 3]) -> bool {
    let more = ours[0] - latex[0];
    more < 0.2 + 0.02 * latex[0]
        && -more < 0.2 + 0.12 * latex[0]
        && (ours[1] - latex[1]).abs() < 0.21
        && (ours[2] - latex[2]).abs() < 0.21
}

#[test]
fn boxes_are_those_of_latex() {
    let mut wrong = Vec::new();
    let mut compared = 0;
    for line in corpus().into_iter().chain(lines(COMMANDS)) {
        let Some(latex) = line.latex else {
            continue;
        };
        let is_listed = DIFFERENT.iter().any(|(name, _)| *name == line.name);
        if is_near(line.ours, latex) == is_listed {
            wrong.push(format!("{}: {:?} for {latex:?}", line.source, line.ours));
        }
        compared += 1;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(compared, 187);
}

/// Writes a table anew into the file `DEVE_TABLE`: of the lines of the file
/// `DEVE_FORMULAS`, or else of the study, with the sizes of LaTeX in the file
/// `DEVE_LATEX`. A tool, not a check.
#[test]
#[ignore = "writes the expected files"]
fn write_table() {
    let Ok(table) = std::env::var("DEVE_TABLE") else {
        return println!("DEVE_TABLE names no file: nothing written");
    };
    let read = |name| std::env::var(name).map(|file| std::fs::read_to_string(file).unwrap());
    let own = read("DEVE_FORMULAS");
    let formulas: Vec<(String, &str)> = match &own {
        Ok(own) => own.lines().map(|line| (line.to_owned(), line)).collect(),
        Err(_) => formulas()
            .map(|(number, source)| (format!("{number:03}"), source))
            .collect(),
    };
    let latex = read("DEVE_LATEX").unwrap();
    assert_eq!(latex.lines().count(), formulas.len());
    let mut out = String::new();
    for ((name, source), latex) in formulas.iter().zip(latex.lines()) {
        let formula = draw(source);
        let [width, ascent, descent] = size(&formula);
        let state = formula.state;
        let signs = signs(&formula.items);
        out += &format!("{name}\t{state:?}\t{width:.3} {ascent:.3} {descent:.3}\t");
        out += &format!("{signs}\t{latex}\n");
    }
    std::fs::write(table, out).unwrap();
}
