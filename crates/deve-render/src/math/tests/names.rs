//! Numbers, labels and references of one formula after the other.

use std::collections::HashMap;

use super::{hostile::Dice, *};

/// What LaTeX says, by `scripts/latex-names.py`.
const NAMES: &str = include_str!("names.txt");

/// Where this crate says something else, and why the work item wants it so.
const DIFFERENT: [(&str, &str); 4] = [
    // LaTeX gives it the number that the next equation gets too.
    (
        r"\begin{equation}a\notag\label{a}\end{equation} ;; \begin{equation}b\label{b}\end{equation}",
        "1 b=1",
    ),
    // LaTeX numbers the empty row at the end.
    (
        r"\begin{align}a\\b\label{b}\\\end{align} ;; \begin{equation}c\label{c}\end{equation}",
        "3 b=2 c=3",
    ),
    // LaTeX forgets the first of two labels in a row.
    (
        r"\begin{align}a\label{a}\label{b}\\c\label{c}\end{align}",
        "2 a=1 b=1 c=2",
    ),
    // LaTeX writes the reference down as it is.
    (
        r"\begin{equation}a\label{a}\end{equation} ;; \begin{equation}b\tag{\ref{a}$'$}\label{b}\end{equation}",
        "1 a=1 b=1′",
    ),
];

/// Reads a document from the top, in the plainest way.
#[derive(Clone, Default)]
pub(crate) struct Plain {
    taken: u32,
    labels: HashMap<Arc<str>, Value>,
}

impl Plain {
    /// What a key names in the formulas so far, if they are all.
    pub(crate) fn value(&self, key: &str) -> Value {
        self.labels.get(key).cloned().unwrap_or(Value::Missing)
    }

    /// Read just the prefix before each tag, independently of the table's
    /// position arithmetic.
    pub(crate) fn scoped(&self, census: &Census) -> Vec<(usize, Value)> {
        census
            .scoped
            .iter()
            .map(|&(index, before)| {
                let mut prefix = self.clone();
                prefix.take(&Census {
                    labels: census.labels[..before as usize].to_vec().into(),
                    ..Census::default()
                });
                let i = index as usize;
                (i, prefix.value(&census.references[i]))
            })
            .collect()
    }

    /// Adds a formula, and says how it is drawn if it is the last one.
    fn add(&mut self, engine: &mut Engine, definitions: &Definitions, source: &str) -> Uses {
        let Some(census) = engine.census(definitions, source, true) else {
            return Uses::default();
        };
        let scoped = self.scoped(&census);
        let place = self.take(&census);
        let mut uses = census.uses(place, &|key| self.value(key));
        for (index, value) in scoped {
            uses.values[index] = value;
        }
        uses
    }

    /// Takes the next formula, and says where it stands.
    pub(crate) fn take(&mut self, census: &Census) -> Place {
        let place = Place {
            taken: Some(self.taken),
            again: census.labels.iter().any(|l| self.labels.contains_key(&l.0)),
        };
        for (key, named) in &census.labels {
            let value = match named {
                Named::Number(number) => Value::Number(self.taken + number),
                Named::Tag(tag) => tag
                    .resolve(&|key| self.value(key))
                    .map_or(Value::Missing, |tag| Value::Tag(Arc::new(tag))),
            };
            self.labels.entry(Arc::clone(key)).or_insert(value);
        }
        self.taken += census.numbers;
        place
    }
}

/// The signs of the last one of these formulas, those of its numbers behind a
/// `|`, and its state.
fn last(sources: &[&str]) -> (String, State) {
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    let mut plain = Plain::default();
    let mut uses = Uses::default();
    for source in sources {
        uses = plain.add(&mut engine, &none, source);
    }
    let source = sources.last().expect("a formula");
    let request = Request {
        uses: &uses,
        ..ask(&none, source)
    };
    let formula = engine.formula(request, &bare);
    let [body, numbers] = aside(&formula);
    let text = format!("{}|{}", signs(&body), signs(&numbers));
    (text, formula.state)
}

