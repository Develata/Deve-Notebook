//! Front matter (ADR 0022 §4).
//!
//! comrak's own option accepts blanks after the delimiters, prefers a later
//! closing line that ends in CRLF, and does not know a lone CR.

use super::lines::Lines;

/// The number of lines of the front matter, delimiters included; 0 without
/// one. The first line is exactly `---` after an optional BOM, and the
/// earliest following line that is exactly `---` or `...` closes it.
pub(crate) fn lines(text: &str, lines: &Lines) -> usize {
    let line = |i| &text[lines.content(i, text)];
    let first = line(0);
    if first.strip_prefix('\u{feff}').unwrap_or(first) != "---" {
        return 0;
    }
    (1..lines.count())
        .find(|i| matches!(line(*i), "---" | "..."))
        .map_or(0, |i| i + 1)
}
