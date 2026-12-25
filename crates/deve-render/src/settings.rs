//! What a host chooses for a view.

use std::sync::Arc;

use crate::geometry::{Length, Size};

/// Red, green, blue and opacity. Channels are straight, from 0 to 255.
pub type Color = [u8; 4];

/// Every paint of a view. None influences the size or position of anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// Behind the whole viewport.
    pub paper: Color,
    /// Ordinary text and formulas.
    pub text: Color,
    /// Syntax and addresses.
    pub faint: Color,
    /// Links in text and formulas.
    pub link: Color,
    /// Inline and block code.
    pub code: Color,
    /// Behind code and table headings.
    pub panel: Color,
    /// Rules, grid lines and bars of plain quotes.
    pub rule: Color,
    /// Errors in the source or its preview.
    pub error: Color,
    /// Task boxes and bullets.
    pub accent: Color,
    /// In the order of [`Settings::alerts`].
    pub alerts: [Color; 5],
    /// An external that has no size yet.
    pub placeholder: Color,
    /// The panel of a floating preview.
    pub floating: Color,
    /// Opacity of the last good preview when the current one failed.
    pub dimmed: u8,
}

/// How much of the source a view shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    /// The rendered text, with its line breaks as they are written.
    #[default]
    Live,
    /// All of the source.
    Source,
    /// The rendered text, with its paragraphs flowing.
    Preview,
}

/// The type of a kind of text.
#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    pub(crate) family: Arc<str>,
    pub(crate) size: f32,
    pub(crate) line: f32,
    pub(crate) weight: u16,
}

impl Type {
    /// A type of `size` in lines of the height `line`, both from 1 to 4,096.
    ///
    /// `family` is the name of a family among the host's fonts. If there is
    /// none, the first one of the list is used. `weight` is 400 for regular and
    /// 700 for bold, from 1 to 1,000.
    #[must_use]
    pub fn new(family: &str, size: f32, line: f32, weight: u16) -> Option<Self> {
        let fits = |n: f32| (1.0..=4096.0).contains(&n);
        (fits(size) && fits(line) && (1..=1000).contains(&weight)).then(|| Self {
            family: family.into(),
            size,
            line,
            weight,
        })
    }
}

/// Every size of a view. The crate has none of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Metrics {
    /// Text and the formulas in it.
    pub text: Type,
    /// Code, and what is shown as it is written.
    pub code: Type,
    /// The headings from level 1 to 6.
    pub headings: [Type; 6],
    /// In place of the blank lines between two blocks, in [`Mode::Preview`].
    pub gap: Length,
    /// Of a list item, a quote and a footnote.
    pub indent: Length,
    /// Around code, and at the left and right of each cell of a table. Above and
    /// below a cell is half of it.
    pub padding: Length,
    /// The least space between a formula and the upper and lower edge of its line.
    pub space: Length,
    /// Of an image or a diagram whose size is not known yet.
    pub placeholder: Size,
    /// The least space at the left and at the right.
    pub margin: Length,
    /// The widest text. In a wider viewport it stands in the middle.
    pub column: Length,
}

/// What of a table is shown as source if all selections in it are inside of cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableSource {
    /// These cells.
    #[default]
    Cell,
    /// The whole table.
    Whole,
}

/// What a host chooses for a view. A change applies with the next update.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// A scrolling column or fixed sheets.
    pub flow: crate::Flow,
    /// Every colour.
    pub palette: Palette,
    /// How much of the source is shown.
    pub mode: Mode,
    /// In [`Mode::Live`].
    pub table: TableSource,
    /// Every size.
    pub metrics: Metrics,
    /// Definitions that go before every formula, as TeX. If they have an error,
    /// none of them is used.
    pub macros: Arc<str>,
    /// The titles of alerts, in the user's language: note, tip, important,
    /// warning, caution.
    pub alerts: [Arc<str>; 5],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_has_a_size_and_a_line() {
        assert!(Type::new("a", 1.0, 1.0, 400).is_some());
        for (size, line, weight) in [
            (0.0, 20.0, 400),
            (16.0, 0.0, 400),
            (f32::NAN, 20.0, 400),
            (16.0, f32::INFINITY, 400),
            (16.0, 20.0, 0),
            (16.0, 20.0, 1001),
        ] {
            assert_eq!(Type::new("a", size, line, weight), None);
        }
    }
}
