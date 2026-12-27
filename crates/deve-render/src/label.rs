//! A line of text outside of a document: a name in a tree, a title, a button.

use std::sync::Arc;

use crate::{
    block::{baseline, length, tab},
    document::{self, DocumentError},
    fonts::{Book, Wanted},
    geometry::Length,
    resources::Resources,
    settings::Type,
    text::{self, Glyph, Run, Sheet, Style, Unit},
};

/// Stands for what does not fit.
const MORE: &str = "\u{2026}";

/// Stands for a line break. Like [`MORE`] it is in the built-in fonts, so it is
/// never a box. The two characters without a width keep it a grapheme of its own,
/// as the line break was. An emoji before it or a mark behind it would take it in.
const RETURN: &str = "\u{200b}\u{21a9}\u{200b}";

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
    /// - Blanks at the end are left away.
    /// - A line break is shown as `\u{21a9}`.
    ///
    /// All of the text is measured, so this takes O(n) for n bytes, also if little
    /// of it is shown.
    ///
    /// # Errors
    ///
    /// [`DocumentError::TooLong`], also if only the signs for the line breaks make
    /// it too long.
    pub fn new(
        text: &str,
        font: &Type,
        width: Length,
        res: &mut Resources,
    ) -> Result<Self, DocumentError> {
        let line = in_one_line(text, document::LONGEST).ok_or(DocumentError::TooLong)?;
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
        let shaped = shape(line.trim_end_matches(text::is_blank));
        let [natural, drawn] = shaped.place_in_one(width.get(), tab, || shape(MORE), &mut sheet);
        Ok(Self {
            book: Arc::clone(&res.fonts.book),
            glyphs: sheet.glyphs.into(),
            natural,
            width: drawn,
            baseline: length(above),
            height: font.line,
            is_cut: natural > width.get(),
        })
    }

    /// How wide it is if nothing is cut. Laid out again in this width, it has room.
    /// A long text can be wider than any [`Length`].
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

/// The text with a sign for each line break (those of UAX 14). `None` if that has
/// more than `most` bytes. It is counted before anything is allocated.
pub(crate) fn in_one_line(text: &str, most: usize) -> Option<String> {
    let is_end = |c| matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
    let lines = text.split("\r\n").flat_map(|part| part.split(is_end));
    let parts = lines.flat_map(|line| [RETURN, line]).skip(1);
    let bytes = document::length(parts.clone().map(str::len), most)?;
    let mut line = String::with_capacity(bytes);
    line.extend(parts);
    Some(line)
}
