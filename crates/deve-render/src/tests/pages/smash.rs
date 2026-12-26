//! The ink of ordinary formulas with a smash, on whatever part of the text the
//! window shows.

use super::{Pane, after, by, caret, clip::boxes, paper};
use crate::{Color, DisplayList, Flow, Mode, Scroll};
use proptest::{prelude::*, test_runner::RngSeed};

fn seen(pane: &Pane) -> Vec<Option<Color>> {
    let mut list = DisplayList::default();
    pane.show().paint(&mut list);
    boxes(&list)
}

/// None of these reaches further out of its line than the lowest window is high.
fn any_text() -> impl Strategy<Value = String> {
    let block = prop_oneof![
        Just("words and more words on a line that wraps, and `code`"),
        Just("# Heading"),
        Just(r"$$x\smash{\frac{a}{b}}$$"),
        Just(r"words $\smash{\frac{\frac{a}{b}}{\sqrt{c}}}$ and words"),
        Just(r"$$\smash{\sum_{i=1}^{n}} x_i = \smash{\int_0^1} f$$"),
        Just(r"$$\smash[b]{\underbrace{a+b+c}_{n}}$$"),
        Just(r"$$\smash[t]{\overbrace{a+b+c}^{n}}$$"),
        Just(r"$$y\smash{\begin{pmatrix}a\\b\\c\\d\\e\end{pmatrix}}$$"),
        Just("- $\\smash{\\bigcup_{k}} A_k$\n- b"),
        Just("|a|$x\\smash{\\frac{a}{b}}$|\n|-|-|\n|$\\smash{\\frac{a}{b}}$|b|\n|c|d|"),
    ];
    prop::collection::vec(block, 1..24).prop_map(|blocks| blocks.join("\n\n"))
}

fn any_flow() -> impl Strategy<Value = Flow> {
    prop_oneof![
        Just(Flow::Scroll),
        (100..200u16, 60..200u16, 1..3u32).prop_map(|(w, h, columns)| paper(
            w.into(),
            h.into(),
            columns,
            1.0
        )),
    ]
}

/// A caret in the middle of the text can bring a panel below a formula.
fn open(text: &str, flow: Flow, height: f32, is_live: bool) -> Pane {
    let mode = if is_live { Mode::Live } else { Mode::Preview };
    let mut pane = Pane::new(text, mode, 260.0, height);
    pane.settings.flow = flow;
    let middle = text.len() / 2;
    let formula = text[middle..].find("smash").map_or(0, |i| middle + i);
    pane.selections = vec![caret(after(formula))];
    pane
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 150,
        rng_seed: RngSeed::Fixed(0x6a_0054),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn a_window_shows_a_part_of_the_whole(
        text in any_text(),
        flow in any_flow(),
        is_live in any::<bool>(),
        height in 80..240u16,
        steps in prop::collection::vec((-300..400i16, any::<bool>()), 1..8),
    ) {
        const ALL: f32 = 6_000.0;
        let open = |height| {
            let mut pane = open(&text, flow, height, is_live);
            pane.update(Scroll::Keep);
            pane.finish();
            pane.update(Scroll::Keep);
            let top = pane.update(Scroll::Keep).scroll.offset.y();
            let scroll = pane.update(by(-top)).scroll;
            prop_assert!(scroll.exact && scroll.content.height() <= ALL);
            Ok(pane)
        };
        let large = open(ALL)?;
        // Where it goes depends on the window.
        prop_assume!(large.show().float().is_none());
        let whole = seen(&large);
        let mut small = open(f32::from(height))?;
        for (y, is_down) in steps {
            small.is_down = is_down;
            let top = small.update(by(y.into())).scroll.offset.y();
            if top.fract() == 0.0 {
                let part = &whole[top as usize * 260..][..usize::from(height) * 260];
                let same = seen(&small).iter().zip(part).position(|(a, b)| a != b);
                prop_assert_eq!(same.map(|i| (i % 260, i / 260)), None, "at {}", top);
            }
        }
    }

    /// Also what has only an estimate for its height until it comes near.
    #[test]
    fn a_drag_moves_the_ink_with_the_text(
        text in any_text(),
        flow in any_flow(),
        is_live in any::<bool>(),
        height in 80..240u16,
        steps in prop::collection::vec(-70..70i16, 1..12),
        start in 0..1_000i16,
    ) {
        let mut pane = open(&text, flow, height.into(), is_live);
        pane.view.ahead = 1;
        pane.update(Scroll::Keep);
        pane.update(by(start.into()));
        pane.is_down = true;
        pane.update(Scroll::Keep);
        for y in steps {
            let _ = pane.view.advance(&pane.doc, &mut pane.res.borrow_mut(), 1);
            let mut has_float = pane.show().float().is_some();
            let old = seen(&pane);
            let first = pane.show().lines().next().map(|line| after(line.range.start));
            let place = |pane: &Pane| Some(pane.show().caret(first?).ok()?.rect.y);
            let was = place(&pane);
            pane.update(by(y.into()));
            let Some(moved) = was.zip(place(&pane)).map(|(was, now)| was - now) else {
                continue;
            };
            // A float is beside its line, and over the others.
            has_float |= pane.show().float().is_some();
            if moved.fract() != 0.0 || has_float {
                continue;
            }
            let new = seen(&pane);
            let rows = i32::from(height);
            for row in 0.max(-moved as i32)..rows.min(rows - moved as i32) {
                let [a, b] = [row + moved as i32, row].map(|r| r as usize * 260);
                prop_assert_eq!(&old[a..a + 260], &new[b..b + 260], "row {} by {}", row, moved);
            }
        }
    }
}