#[test]
fn labels_name_what_they_name_in_latex() {
    let mut different = 0;
    for line in NAMES.lines() {
        let (document, latex) = line.split_once('\t').expect("a tab");
        let mut engine = Engine::new(1 << 20);
        let none = engine.definitions("");
        let mut plain = Plain::default();
        let mut keys = Vec::new();
        for source in document.split(" ;; ") {
            plain.add(&mut engine, &none, source);
            let census = engine.census(&none, source, true);
            let labels = census.iter().flat_map(|census| census.labels.to_vec());
            keys.extend(labels.map(|(key, _)| key));
        }
        let mut ours = plain.taken.to_string();
        for key in keys {
            let uses = Uses {
                values: [plain.value(&key)].into(),
                ..Uses::default()
            };
            let source = format!(r"\ref{{{key}}}");
            let request = Request {
                uses: &uses,
                ..ask(&none, &source)
            };
            let text = signs(&engine.formula(request, &bare).items);
            ours += &format!(" {key}={text}");
        }
        let expected = DIFFERENT.iter().find(|(d, _)| *d == document);
        different += usize::from(expected.is_some());
        let latex = expected.map_or(latex.trim_end_matches('!'), |(_, ours)| ours);
        // A label without a name is written down by LaTeX, with nothing behind it.
        let same = |text: &str| {
            let text = format!("{text} ").replace('$', "").replace('*', "∗");
            text.replace("a= ", "").replace(' ', "")
        };
        assert_eq!(same(&ours), same(latex), "{document}");
    }
    assert_eq!(different, DIFFERENT.len());
}

#[test]
fn a_reference_shows_what_its_label_names() {
    let first = r"\begin{align}a\label{a}\\b\label{b}\\c\tag{T}\label{c}\\d\tag*{$x^2$}\label{d}\end{align}";
    for (source, expected) in [
        (r"\ref{b}", "2|"),
        (r"x=\eqref{b}+1", "x=(2)+1|"),
        (r"\ref{c}\eqref{c}", "T(T)|"),
        (r"\ref{d}\eqref{d}", "x2(x2)|"),
        (r"\text{by \eqref{a} and \ref{c}}", "by(1)andT|"),
        (r"\mathbf{\ref{b}}", "2|"),
        (r"a^{\ref{b}}", "a2|"),
        (r"\frac{\ref{a}}{\ref{b}}", "1-2|"),
        (
            r"\begin{align}x\\y\label{e}\\\ref{e}\end{align}",
            "xy4|(3)(4)(5)",
        ),
        (
            r"\begin{align}x\\\intertext{by \ref{a}}y\end{align}",
            "xy|(3)(4)by1",
        ),
        (r"x\tag{\ref{a}$'$}", "x|(1′)"),
        (r"x\tag{\eqref{c}}", "x|((T))"),
        (r"\begin{equation}x\tag{\ref{a}}\end{equation}", "x|(1)"),
        (r"\def\by#1{\eqref{#1}}\by{b}", "(2)|"),
    ] {
        let (seen, state) = last(&[first, source]);
        let is_same = |a: &str, b: &str| {
            let sorted = |text: &str| {
                let mut signs: Vec<char> = text.chars().collect();
                signs.sort_unstable();
                signs
            };
            sorted(a) == sorted(b)
        };
        assert!(is_same(&seen, expected), "{source}: {seen}");
        assert_eq!(state, State::Clean, "{source}");
    }
}

/// The digits of a reference are those of a text, in every font around it.
#[test]
fn a_reference_is_upright() {
    let first = r"\begin{equation}a\label{a}\end{equation}";
    for source in [
        r"\ref{a}",
        r"\mathit{\ref{a}}",
        r"\mathbf{\ref{a}}",
        r"\text{\ref{a}}",
    ] {
        let mut engine = Engine::new(1 << 20);
        let none = engine.definitions("");
        let mut plain = Plain::default();
        plain.add(&mut engine, &none, first);
        let uses = plain.add(&mut engine, &none, source);
        let request = Request {
            uses: &uses,
            ..ask(&none, source)
        };
        let items = &engine.formula(request, &bare).items;
        let [item] = &**items else {
            panic!("{source}: {items:?}");
        };
        let upright = draw(r"\text{1}").items[0].clone();
        assert_eq!(item.shape, upright.shape, "{source}");
    }
}

