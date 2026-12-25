//! Where the signs of a formula stand, beside the places that LaTeX gives them.
//!
//! `places.txt` comes from `scripts/latex-places.py`, and nothing in it from this
//! crate. A line is a formula in display style, a tab, and `sign x y` for each
//! letter and digit, or `- x y width height` for a rule by its upper left
//! corner, in em from the left end of the baseline and downwards.

use super::*;

const PLACES: &str = include_str!("places.txt");

/// What our item is in the terms of the table, if the table has its like.
pub(super) fn place(item: &Item) -> Option<(char, Vec<f32>)> {
    match item.shape {
        Shape::Glyph {
            face: Face::BuiltIn(_, c),
            ..
        } if c.is_ascii_alphanumeric() => Some((c, vec![item.x, item.y])),
        Shape::Line {
            width, thickness, ..
        } => Some((
            '-',
            vec![item.x, item.y - thickness / 2.0, width, thickness],
        )),
        Shape::Rect { width, height } => Some(('-', vec![item.x, item.y, width, height])),
        _ => None,
    }
}

pub(super) fn expected(entry: &str) -> (char, Vec<f32>) {
    let mut parts = entry.split(' ');
    let sign = parts.next().and_then(|sign| sign.chars().next());
    let numbers = parts.map(|number| number.parse().expect("a number"));
    (sign.expect("a sign"), numbers.collect())
}

/// Formulas with a sign that stands elsewhere, and why.
const DIFFERENT: &[(&str, &str)] = &[
    (
        r"\sqrt[n]{\frac{a}{b}}",
        "the root stands 0.19 em and its index 0.35 em further to the right",
    ),
    (
        r"\begin{smallmatrix}a&b\\c&d\end{smallmatrix}",
        "its rows are 0.03 em further apart and it has no space at its sides",
    ),
    (
        r"\underbrace{a+b}_n",
        "what is below a brace stands 0.09 em closer to it",
    ),
    (
        r"\boxed{a+b}",
        "the sides of the frame reach over its corners",
    ),
    (
        r"\text{for all }x",
        "a space of text is 0.25 em wide and not 0.33 em",
    ),
];

/// Whether both draw the same signs at the same places.
///
/// A baseline may be off by a hundredth of an em. So may a sign across, unless
/// there are scripts: LaTeX sets them in a wider font of their own, where KaTeX
/// makes the letters of the text smaller, and that moves what follows them.
pub(super) fn is_same(
    ours: &[(char, Vec<f32>)],
    latex: &[(char, Vec<f32>)],
    has_scripts: bool,
) -> bool {
    let across = if has_scripts { 0.23 } else { 0.01 };
    let most = [across, 0.01, across, 0.01];
    let mut pairs = ours.iter().zip(latex);
    ours.len() == latex.len()
        && pairs.all(|((a, ours), (b, latex))| {
            let mut pairs = ours.iter().zip(latex).zip(most);
            a == b && pairs.all(|((a, b), most)| (a - b).abs() <= most)
        })
}

#[test]
fn signs_stand_where_latex_puts_them() {
    let (mut wrong, mut compared) = (Vec::new(), 0);
    for line in PLACES.lines() {
        let (source, places) = line.split_once('\t').expect("a formula and its places");
        let formula = draw(source);
        let is_script =
            |item: &Item| matches!(item.shape, Shape::Glyph { scale, .. } if scale < 1.0);
        let has_scripts = formula.items.iter().any(is_script);
        let mut ours: Vec<_> = formula.items.iter().filter_map(place).collect();
        let mut latex: Vec<_> = places.split(';').map(expected).collect();
        // LaTeX makes a brace of rules and pieces, and we an outline.
        if source.contains("brace") {
            latex.retain(|(sign, _)| *sign != '-');
        }
        // Not drawn in the same order.
        for signs in [&mut ours, &mut latex] {
            signs.sort_by(|(a, at), (b, other)| {
                let places = || at[0].total_cmp(&other[0]).then(at[1].total_cmp(&other[1]));
                a.cmp(b).then_with(places)
            });
        }
        let is_listed = DIFFERENT.iter().any(|(listed, _)| *listed == source);
        if is_same(&ours, &latex, has_scripts) == is_listed {
            wrong.push(format!("{source}: {ours:.3?} for {latex:.3?}"));
        }
        compared += latex.len();
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!((PLACES.lines().count(), compared), (37, 151));
}
