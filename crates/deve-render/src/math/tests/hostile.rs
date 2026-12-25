//! Texts that are no formulas, and formulas made to hurt.

use super::*;

/// A generator of numbers with a fixed start (SplitMix64).
pub(super) struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % sides as u64) as usize
    }
}

/// Lays `source` out and checks what holds for every text.
fn check(engine: &mut Engine, definitions: &Definitions, source: &str) -> State {
    let before = engine.work();
    let formula = engine.formula(ask(definitions, source), &bare);
    let after = engine.work();
    let parses = after.parses - before.parses;
    assert!(parses <= 16, "{source}");
    assert!(after.layouts - before.layouts <= 1, "{source}");
    let is_red = |item: &Item| item.ink == Ink::Error;
    match formula.state {
        State::Failed | State::Blank => assert!(formula.items.is_empty(), "{source}"),
        // An error is never drawn without its mark.
        State::Clean => assert!(parses <= 1 && !formula.items.iter().any(is_red), "{source}"),
        State::Marked => assert!(!formula.items.iter().all(is_red), "{source}"),
    }
    for size in [formula.width, formula.ascent, formula.descent] {
        assert!(size.is_finite(), "{source}");
    }
    assert!(
        formula
            .items
            .iter()
            .all(|i| i.x.is_finite() && i.y.is_finite())
    );
    stands_in_its_line(&formula, source);
    formula.state
}

/// Every piece has its place between the ends of the line.
fn stands_in_its_line(formula: &Formula, source: &str) {
    let mut from = 0;
    for piece in &formula.pieces {
        assert!(piece.from >= from, "{source}");
        from = piece.from;
    }
    // A negative space makes a box that begins behind its end.
    if formula.pieces.iter().any(|piece| piece.width < 0.0) {
        return;
    }
    for line in [formula.width, 1.5 * formula.width + 3.0] {
        let mut places = Vec::new();
        let extent = formula.place(line, &mut places);
        assert_eq!(places.len(), formula.pieces.len(), "{source}");
        let near = 1e-3 + 1e-5 * line;
        let mut lowest = 0.0;
        for (piece, [x, down]) in formula.pieces.iter().zip(places) {
            assert!(x >= -near && x + piece.width <= line + near, "{source}");
            assert!(down >= lowest, "{source}");
            lowest = down;
        }
        assert_eq!(extent.down, lowest, "{source}");
        assert!(extent.left <= extent.right, "{source}");
    }
}

pub(super) const PIECES: &[&str] = &[
    "a",
    "x",
    "1",
    "+",
    "=",
    "(",
    ")",
    "[",
    "]",
    "|",
    ",",
    " ",
    "{",
    "}",
    "{",
    "}",
    "^",
    "_",
    "&",
    r"\\",
    "$",
    "%",
    "\n",
    "#",
    "~",
    "'",
    "é",
    "中",
    "😀",
    r"\",
    r"\frac",
    r"\sqrt",
    r"\sqrt[3]",
    r"\left",
    r"\right",
    r"\left(",
    r"\right)",
    r"\middle|",
    r"\big",
    r"\sum",
    r"\int",
    r"\limits",
    r"\mathbf",
    r"\boldsymbol",
    r"\mathbb",
    r"\mathrm",
    r"\text",
    r"\textsc",
    r"\textcolor{red}",
    r"\color{blue}",
    r"\operatorname",
    r"\hat",
    r"\overline",
    r"\underbrace",
    r"\begin{pmatrix}",
    r"\end{pmatrix}",
    r"\begin{align}",
    r"\end{align}",
    r"\begin{array}{c|c}",
    r"\end{array}",
    r"\begin{multline}",
    r"\end{multline}",
    r"\begin{flalign*}",
    r"\end{flalign*}",
    r"\begin{cases*}",
    r"\end{cases*}",
    r"\begin{foo}",
    r"\end{foo}",
    r"\begin",
    r"\end",
    r"\hline",
    r"\cline{1-2}",
    r"\multicolumn{2}{c}",
    r"\intertext",
    r"\shortintertext{a b}",
    r"\tag",
    r"\nonumber",
    r"\label{a}",
    r"\eqref{a}",
    r"\newcommand",
    r"\newcommand{\a}[1]",
    r"\def\a",
    r"\def\b#1",
    r"\a",
    r"\b",
    r"\let\a",
    r"\foo",
    r"\verb",
    r"\verb|x|",
    r"\sideset",
    r"\tensor",
    r"\indices",
    r"\sfrac",
    r"\prescript",
    r"\qty",
    r"\dv",
    r"\braket",
    r"\mathop",
    r"\not",
    r"\over",
    r"\choose",
    r"\rule{1em}{1em}",
    r"\hspace{1em}",
    r"\raisebox{1em}",
    r"\smash",
    r"\phantom",
    r"\mathchoice",
    r"\displaystyle",
    r"\kern1em",
    r"\DeclareMathOperator",
    r"\DeclarePairedDelimiter",
    r"\ensuremath",
    r"\cr",
    r"\xrightarrow",
    r"\begin{CD}",
    r"\end{CD}",
    "@>>>",
    r"\href{a}{b}",
    r"\href{a}",
    r"\url",
    r"\providecommand{\a}",
    r"\mathcal",
    r"\pmb",
    r"\char",
    r"\char`a",
    r"\expandafter",
    r"\noexpand",
    r"\futurelet",
    r"\@ifnextchar",
];

