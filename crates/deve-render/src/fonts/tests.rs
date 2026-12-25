//! Which face draws what, and which fonts are refused.

use std::sync::Arc;

use super::*;
use crate::tests::font::{Made, ascii};

fn made(fonts: &[Made]) -> Fonts {
    Fonts::new(fonts.iter().map(Made::font).collect()).unwrap()
}

fn choice(fonts: &mut Fonts, piece: &str, family: &str, weight: u16, slanted: bool) -> Choice {
    let wanted = fonts.wanted(&Wanted {
        family: family.into(),
        weight,
        slanted,
    });
    fonts.choose(piece, wanted).unwrap()
}

fn face(fonts: &mut Fonts, piece: &str, family: &str) -> u16 {
    choice(fonts, piece, family, 400, false).face.0
}

#[test]
fn the_list_is_the_order_of_fallback() {
    let all = [
        Made::new("One", ascii()),
        // cosmic-text would go to a font with this name first.
        Made::new("Emoji", [('a', 500), ('中', 1000)]),
        Made::new("Two", [('a', 500), ('中', 1000), ('ж', 500)]),
    ];
    let mut fonts = made(&all);
    assert_eq!(face(&mut fonts, "a", "One"), 0);
    assert_eq!(face(&mut fonts, "中", "One"), 1);
    assert_eq!(face(&mut fonts, "ж", "One"), 2);
    // Its own family first, then the list from its start.
    assert_eq!(face(&mut fonts, "中", "two"), 2);
    assert_eq!(face(&mut fonts, "b", "Two"), 0);
    // A family that is not there is the first one.
    assert_eq!(face(&mut fonts, "a", "None"), 0);
    // The formula fonts are the last ones, and they are always there.
    assert_eq!(face(&mut fonts, "Γ", "One"), 3);
    assert_eq!(face(&mut made(&[]), "a", "One"), 0);
    let wanted = fonts.wanted(&Wanted {
        family: "One".into(),
        weight: 400,
        slanted: false,
    });
    assert_eq!(fonts.choose("\u{10ffff}", wanted), None);
}

/// A font may say that its letters reach over the page.
#[test]
fn a_wild_font_has_the_height_of_two_lines_at_most() {
    let extent = |height| {
        let wild = Made {
            height,
            ..Made::new("One", ascii())
        };
        let mut fonts = made(&[wild]);
        let wanted = fonts.wanted(&Wanted {
            family: "One".into(),
            weight: 400,
            slanted: false,
        });
        fonts.extent(wanted)
    };
    assert_eq!(extent((30_000, -30_000)), (2.0, 2.0));
    // Its letters stand below the baseline, or above it.
    assert_eq!(extent((-300, -900)), (0.0, 0.9));
    assert_eq!(extent((900, 300)), (0.9, 0.0));
}

/// The store of choices is emptied when it is full, and the answers stay.
#[test]
fn the_choices_that_are_kept_have_a_bound() {
    let mut fonts = made(&[Made::new("One", ascii())]);
    for weight in 1..=200 {
        for c in '!'..='~' {
            let choice = choice(&mut fonts, c.encode_utf8(&mut [0; 4]), "One", weight, false);
            assert_eq!(choice.face.0, 0);
            assert!(fonts.chosen.len() <= 16_384);
        }
    }
}

#[test]
fn slant_and_weight_choose_within_a_family() {
    let with = |weight, slanted| Made {
        weight,
        slanted,
        ..Made::new("One", ascii())
    };
    let mut fonts = made(&[with(400, false), with(700, false), with(400, true)]);
    let mut ask = |weight, slanted| {
        let choice = choice(&mut fonts, "a", "One", weight, slanted);
        (choice.face.0, choice.embolden, choice.slant)
    };
    assert_eq!(ask(400, false), (0, false, false));
    assert_eq!(ask(500, false), (0, false, false));
    assert_eq!(ask(600, false), (1, false, false));
    assert_eq!(ask(700, false), (1, false, false));
    assert_eq!(ask(400, true), (2, false, false));
    // The slant counts more than the weight, and the weight is made.
    assert_eq!(ask(700, true), (2, true, false));
    let mut fonts = made(&[with(400, false)]);
    let choice = choice(&mut fonts, "a", "One", 700, true);
    assert_eq!((choice.embolden, choice.slant), (true, true));
}

