//! Independent geometry checks for the bearings of stretchy arrows.

use super::*;

fn clean(source: &str) -> Arc<Formula> {
    let formula = draw(source);
    assert_eq!(formula.state, State::Clean, "{source}");
    formula
}

fn near(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 0.001, "{actual} for {expected}");
}

fn unchanged_except_paths(a: &Formula, b: &Formula) {
    let size = |f: &Formula| [f.width, f.ascent, f.descent];
    assert_eq!(size(a), size(b));
    assert_eq!(a.smashed, b.smashed);
    assert_eq!(a.counted, b.counted);
    assert_eq!(a.links, b.links);
    assert_eq!(a.pieces, b.pieces);
    assert_eq!(a.items.len(), b.items.len());
    for (a, b) in a.items.iter().zip(&b.items) {
        assert_eq!((a.x, a.y, a.ink), (b.x, b.y, b.ink));
        if !matches!(a.shape, Shape::Path { .. }) {
            assert_eq!(a.shape, b.shape);
        }
    }
}

fn paths(formula: &Formula) -> Vec<&Item> {
    formula
        .items
        .iter()
        .filter(|item| matches!(item.shape, Shape::Path { fill: true, .. }))
        .collect()
}

fn points(item: &Item) -> Vec<[f32; 2]> {
    let Shape::Path { segments, .. } = &item.shape else {
        panic!("expected a path");
    };
    segments
        .iter()
        .filter_map(|step| match *step {
            Segment::Move([x, y]) | Segment::Line([x, y]) => Some([item.x + x, item.y + y]),
            Segment::Close => None,
            _ => panic!("expected a polygon"),
        })
        .collect()
}

fn span(item: &Item) -> [f32; 2] {
    let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
    for [x, _] in points(item) {
        left = left.min(x);
        right = right.max(x);
    }
    assert!(left < right);
    [left, right]
}

fn rigid_ends(after: &[&Item], before: &[&Item]) {
    assert_eq!(after.len(), before.len());
    for (i, (a, b)) in after.iter().zip(before).enumerate() {
        let [left, right] = span(b);
        let last = i + 1 == after.len();
        let (new, old) = (points(a), points(b));
        assert_eq!(new.len(), old.len());
        for ([x, y], [u, v]) in new.into_iter().zip(old) {
            assert_eq!(y, v);
            if u - left < 0.379 {
                near(x - u, if i == 0 { 0.0 } else { 1.0 / 18.0 });
            } else if right - u < 0.379 {
                near(x - u, if last { 0.0 } else { -1.0 / 18.0 });
            }
        }
    }
}

#[test]
fn the_tips_move_intact_and_the_labels_stay() {
    let (_, six) = corpus::formulas().find(|&(id, _)| id == 89).unwrap();
    for (source, count) in [(six, 6), (r"\xtwoheadrightarrow{}\xtwoheadleftarrow{}", 2)] {
        let actual = clean(source);
        let original = clean(&source.replace(r"}\x", r"}\kern0pt\x"));
        unchanged_except_paths(&actual, &original);
        let (after, before) = (paths(&actual), paths(&original));
        assert_eq!((after.len(), before.len()), (count, count));
        for pair in after.windows(2) {
            let gap = span(pair[1])[0] - span(pair[0])[1];
            assert!(gap >= 2.0 / 18.0 - 0.001, "{source} gap {gap}");
        }
        rigid_ends(&after, &before);
    }
}

#[test]
fn a_clearance_must_not_make_an_accepted_formula_too_wide() {
    // A short equivalent of a chain near the 1638.4 em cutoff.
    let fits = clean(r"\xrightarrow{}\xleftarrow{}\kern1635.4em");
    near(fits.width, 1635.4 + 2.0 * 1.469);
    let wider = draw(r"\xrightarrow{}\mkern2mu\xleftarrow{}\kern1635.4em");
    assert_eq!(wider.state, State::Failed);
    let line = clean(&r"\xrightarrow{}".repeat(1_040));
    near(line.width, 1_040.0 * 1.469);
    assert_eq!(paths(&line).len(), 1_040);
}