fn random(runs: usize, seed: u64) -> [usize; 4] {
    let mut dice = Dice(seed);
    let mut engine = Engine::new(1 << 16);
    let none = engine.definitions("");
    let mut states = [0; 4];
    for _ in 0..runs {
        let len = 1 + dice.roll(14);
        let source: String = (0..len).map(|_| PIECES[dice.roll(PIECES.len())]).collect();
        states[check(&mut engine, &none, &source) as usize] += 1;
    }
    println!("clean, marked, blank, failed: {states:?}");
    states
}

#[test]
fn random_pieces_do_no_harm() {
    let states = random(3_000, 1);
    // The generator reaches every end.
    assert!(states.iter().all(|&n| n > 20), "{states:?}");
}

/// Every formula of the corpus with a stretch taken out, doubled or replaced.
fn damaged(runs: usize, seed: u64) {
    let mut dice = Dice(seed);
    let mut engine = Engine::new(1 << 16);
    let none = engine.definitions("");
    for _ in 0..runs {
        for (_, source) in corpus::formulas() {
            let bounds: Vec<usize> = source.char_indices().map(|(at, _)| at).collect();
            let from = bounds[dice.roll(bounds.len())];
            let to = bounds[dice.roll(bounds.len())];
            let (from, to) = (from.min(to), from.max(to));
            let (head, body, tail) = (&source[..from], &source[from..to], &source[to..]);
            let damaged = match dice.roll(3) {
                0 => format!("{head}{tail}"),
                1 => format!("{head}{body}{body}{tail}"),
                _ => format!("{head}{}{tail}", PIECES[dice.roll(PIECES.len())]),
            };
            check(&mut engine, &none, &damaged);
        }
    }
}

#[test]
fn damaged_formulas_do_no_harm() {
    damaged(20, 2);
}

#[test]
#[ignore = "heavy"]
fn many_random_formulas_do_no_harm() {
    std::thread::scope(|scope| {
        for seed in 10..14 {
            scope.spawn(move || random(100_000, seed));
        }
        scope.spawn(|| damaged(400, 20));
    });
}

/// For every macro of this crate, arguments that are longer than the blanks
/// before a formula, of signs with three bytes, and with an error behind them.
/// If such an argument is read anew as a text of its own, the error is at a
/// place of that text, which is none of the formula.
fn long_arguments() -> Vec<String> {
    let long = "中".repeat(1400) + r"x\sqrt\sum+";
    let mut sources = vec![format!(
        r"\DeclarePairedDelimiter\p{{(}}{{)}}\p[{long}]{{x}}"
    )];
    for name in macros::names() {
        for arguments in [
            format!("{{{long}}}{{{long}}}{{{long}}}"),
            format!("[{long}]{{{long}}}{{{long}}}"),
            format!("*{{{long}}}{{x}}"),
            format!("({long}){{x}}"),
        ] {
            sources.push(format!("{name}{arguments}"));
        }
    }
    // The name of an environment is kept, in a macro that anyone can write.
    let name = "中".repeat(1400) + r"x\sqrt\sum+";
    sources.push(format!(r"\begin{{{name}}}\deve@open"));
    // An unknown command draws its name, which may be long too.
    sources.push(format!(r"\{}\sqrt\sum中", "a".repeat(5000)));
    sources
}

