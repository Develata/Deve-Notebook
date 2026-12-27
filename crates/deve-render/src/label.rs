//! A line of text outside of a document: a name in a tree, a title, a button.

use std::sync::Arc;

use crate::{
    block::{baseline, length, tab},
    fonts::{Book, Wanted},
    geometry::Length,
    resources::Resources,
    settings::Type,
    text::{self, Glyph, Run, Sheet, Style, Unit},
};

/// Stands for what does not fit.
const MORE: &str = "\u{2026}";

/// Stands for a line break. Like [`MORE`] it is in the built-in fonts, so it is
/// never a box.
const RETURN: &str = "\u{21a9}";

/// One line of plain text in one type, laid out. [`crate::raster::label`] draws it.
///
/// It is set like the text of a document: the same faces, order of characters and
/// baseline. It holds no text and no colour. Drawing it lays nothing out, so a host
/// keeps the labels that it shows and draws them as often as it likes.
///
/// All lengths are in logical units.
#[derive(Clone)]
pub struct Label {
    /// The numbers of the faces are good for this one only.
    pub(crate) book: Arc<Book>,
    /// From the left end of the text and up from the baseline.
    pub(crate) glyphs: Box<[Glyph]>,
    natural: f32,
    width: f32,
    baseline: f32,
    height: f32,
    is_cut: bool,
}

impl Label {
    /// Lays out `text` in `width`.
    ///
    /// - What is wider is cut and ends with an ellipsis: at the right, or at the
    ///   left if the text begins with a right-to-left letter. If that has no room
    ///   either, nothing is drawn.
    /// - Blanks at the end take no width.
    /// - A line break is shown as `\u{21a9}`.
    ///
    /// All of the text is measured, so this takes O(n) for n bytes, also if little
    /// of it is shown.
    #[must_use]
    pub fn new(text: &str, font: &Type, width: Length, res: &mut Resources) -> Self {
        let fonts = &mut res.fonts;
        fonts.trim();
        let wanted = fonts.wanted(&Wanted {
            family: Arc::clone(&font.family),
            weight: font.weight,
            slanted: false,
        });
        let tab = tab(fonts, wanted, font);
        let (above, _) = baseline(fonts, wanted, font);
        let run = Run {
            start: 0,
            wanted,
            size: font.size,
            raise: 0.0,
            style: Style::default(),
        };
        let mut shape = |text: &str| {
            let unit = Unit {
                text,
                runs: &[run],
                objects: &[],
            };
            text::shape(fonts, &unit)
        };
        let mut sheet = Sheet::default();
        let shaped = shape(&in_one_line(text));
        let [natural, drawn] = shaped.place_in_one(width.get(), tab, || shape(MORE), &mut sheet);
        Self {
            book: Arc::clone(&res.fonts.book),
            glyphs: sheet.glyphs.into(),
            natural,
            width: drawn,
            baseline: length(above),
            height: font.line,
            is_cut: natural > width.get(),
        }
    }

    /// How wide it is if nothing is cut. Laid out again in this width, it has room.
    #[must_use]
    pub fn natural_width(&self) -> f32 {
        self.natural
    }

    /// How wide it is, never more than was asked. The ink of a letter can stand out a little, as in
    /// a document.
    #[must_use]
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Down from the upper edge of the line.
    #[must_use]
    pub fn baseline(&self) -> f32 {
        self.baseline
    }

    /// Of the line, as its [`Type`] says.
    #[must_use]
    pub fn height(&self) -> f32 {
        self.height
    }

    /// Whether something of the text is missing.
    #[must_use]
    pub fn is_cut(&self) -> bool {
        self.is_cut
    }
}

/// The text with a sign for each line break (those of UAX 14).
fn in_one_line(text: &str) -> String {
    let ends = |c| matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
    text.replace("\r\n", "\n").replace(ends, RETURN)
}