#[test]
fn what_is_missing_is_red_and_what_is_unknown_is_empty() {
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    let mut read = |source: &str, value: Value, taken| {
        let census = engine.census(&none, source, true).expect("it can refer");
        let place = Place {
            taken,
            again: false,
        };
        let uses = census.uses(place, &|_| value.clone());
        let request = Request {
            uses: &uses,
            ..ask(&none, source)
        };
        let formula = engine.formula(request, &bare);
        (signs(&formula.items), formula.state, formula.counted)
    };
    let red = |text: &str| (text.to_owned(), State::Marked, 0);
    let clean = |text: &str| (text.to_owned(), State::Clean, 0);
    assert_eq!(read(r"\ref{a_1}", Value::Missing, None), red("⟨a_1⟩"));
    assert_eq!(
        read(r"\eqref{a 1}+x", Value::Missing, None),
        red("⟨(a1)⟩+x")
    );
    let styled = r"\ref{a;background-color:#ff0000}";
    let key = "⟨a;background-color:#ff0000⟩";
    assert_eq!(read(styled, Value::Missing, None), red(key));
    assert_eq!(read(r"\ref{a}", Value::Unknown, None), clean(""));
    assert_eq!(read(r"\eqref{a}+x", Value::Unknown, None), clean("+x"));
    // Its own number, which waits for those before it.
    let align = r"\begin{align}a\\b\tag{T}\\c\end{align}";
    let mut number = |taken| read(align, Value::Unknown, taken);
    let clean = |text: &str| (text.to_owned(), State::Clean, 2);
    assert_eq!(number(None), clean("abc(T)"));
    assert_eq!(number(Some(8)), clean("abc(9)(T)(10)"));
    assert_eq!(number(Some(u32::MAX)).2, 2);
}

#[test]
fn what_latex_refuses_is_marked() {
    let first = r"\begin{align}a\label{a}\\b\tag{T}\label{b}\end{align}";
    for (sources, expected) in [
        (&[first, r"\begin{align}x\label{a}\end{align}"][..], "x|(2)"),
        (&[first, r"x\tag{S}\label{b}"], "x|(S)"),
        (&[r"\begin{align}x\label{a}\label{b}\end{align}"], "x|(1)"),
        (
            &[r"\begin{align}x\label{a}\\y\label{a}\end{align}"],
            "xy|(1)(2)",
        ),
        // A tag can name only what stands before it, where it is a name itself.
        (
            &[r"x\tag{\ref{c}}\label{b}", r"y\tag{U}\label{c}", r"\ref{b}"],
            "⟨c⟩|",
        ),
    ] {
        assert_eq!(
            last(sources),
            (expected.to_owned(), State::Marked),
            "{sources:?}"
        );
    }
    // The first one of them counts.
    let again = r"\begin{align}x\label{a}\end{align}";
    assert_eq!(last(&[first, again, r"\ref{a}"]).0, "1|");
    // A label that names nothing is not defined, so this one is the first.
    let nothing = r"\begin{align}x\notag\label{a}\end{align}\label{b}";
    assert_eq!(last(&[nothing, first]).1, State::Clean);
}

#[test]
fn a_line_of_text_has_no_numbers() {
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    for (source, expected) in [
        (r"\begin{align}a\label{a}\end{align}", "a"),
        (r"\begin{aligned}a\tag{T}\end{aligned}", "a"),
        (r"a\tag{T}\label{a}", "a"),
        (r"a\label{a}", "a"),
        (r"\begin{matrix}a\end{matrix}", "a"),
    ] {
        assert_eq!(engine.census(&none, source, false), None);
        let request = Request {
            display: false,
            ..ask(&none, source)
        };
        let formula = engine.formula(request, &bare);
        assert_eq!(
            (signs(&formula.items), formula.counted),
            (expected.into(), 0)
        );
        let is_right = !source.contains("align") && !source.contains("tag");
        let state = [State::Marked, State::Clean][usize::from(is_right)];
        assert_eq!(formula.state, state, "{source}");
    }
    let refers = r"\ref{a}\begin{align}b\label{b}\end{align}";
    let census = engine.census(&none, refers, false).expect("it refers");
    assert_eq!((census.numbers, census.labels.len()), (0, 0));
    assert_eq!(*census.references, ["a".into()]);
}