#[test]
fn formulas_made_to_hurt_end() {
    let deep = |open: &str, close: &str, n| [open.repeat(n), "x".into(), close.repeat(n)].concat();
    // Every macro calls the one before it twice.
    let bomb = |n: u8| {
        let name = |n| char::from(b'a' + n);
        let mut text = r"\def\za{x}".to_owned();
        for n in 1..n {
            let (new, old) = (name(n), name(n - 1));
            text += &format!(r"\def\z{new}{{\z{old}\z{old}}}");
        }
        text + &format!(r"\z{}", name(n - 1))
    };
    let sources = [
        deep("{", "}", 40),
        deep("{", "}", 10_000),
        deep("{", "", 10_000),
        deep("", "}", 10_000),
        deep(r"\frac{", "}{y}", 1_000),
        deep(r"\sqrt{", "}", 30),
        deep(r"\left(", r"\right)", 1_000),
        deep("x^{", "}", 1_000),
        deep(r"\begin{matrix}", r"\end{matrix}", 100),
        deep(r"\begin{matrix}", r"\end{matrix}", 2_400),
        deep(r"\begin{matrix}a&", r"\end{matrix}", 2_000),
        deep(r"\begin{multline}", r"\end{multline}", 1_000),
        deep(r"\mathbf{\boldsymbol{", "}}", 15),
        deep(r"\boldsymbol{\mathcal{", "}}", 15),
        deep(r"\pmb{", "}", 30),
        deep(r"\href{a}{", "}", 30),
        r"\foo".repeat(10_000),
        r"\foo{}{".repeat(5_000),
        r"\frac".repeat(5_000),
        "x^".repeat(5_000),
        "&".repeat(10_000),
        r"\\".repeat(10_000),
        r"\mathbb{1}".repeat(5_000),
        "中".repeat(10_000),
        "[".repeat(10_000),
        r"\sqrt[".repeat(5_000),
        r"\verb|".repeat(5_000),
        // Many texts between rows, many words, and many columns.
        format!(
            r"\begin{{align}}{}\end{{align}}",
            r"\hline\intertext{a}".repeat(3_000)
        ),
        format!(
            r"\begin{{gather}}\intertext{{{}}}\end{{gather}}",
            "a ".repeat(20_000)
        ),
        format!(r"\begin{{flalign}}{}\end{{flalign}}", "a&".repeat(20_000)),
        format!(
            r"\begin{{multline}}{}\end{{multline}}",
            r"a\\".repeat(10_000)
        ),
        // Many cells that end in an open command.
        format!(
            r"\begin{{matrix}}{}x\end{{matrix}}",
            r"\sqrt&".repeat(10_000)
        ),
        r"\frac{1}\\".repeat(5_000),
        "$".repeat(10_001),
        "x".repeat(65_536),
        "x".repeat(65_537),
        bomb(25),
        r"\def\a{\a\a}\a".into(),
        r"\def\a#1{\a{#1#1}}\a{x}".into(),
        r"\newcommand{\a}[1][\a]{\a}\a".into(),
        r"\newcommand{\frac}{\frac}\frac".into(),
        r"\begin{array}{*{999999}{c}}x\end{array}".into(),
        r"\begin{array}{*{99999999999999999999}{c}}x\end{array}".into(),
        r"\begin{array}{*{9}{*{9}{*{9}{*{9}{c}}}}}x\end{array}".into(),
        r"\begin{array}{*{200}{}}x\end{array}".into(),
        r"\multicolumn{999999999}{c}{x}".into(),
        r"\rule{1e30em}{1em}".into(),
        r"\rule{99999999999999999999999999999999999999999999em}{1em}x".into(),
        r"\hspace{-99999999999999999999999999999999999999999999em}x".into(),
        r"x\kern-5em y".into(),
        r"\raisebox{-99em}{x}".into(),
        "\0\u{1}\u{7f}\u{feff}\u{202e}x\u{301}\u{301}\u{301}".into(),
        r"\char999999999 x".into(),
        r"\textcolor{}{x}\textcolor{#}{y}".into(),
        // A repair inside of what was given up.
        r"\underbrace\operatorname\\_\braket\cr\char`a".into(),
        r"\mathrm\\)\begin{cases*}\choose\\\left}\mathrm\cr".into(),
        r"\#\$\%\&\_\{\}".into(),
    ];
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    for source in &sources {
        check(&mut engine, &none, source);
    }
    for source in &long_arguments() {
        check(&mut engine, &none, source);
    }
    // As definitions they do no harm either.
    for source in &sources[..sources.len() - 1] {
        let definitions = engine.definitions(source);
        check(&mut engine, &definitions, "x+y");
    }
}

/// Rows, columns, texts and numbers in every order, in the displays that are set
/// over the line.
#[test]
fn random_displays_stand_in_their_lines() {
    const ENVIRONMENTS: [&str; 6] = [
        "multline", "flalign", "align", "gather", "align*", "flalign*",
    ];
    const CELLS: [&str; 12] = [
        "a",
        "b+c",
        "=d",
        r"\frac{a}{b}",
        "&",
        "&",
        "&",
        r"\\ ",
        r"\\ ",
        r"\tag{x}",
        r"\nonumber",
        r"\intertext{so $x$ and thus}",
    ];
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    let mut dice = Dice(0x6A_0050);
    let (mut clean, mut spread) = (0, 0);
    for _ in 0..3_000 {
        let name = ENVIRONMENTS[dice.roll(ENVIRONMENTS.len())];
        let cells: String = (0..dice.roll(12))
            .map(|_| CELLS[dice.roll(CELLS.len())])
            .collect();
        let source = format!(r"\begin{{{name}}}{cells}\end{{{name}}}");
        clean += usize::from(check(&mut engine, &none, &source) == State::Clean);
        let formula = engine.formula(ask(&none, &source), &bare);
        spread += usize::from(formula.pieces.len() > 2);
        let is_one = !name.starts_with("multline") || formula.counted <= 1;
        assert!(is_one, "{source}");
    }
    assert!(clean > 1_500 && spread > 800, "{clean} {spread}");
}