#[test]
fn each_extensible_relation_keeps_the_width_and_separates_both_ends() {
    for name in [
        "xleftarrow",
        "xrightarrow",
        "xleftrightarrow",
        "xLeftarrow",
        "xRightarrow",
        "xLeftrightarrow",
        "xhookleftarrow",
        "xhookrightarrow",
        "xmapsto",
        "xleftharpoondown",
        "xleftharpoonup",
        "xrightharpoondown",
        "xrightharpoonup",
        "xleftrightharpoons",
        "xrightleftharpoons",
        "xlongequal",
        "xtwoheadrightarrow",
        "xtwoheadleftarrow",
        "xtofrom",
        "xrightleftarrows",
        "xrightequilibrium",
        "xleftequilibrium",
    ] {
        let source = format!(r"\{name}{{}}");
        let alone = clean(&source);
        let triple = clean(&source.repeat(3));
        near(triple.width, 3.0 * alone.width);
        let arrows = paths(&triple);
        assert_eq!(arrows.len(), 3, "{name}");
        let spaced = clean(&[source.as_str(); 3].join(r"\kern0pt"));
        unchanged_except_paths(&triple, &spaced);
        rigid_ends(&arrows, &paths(&spaced));
        if matches!(name, "xtwoheadrightarrow" | "xtwoheadleftarrow") {
            near(alone.width, 0.888);
        }
        for pair in arrows.windows(2) {
            let gap = span(pair[1])[0] - span(pair[0])[1];
            assert!(gap >= 2.0 / 18.0 - 0.001, "{name} gap {gap}");
        }
    }
}

#[test]
fn only_the_shared_edge_changes() {
    let pair = clean(r"\xrightarrow{a}\xleftarrow{b}");
    let joined = clean(r"\xrightarrow{a}\kern0pt\xleftarrow{b}");
    unchanged_except_paths(&pair, &joined);
    let gap = |formula: &Formula| {
        let arrows = paths(formula);
        span(arrows[1])[0] - span(arrows[0])[1]
    };
    near(gap(&pair), 2.0 / 18.0);
    near(gap(&joined), 0.0);
    for (space, mu) in [(r"\,", 3.0), (r"\!", -3.0), (r"\mkern2mu", 2.0)] {
        let explicit = clean(&format!(r"\xrightarrow{{a}}{space}\xleftarrow{{b}}"));
        near(gap(&explicit), mu / 18.0);
        near(explicit.width - pair.width, mu / 18.0);
    }

    let letters = clean("A").width + clean("B").width;
    let around = clean(r"A\xrightarrow{a}\xleftarrow{b}B");
    near(around.width - pair.width - letters, 10.0 / 18.0);
    let expanded = with(
        r"\newcommand{\drarrow}{\xrightarrow{a}}",
        r"\drarrow \xleftarrow{b}",
    );
    assert!(expanded == pair);
}

#[test]
fn each_list_keeps_its_own_arrows() {
    for source in [
        r"x^{\xrightarrow{a}\xleftarrow{b}}",
        r"\xrightarrow[\xrightarrow{a}\xleftarrow{b}]{y}",
        r"\href{u}{\xrightarrow{a}\xleftarrow{b}}",
        r"\smash{\xrightarrow{a}\xleftarrow{b}}",
        r"z\tag*{$\xrightarrow{a}\xleftarrow{b}$}",
        r"\begin{matrix}\xrightarrow{a}\xleftarrow{b}&x\\a&b\end{matrix}",
        r"\begin{prooftree}\AXC{\xrightarrow{a}\xleftarrow{b}}\RL{r}\UIC{Q}\end{prooftree}",
    ] {
        let actual = clean(source);
        let original = clean(&source.replace(r"}\xleftarrow", r"}\kern0pt\xleftarrow"));
        unchanged_except_paths(&actual, &original);
        assert!(actual != original, "{source}");
    }

    for source in [
        r"\xrightarrow{a}{}\xleftarrow{b}",
        r"\xrightarrow{a}\\\xleftarrow{b}",
        r"\xrightarrow{a}\href{u}{\xleftarrow{b}}",
        r"\xrightarrow[\xrightarrow{a}]{\xleftarrow{b}}",
        r"\xrightarrow{a}\tag*{$\xleftarrow{b}$}",
        r"\begin{matrix}\xrightarrow{a}&\xleftarrow{b}\end{matrix}",
        r"\begin{prooftree}\AXC{P}\LL{\xrightarrow{a}}\RL{\xleftarrow{b}}\UIC{Q}\end{prooftree}",
    ] {
        let divided = source.replace(r"\xrightarrow{a}", r"\xrightarrow{a}\kern0pt");
        assert!(clean(source) == clean(&divided), "{source}");
    }
}

#[test]
fn ordinary_relations_accents_and_cd_keep_their_ink() {
    // Two arrows in an unused branch enable the walk without drawing them.
    for source in [
        r"\to\gets\xrightarrow{a}\gets",
        r"\overrightarrow{A}\overleftarrow{B}",
        r"\begin{CD}A@>f>>B\\@VgVV@VVhV\\C@>>k>D\end{CD}",
    ] {
        let before = clean(&format!(r"\mathchoice{{}}{{}}{{}}{{}}{source}"));
        let prefix = r"\mathchoice{}{\xrightarrow{}\xleftarrow{}}{}{}";
        let input = format!("{prefix}{source}");
        let mut engine = Engine::new(1 << 20);
        let definitions = engine.definitions("");
        let mut read = engine.read(&definitions, &input, true).unwrap();
        assert!(tree::correct(read.all()).arrows >= 2);
        assert!(before == clean(&input), "{source}");
    }
}
