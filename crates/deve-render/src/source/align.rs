//! Finds where the bytes of a comrak literal lie in the source.
//!
//! A literal over several lines has lost the prefixes of the lines: `> ` of
//! quotes, the indentation of items and of continuation lines. comrak gives the
//! position of the whole construct only. The prefixes are found again here, and
//! every byte is compared on the way, so a wrong guess is an error and not a
//! wrong mapping.

use std::ops::Range;

/// One stretch of source, in order. What lies between two pieces is a prefix.
#[derive(Debug, PartialEq)]
pub(crate) enum Piece {
    /// In the literal, byte for byte.
    Same(Range<usize>),
    /// A line ending.
    Newline(Range<usize>),
}

/// How a construct is spelled in the source.
#[derive(Clone, Copy)]
pub(crate) struct Spelling {
    /// What a line ending is in the literal: a newline, or a space in code.
    pub newline: u8,
    /// Inside a table cell, or in a paragraph that runs into a table: a
    /// backslash before `|` is dropped.
    pub cell: bool,
}

/// The end of the line that contains `at`, and the start of the next line, both
/// at most `end`. They are equal on the last line.
pub(crate) fn line_end(source: &str, at: usize, end: usize) -> (usize, usize) {
    let bytes = &source.as_bytes()[..end];
    let eol = (at..end)
        .find(|i| matches!(bytes[*i], b'\n' | b'\r'))
        .unwrap_or(end);
    let next = match bytes.get(eol) {
        None => end,
        Some(b'\r') if bytes.get(eol + 1) == Some(&b'\n') => eol + 2,
        Some(_) => eol + 1,
    };
    (eol, next)
}

/// Adds the pieces of `source[inner]` that make up `literal` to `out`.
/// `false` if they do not; `out` then holds a part.
///
/// A continuation line starts at a byte that is no blank, after nothing but
/// blanks and `>`. If several places qualify, the first one that agrees with
/// the literal to the end of the line is taken. O(length of `inner`), times the
/// number of `>` at the start of a line.
pub(crate) fn align(
    source: &str,
    inner: Range<usize>,
    literal: &str,
    how: Spelling,
    out: &mut Vec<Piece>,
) -> bool {
    let mut rest = literal.as_bytes();
    let (mut eol, mut next) = line_end(source, inner.start, inner.end);
    match run(source, inner.start..eol, rest, how.cell, out) {
        Some(n) => rest = &rest[n..],
        None => return false,
    }
    while eol < next {
        if rest.first() != Some(&how.newline) {
            return false;
        }
        rest = &rest[1..];
        out.push(Piece::Newline(eol..next));
        let line = next;
        (eol, next) = line_end(source, line, inner.end);
        let last = eol == next;
        let kept = out.len();
        let found = starts(source, line..eol).find_map(|start| {
            out.truncate(kept);
            let n = run(source, start..eol, rest, how.cell, out)?;
            let after = &rest[n..];
            let fits = if last {
                after.is_empty()
            } else {
                after.first() == Some(&how.newline)
            };
            fits.then_some(n)
        });
        match found {
            Some(n) => rest = &rest[n..],
            None => return false,
        }
    }
    rest.is_empty()
}

/// Where the content of a continuation line can start.
fn starts(source: &str, line: Range<usize>) -> impl Iterator<Item = usize> + '_ {
    let bytes = source.as_bytes();
    let end = line.end;
    let skip = move |from: usize| {
        (from..end)
            .find(|i| !matches!(bytes[*i], b' ' | b'\t'))
            .unwrap_or(end)
    };
    std::iter::successors(Some(skip(line.start)), move |at| {
        (*at < end && bytes[*at] == b'>').then(|| skip(*at + 1))
    })
}

/// Compares one line with the start of `rest`; how much of `rest` it is.
fn run(
    source: &str,
    line: Range<usize>,
    rest: &[u8],
    cell: bool,
    out: &mut Vec<Piece>,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut used = 0;
    let mut take = |range: Range<usize>| {
        if !rest[used..].starts_with(&bytes[range.clone()]) {
            return None;
        }
        used += range.len();
        if !range.is_empty() {
            out.push(Piece::Same(range));
        }
        Some(used)
    };
    let mut from = line.start;
    if cell {
        let mut at = line.start;
        while at + 1 < line.end {
            if bytes[at] == b'\\' && bytes[at + 1] == b'|' {
                take(from..at)?;
                from = at + 1;
            }
            // Backslashes count in pairs: the second one escapes nothing.
            at += 1 + usize::from(bytes[at] == b'\\');
        }
    }
    take(from..line.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: Spelling = Spelling {
        newline: b' ',
        cell: false,
    };
    const TEX: Spelling = Spelling {
        newline: b'\n',
        cell: false,
    };

    /// The pieces joined by `·`, with `/` for a line ending.
    fn pieces(source: &str, literal: &str, how: Spelling) -> Option<String> {
        let mut out = Vec::new();
        align(source, 0..source.len(), literal, how, &mut out).then(|| {
            let show = |p: &Piece| match p {
                Piece::Same(r) => source[r.clone()].to_owned(),
                Piece::Newline(_) => "/".to_owned(),
            };
            out.iter().map(show).collect::<Vec<_>>().join("·")
        })
    }

    #[test]
    fn prefixes_are_found() {
        let cell = Spelling { cell: true, ..CODE };
        for (source, literal, how, want) in [
            ("a", "a", TEX, "a"),
            ("a\n> b", "a\nb", TEX, "a·/·b"),
            ("a\r\n  > > b\r> c", "a b c", CODE, "a·/·b·/·c"),
            // The content itself starts with `>`.
            ("a\n    > b", "a\n> b", TEX, "a·/·> b"),
            ("a\n> ", "a\n", TEX, "a·/"),
            ("a\\|b", "a|b", cell, "a·|b"),
        ] {
            assert_eq!(
                pieces(source, literal, how).as_deref(),
                Some(want),
                "{source:?}"
            );
        }
    }

    #[test]
    fn a_literal_that_does_not_fit_is_refused() {
        for (source, literal) in [
            ("a", "b"),
            ("a\nb", "a b"),
            ("a\n> b", "a\n> c"),
            ("ab", "a"),
            ("a", "ab"),
            ("a\\|b", "a|b"),
        ] {
            assert_eq!(pieces(source, literal, TEX), None, "{source:?}");
        }
    }
}