#[test]
fn a_character_and_its_marks_take_one_face() {
    let all = [
        Made::new("One", [('e', 500), ('x', 500)]),
        Made::new("Two", [('e', 500), ('\u{301}', 0), ('\u{1f469}', 1000)]),
        Made {
            has_colours: true,
            ..Made::new("Colours", [('1', 500), ('\u{2764}', 1000)])
        },
        Made::new("Three", [('1', 500), ('\u{2764}', 1000)]),
    ];
    let mut fonts = made(&all);
    assert_eq!(face(&mut fonts, "e", "One"), 0);
    assert_eq!(face(&mut fonts, "e\u{301}", "One"), 1);
    // No face has all of it, so the character counts.
    assert_eq!(face(&mut fonts, "x\u{301}", "One"), 0);
    // What only says something about its neighbours is in no font.
    assert_eq!(face(&mut fonts, "\u{1f469}\u{200d}", "One"), 1);
    assert_eq!(face(&mut fonts, "\u{200b}", "Three"), 3);
    // U+FE0F asks for a picture.
    assert_eq!(face(&mut fonts, "\u{2764}", "Three"), 3);
    assert_eq!(face(&mut fonts, "\u{2764}\u{fe0f}", "Three"), 2);
    assert_eq!(face(&mut fonts, "e\u{fe0f}", "One"), 0);
}

#[test]
fn a_bad_font_is_named() {
    let good = Made::new("One", ascii());
    let refuse = |font: Font| {
        let fonts = vec![good.font(), font, good.font()];
        let error = Fonts::new(fonts).err().expect("a refusal");
        assert_eq!(error.index, 1);
        error.why
    };
    let bytes = |bytes: Vec<u8>| Font {
        data: Arc::new(bytes),
        index: 0,
    };
    assert_eq!(refuse(bytes(Vec::new())), FontFault::Unreadable);
    assert_eq!(refuse(bytes(b"no font".to_vec())), FontFault::Unreadable);
    assert_eq!(
        refuse(Font {
            index: 1,
            ..good.font()
        }),
        FontFault::Unreadable
    );
    let unnamed = Made::new("", ascii());
    assert_eq!(refuse(unnamed.font()), FontFault::Unnamed);
    let endless = Made {
        em: 0,
        ..good.clone()
    };
    assert_eq!(refuse(endless.font()), FontFault::Sizes);
    // Wherever a file ends, it is refused or it can be used.
    let whole = good.bytes();
    for len in (0..whole.len()).step_by(7) {
        if let Ok(mut fonts) = Fonts::new(vec![bytes(whole[..len].to_vec())]) {
            let choice = choice(&mut fonts, "a", "One", 400, false);
            let line = fonts.words("a");
            fonts.shape("a", 0..1, choice, &line.spans[0]);
        }
    }
}

/// A character without a font in the middle of a text: the other fonts are
/// neither read again nor held more often.
#[test]
fn no_font_is_loaded_for_a_text() {
    let all = [Made::new("One", ascii()), Made::new("Two", [('中', 1000)])];
    let list: Vec<_> = all.iter().map(Made::font).collect();
    let mut fonts = Fonts::new(list.clone()).unwrap();
    let held = |list: &[Font]| {
        list.iter()
            .map(|f| Arc::strong_count(&f.data))
            .collect::<Vec<_>>()
    };
    let before = held(&list);
    let line = fonts.words("a中\u{fffc}ж");
    assert_eq!(line.spans.len(), 1);
    for (at, c) in "a中".char_indices() {
        let text = c.to_string();
        let choice = choice(&mut fonts, &text, "One", 400, false);
        let glyphs = fonts.shape("a中", at..at + text.len(), choice, &line.spans[0]);
        assert_eq!(glyphs.len(), 1);
        assert_eq!(fonts.face_of(glyphs[0].font_id, FaceId(2)), choice.face);
    }
    assert_eq!(held(&list), before);
}

#[test]
fn sizes_are_those_of_the_font() {
    let mut fonts = made(&[Made::new("One", ascii()), Made::new("Two", [('中', 900)])]);
    let wanted = fonts.wanted(&Wanted {
        family: "One".into(),
        weight: 400,
        slanted: false,
    });
    assert_eq!(fonts.extent(wanted), (0.8, 0.2));
    assert_eq!(fonts.blank(wanted), 0.25);
    let glyph = fonts.host_glyph('中').unwrap();
    assert_eq!((glyph.width, glyph.ascent, glyph.descent), (0.9, 0.8, 0.2));
    assert_eq!(fonts.host_glyph('\u{10ffff}'), None);
    // A name is good until there are too many kinds of text.
    for weight in 1..=MOST_WANTED as u16 {
        fonts.wanted(&Wanted {
            family: "One".into(),
            weight,
            slanted: true,
        });
    }
    assert_eq!(fonts.wanted.len(), MOST_WANTED + 1);
    fonts.trim();
    assert_eq!(fonts.wanted.len(), 0);
}
