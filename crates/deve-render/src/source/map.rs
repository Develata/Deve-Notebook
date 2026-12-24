//! Between offsets in the source of a block and offsets in what it displays.
//!
//! The displayed text is what gets shaped: an object is one U+FFFC in it, a
//! break one newline.

use std::ops::Range;

use super::model::{Body, What};

/// What stands for an object in the displayed text.
pub(crate) const OBJECT: char = '\u{fffc}';

impl Body {
    /// The displayed text. `source` is the text of the block.
    pub fn displayed(&self, source: &str) -> String {
        let mut out = String::new();
        for (range, what) in self.spans() {
            match what {
                What::Math { .. } | What::Footnote { .. } => out.push(OBJECT),
                _ => self.display(source, range, what, &mut out),
            }
        }
        out
    }

    /// Bytes of the displayed text that a span gives.
    fn width(&self, range: &Range<usize>, what: What) -> usize {
        match what {
            What::Text => range.len(),
            What::Decoded(s) => self.get(s).len(),
            What::Nul => char::REPLACEMENT_CHARACTER.len_utf8(),
            What::Hidden | What::Comment => 0,
            What::Break(_) => 1,
            What::Math { .. } | What::Footnote { .. } => OBJECT.len_utf8(),
        }
    }

    /// Where source offset `at` lies in the displayed text. Never decreasing.
    /// Hidden syntax lies at the place where it is hidden, and the inside of
    /// something replaced at its start. O(spans).
    pub fn to_displayed(&self, at: usize) -> usize {
        let mut shown = 0;
        for (range, what) in self.spans() {
            if at < range.end {
                return match what {
                    What::Text => shown + (at - range.start),
                    _ => shown,
                };
            }
            shown += self.width(&range, what);
        }
        shown
    }

    /// The source offsets that lie at `shown` in the displayed text, from first
    /// to last: more than one where syntax is hidden. The first belongs with
    /// the character before, the last with the one after. Inside something
    /// replaced, its whole range: no caret stands there. O(spans).
    pub fn to_source(&self, shown: usize) -> Range<usize> {
        let mut before = 0;
        let mut found = (shown == 0).then_some(0..0);
        for (range, what) in self.spans() {
            let width = self.width(&range, what);
            if let Some(found) = &mut found {
                if width > 0 {
                    break;
                }
                found.end = range.end;
            } else if before + width == shown {
                found = Some(range.end..range.end);
            } else if before + width > shown {
                return match what {
                    What::Text => {
                        let at = range.start + (shown - before);
                        at..at
                    }
                    _ => range,
                };
            }
            before += width;
        }
        found.unwrap_or(self.len as usize..self.len as usize)
    }
}

#[cfg(test)]
mod tests {
    use crate::source::tests::document;

    #[test]
    fn hidden_syntax_lies_between_two_characters() {
        let document = document("a**b** &amp; $x$");
        let body = &document.blocks()[0].body;
        assert_eq!(body.displayed(document.text()), "ab & \u{fffc}");
        // Between `a` and `b` lie the two asterisks.
        assert_eq!(body.to_source(1), 1..3);
        assert_eq!(body.to_source(2), 4..6);
        // The entity counts as one character, and so does the formula.
        assert_eq!(body.to_source(3), 7..7);
        assert_eq!(body.to_source(4), 12..12);
        assert_eq!(body.to_displayed(9), 3);
        assert_eq!(body.to_source(6), 13..16);
        assert_eq!(body.to_source(8), 16..16);
    }
}