/// What the table counts is what stands on the page.
#[test]
fn a_census_counts_what_is_drawn() {
    const PIECES: [&str; 22] = [
        "a",
        "=b",
        "&",
        r"\\ ",
        r"\\ ",
        r"\label{a}",
        r"\label{b}",
        r"\tag{T}",
        r"\tag*{\ref{a}}",
        r"\tag",
        r"\notag",
        r"\nonumber ",
        r"\ref{b}",
        r"\intertext{by \ref{a}}",
        r"\begin{aligned}",
        r"\end{aligned}",
        r"\begin{align}",
        r"\end{align}",
        r"\begin{multline}",
        r"\end{multline}",
        "}",
        r"\sqrt",
    ];
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    let mut check = |source: &str| {
        let census = engine.census(&none, source, true).unwrap_or_default();
        let uses = census.uses(Place::default(), &|_| Value::Unknown);
        let before = engine.work().parses;
        let request = Request {
            uses: &uses,
            ..ask(&none, source)
        };
        let formula = engine.formula(request, &bare);
        if formula.state == State::Failed {
            return (0, 0);
        }
        assert_eq!(formula.counted, census.numbers, "{source}");
        // They stand there, one after the other.
        let numbers = signs(&formula.items)
            .matches(|c: char| c.is_ascii_digit())
            .count();
        if source.contains(|c: char| c.is_ascii_digit()) || !none.can_count(source) {
            return (0, 0);
        }
        assert_eq!(engine.work().parses, before, "{source} was read again");
        assert!(numbers as u32 >= census.numbers, "{source}");
        (census.numbers, census.labels.len())
    };
    corpus::formulas().for_each(|(_, source)| {
        check(source);
    });
    let mut dice = Dice(0x6a_0080);
    let (mut numbers, mut labels) = (0, 0);
    for _ in 0..4_000 {
        let name = ["align", "multline", "gather", "flalign", "align*"][dice.roll(5)];
        let cells = (0..dice.roll(9)).map(|_| PIECES[dice.roll(PIECES.len())]);
        let source = format!(
            r"\begin{{{name}}}{}\end{{{name}}}",
            cells.collect::<String>()
        );
        let found = check(&source);
        (numbers, labels) = (numbers + found.0, labels + found.1);
    }
    assert!(numbers > 2_500 && labels > 500, "{numbers} {labels}");
}

/// A long tag is no name, and thousands of references to a short one do not
/// take gigabytes.
#[test]
fn references_have_a_bound() {
    // An empty group is a node as well.
    let tag = |n: usize| format!(r"x\tag{{T{}}}\label{{a}}", "{}".repeat(n - 1));
    let is_named = |tag: &str| last(&[tag, r"\ref{a}"]).1 == State::Clean;
    assert!(is_named(&tag(1024)) && !is_named(&tag(1025)));
    let deep = |n| {
        format!(
            r"x\tag{{{}T{}}}\label{{a}}",
            r"\text{".repeat(n),
            "}".repeat(n)
        )
    };
    assert!(is_named(&deep(10)));
    // Each tag refers twice to the one before it.
    let mut sources = vec![r"x\tag{TT}\label{l0}".to_owned()];
    for i in 1..40 {
        let before = i - 1;
        let reference = format!(r"\ref{{l{before}}}");
        sources.push(format!(r"x\tag{{{reference}{reference}}}\label{{l{i}}}"));
    }
    let check = |key: &str| {
        let reference = format!(r"\ref{{{key}}}");
        let mut all: Vec<&str> = sources.iter().map(String::as_str).collect();
        all.push(&reference);
        last(&all)
    };
    assert_eq!(check("l3"), (format!("{}|", "T".repeat(16)), State::Clean));
    assert_eq!(check("l39").1, State::Marked);
    // 16 of the largest fit.
    let many = r"\ref{a}".repeat(300);
    let (signs, state) = last(&[&tag(1000), &many]);
    assert_eq!(state, State::Marked);
    assert_eq!(signs.matches('T').count(), 16);
}
