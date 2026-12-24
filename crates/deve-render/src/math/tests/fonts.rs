//! Which font draws which sign, and in which colour. The sizes are in the
//! tables of `corpus`.

use ratex_font::FontId;

use super::*;

/// The built-in signs of a formula, each with its font.
fn fonts(source: &str) -> Vec<(char, FontId)> {
    let formula = draw(source);
    assert_eq!(formula.state, State::Clean, "{source}");
    let signs = formula.items.iter().filter_map(|item| match item.shape {
        Shape::Glyph {
            face: Face::BuiltIn(font, c),
            ..
        } => Some((c, font)),
        _ => None,
    });
    signs.collect()
}

#[test]
fn a_font_reaches_everything_inside_it() {
    use FontId::{
        AmsRegular as Ams, CaligraphicRegular as Cal, MainBold, MainRegular, MathBoldItalic,
        MathItalic, SansSerifRegular as Sans,
    };
    let cases: &[(&str, &[(char, FontId)])] = &[
        // Letters and digits, but not the operators.
        (
            r"\mathbf{a+1}",
            &[('a', MainBold), ('+', MainRegular), ('1', MainBold)],
        ),
        // RaTeX stops at the first fraction or root.
        (r"\mathbf{\frac{a}{b}}", &[('a', MainBold), ('b', MainBold)]),
        (r"\mathsf{x_i}", &[('x', Sans), ('i', Sans)]),
        // `\boldsymbol` takes the operators too, and leaves digits upright.
        (
            r"\boldsymbol{a+1}",
            &[('a', MathBoldItalic), ('+', MainBold), ('1', MainBold)],
        ),
        (
            r"\boldsymbol{\frac{\alpha}{b}}",
            &[('α', MathBoldItalic), ('b', MathBoldItalic)],
        ),
        (
            r"\boldsymbol{\sin x}",
            &[
                ('s', MainBold),
                ('i', MainBold),
                ('n', MainBold),
                ('x', MathBoldItalic),
            ],
        ),
        // The inner font wins, and becomes bold where there is a bold one.
        (r"\boldsymbol{\mathrm{a}}", &[('a', MainBold)]),
        (r"\boldsymbol{\mathbb{R}}", &[('R', Ams)]),
        (r"\boldsymbol{\mathcal{F}}", &[('F', Cal); 3]),
        (
            r"\mathbf{a\mathrm{b}}",
            &[('a', MainBold), ('b', MainRegular)],
        ),
        // A name has a font of its own, and its signs that are no letters too.
        (
            r"\mathbf{\operatorname{a}}\operatorname{\pi}",
            &[('a', MainRegular), ('π', MathItalic)],
        ),
        // Text is no mathematics.
        (r"\mathbf{\text{a}}", &[('a', MainRegular)]),
    ];
    for (source, expected) in cases {
        assert_eq!(fonts(source), *expected, "{source}");
    }
}

/// A sign is bold or it is not: more commands around it draw no more.
#[test]
fn bold_twice_is_bold() {
    for sign in [
        "x",
        "+",
        "1",
        r"\sin",
        r"\mathcal{F}",
        r"\mathfrak{g}",
        r"\mathcal{F}^x",
    ] {
        for outer in [r"\boldsymbol", r"\bm", r"\mathbf", r"\mathcal"] {
            let once = draw(&format!(r"\boldsymbol{{{sign}}}"));
            for depth in 1..8 {
                let open = format!("{outer}{{").repeat(depth);
                let source = format!(r"{open}\boldsymbol{{{sign}}}{}", "}".repeat(depth));
                let formula = draw(&source);
                assert_eq!(formula.items, once.items, "{source}");
            }
        }
    }
    // Without a bold font, bold is three copies. So is `\pmb`, at any depth, and
    // both together are nine at most.
    let count = |source: &str| draw(source).items.len();
    let counts = [
        r"\pmb{x}",
        r"\pmb{\pmb{x}}",
        r"\pmb{\mathbf{\pmb{\text{\pmb{x}}}}}",
        r"\pmb{\boldsymbol{\boldsymbol{\mathcal{F}}}}",
        r"\boldsymbol{\boldsymbol{\pmb{\pmb{\mathcal{F}}}}}",
    ];
    assert_eq!(counts.map(count), [3, 3, 3, 9, 9]);
}

/// An operator in a font keeps the space around it.
#[test]
fn a_font_keeps_the_space_of_operators() {
    for (plain, bold) in [("a+b", r"\boldsymbol{+}"), ("a=b", r"\boldsymbol{=}")] {
        let apart = |source: &str| {
            let formula = draw(source);
            find(&formula, 'b').x - find(&formula, 'a').x
        };
        let sign = &plain[1..2];
        let bold = apart(&format!("a{bold}b"));
        assert!(bold > apart(&format!("a{{{sign}}}b")) + 0.4, "{plain}");
        assert!((bold - apart(plain)).abs() < 0.2, "{plain}");
    }
}

#[test]
fn colours_are_those_of_the_text_unless_they_are_written() {
    let inks = |source: &str| draw(source).items.iter().map(|i| i.ink).collect::<Vec<_>>();
    assert_eq!(inks(r"x\frac{a}{b}"), [Ink::Text; 4]);
    assert_eq!(
        inks(r"\textcolor{red}{x}y"),
        [Ink::Fixed([255, 0, 0, 255]), Ink::Text]
    );
    assert_eq!(
        inks(r"\textcolor{#0000ff}{x}"),
        [Ink::Fixed([0, 0, 255, 255])]
    );
    assert_eq!(inks(r"\textcolor{black}{x}"), [Ink::Fixed([0, 0, 0, 255])]);
    // RaTeX draws an unknown colour as that of the text, and says nothing.
    assert_eq!(inks(r"\textcolor{redd}{x}y"), [Ink::Error, Ink::Text]);
}

/// The hollow 1 is an outline of this crate, as high as the 1 of the text.
#[test]
fn the_indicator_needs_no_font() {
    for command in [r"\mathbb", r"\mathbbm", r"\mathds"] {
        let formula = draw(&format!("{command}{{1}}"));
        assert_eq!(formula.state, State::Clean, "{command}");
        let one = draw("1");
        assert!((formula.ascent - one.ascent).abs() < 0.03);
        assert!((formula.width - one.width).abs() < 0.01);
        let Shape::Path { segments, fill } = &formula.items[0].shape else {
            panic!("no outline");
        };
        assert!(fill);
        for segment in segments {
            if let Segment::Move([x, y]) | Segment::Line([x, y]) = *segment {
                assert!((0.0..=0.5).contains(&x) && (-0.67..=0.0).contains(&y));
            }
        }
    }
    // Other digits and small letters are left to the host.
    assert_eq!(draw(r"\mathbb{2}").state, State::Marked);
    assert_eq!(draw(r"\mathbb{k}").state, State::Clean);
}
