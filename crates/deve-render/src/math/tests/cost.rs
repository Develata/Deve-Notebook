//! The work on a formula grows with its length and no faster. Counted, and not
//! timed.

use std::cell::Cell;

use super::{super::structure::Structure, hostile::Dice, *};

/// How often a unit or a repair was looked at for each reading and each byte of
/// the source.
fn looks([before, unit, after]: [&str; 3], n: usize) -> f64 {
    let source = [before, &unit.repeat(n), after].concat();
    let mut engine = Engine::new(1 << 20);
    let none = engine.definitions("");
    engine.formula(ask(&none, &source), &bare);
    let Work { looks, parses, .. } = engine.work();
    looks as f64 / (parses.max(1) * source.len() as u64) as f64
}

/// Checks a text in which `unit` is repeated, at two lengths. A pass over all of
/// the rest at every unit would make the second number four times the first.
fn check(text: [&str; 3], n: usize, most: f64) {
    let (small, large) = (looks(text, n), looks(text, 4 * n));
    assert!(
        small <= most && large <= most,
        "{text:?}: {small:.1} and {large:.1} for each reading and byte"
    );
}

#[test]
fn a_repair_looks_at_every_unit_a_bounded_number_of_times() {
    for text in [
        // Cells that are whole, and one that is not.
        [r"\begin{matrix}", "x&", r"\sqrt&y\end{matrix}"],
        [r"\begin{matrix}", r"\sqrt&", r"y\end{matrix}"],
        [r"\begin{matrix}", r"\frac{1}\\", r"y\end{matrix}"],
        [r"\begin{matrix}", r"{a&b}\\", r"\sqrt&y\end{matrix}"],
        ["", r"\frac{a}{b}+", r"\frac"],
        ["", r"\frac{a}", ""],
        ["", r"\foo{}", "x"],
        ["", r"\foo", r"\begin{foo}x\end{foo}"],
        ["", "{a}", r"\big+"],
        ["", "}", "x"],
        ["{", r"\left(", "x"],
        ["", r"\begin{cases}1&", "x"],
        ["", "$", "x"],
        ["", "[", r"\sqrt["],
        ["", "x^", "y"],
    ] {
        check(text, 200, 4.0);
    }
}

#[test]
fn random_repairs_are_linear() {
    let mut dice = Dice(0x6a_0201);
    for _ in 0..400 {
        let mut some = |most: usize| -> String {
            let pieces = 1 + dice.roll(most);
            let pieces = (0..pieces).map(|_| hostile::PIECES[dice.roll(hostile::PIECES.len())]);
            pieces.collect()
        };
        let (before, unit, after) = (some(4), some(5), some(4));
        check([&before, &unit, &after], 30, 8.0);
    }
}

#[test]
fn the_host_is_asked_once_for_each_sign() {
    let asked = |source: &str| {
        let count = Cell::new(0);
        let host = |_| {
            count.set(count.get() + 1);
            None
        };
        let mut engine = Engine::new(1 << 20);
        let none = engine.definitions("");
        engine.formula(ask(&none, source), &host);
        count.get()
    };
    assert_eq!(asked(&"中".repeat(500)), 1);
    let different: String = ('\u{4E00}'..).take(500).collect();
    assert_eq!(asked(&different.repeat(2)), 500);
}

/// Without a bound a repair that does not help could be made for ever.
#[test]
fn one_place_is_filled_three_times_at_most() {
    let mut cells = Structure::of(r"\frac&a").expect("a short text");
    assert_eq!((0..10).filter(|_| cells.fill_cells()).count(), 3);
    let mut end = Structure::of(r"\frac").expect("a short text");
    let fills = (0..10).filter(|_| {
        let place = end.after_ends(5);
        end.fill((5, place), "{}")
    });
    assert_eq!(fills.count(), 3);
}
