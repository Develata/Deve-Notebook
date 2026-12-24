//! The tokens inside a paragraph that need no state: tags, addresses in angle
//! brackets, and the parts of a link target. By CommonMark 0.31.2 §6, with the
//! choices of comrak 1.4.0 (`src/scanners.re`, BSD-2-Clause) where the
//! specification leaves one.
//!
//! A [`Scan`] starts at a place in the content. Its methods return the length
//! of a token from there, or `None`. The time is linear in the bytes looked at.
//! These are counted, also if there is no token.

use std::ops::Range;

/// Blanks of CommonMark: space, tab and line endings.
pub(super) fn is_blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// The same with the vertical tab and the form feed, as tags and link targets
/// have it.
fn is_space(b: u8) -> bool {
    is_blank(b) || matches!(b, 0x0b | 0x0c)
}

/// How a construct ends that may miss its end.
#[derive(Debug, PartialEq)]
pub(super) enum End {
    At(usize),
    /// It is open, and nothing ends it. Nor does anything end a later one.
    Missing,
    /// This is none.
    None,
}

pub(super) struct Scan<'a> {
    s: &'a [u8],
    /// Bytes looked at so far.
    pub steps: usize,
}

impl<'a> Scan<'a> {
    pub fn new(s: &'a [u8]) -> Self {
        Self { s, steps: 0 }
    }

    /// How many bytes from `at` on are `of` a kind.
    fn run(&mut self, at: usize, of: impl Fn(u8) -> bool) -> usize {
        let s = &self.s[at..];
        let len = s.iter().position(|b| !of(*b)).unwrap_or(s.len());
        self.steps += len + 1;
        len
    }

    pub fn spaces(&mut self, at: usize) -> usize {
        self.run(at, is_space)
    }

    /// `scheme:address>`, after the `<`.
    pub fn uri(&mut self) -> Option<usize> {
        let scheme = self.run(0, |b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-')
        });
        if !self.s.first()?.is_ascii_alphabetic()
            || !(2..=32).contains(&scheme)
            || self.s.get(scheme) != Some(&b':')
        {
            return None;
        }
        let address = self.run(scheme, |b| !matches!(b, 1..=b' ' | b'<' | b'>'));
        let end = scheme + address;
        (self.s.get(end) == Some(&b'>')).then_some(end + 1)
    }

    /// `name@host>`, after the `<`.
    pub fn email(&mut self) -> Option<usize> {
        let name = self.run(0, |b| {
            b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b)
        });
        if name == 0 || self.s.get(name) != Some(&b'@') {
            return None;
        }
        let mut at = name + 1;
        loop {
            let label = self.run(at, |b| b.is_ascii_alphanumeric() || b == b'-');
            let bytes = &self.s[at..at + label];
            if !(1..=63).contains(&label) || bytes[0] == b'-' || bytes[label - 1] == b'-' {
                return None;
            }
            at += label;
            match self.s.get(at)? {
                b'.' => at += 1,
                b'>' => return Some(at + 1),
                _ => return None,
            }
        }
    }

    /// An open or a closing tag, after the `<`.
    ///
    /// A tag may hold a `<` in a quoted value only, so at most three scans go
    /// over one place: one in `"…"`, one in `'…'` and one outside of both.
    pub fn tag(&mut self) -> Option<usize> {
        let closing = self.s.first() == Some(&b'/');
        let mut at = usize::from(closing);
        if !self.s.get(at)?.is_ascii_alphabetic() {
            return None;
        }
        at += self.run(at, |b| b.is_ascii_alphanumeric() || b == b'-');
        if !closing {
            while let Some(end) = self.attribute(at) {
                at = end;
            }
        }
        at += self.spaces(at);
        if !closing && self.s.get(at) == Some(&b'/') {
            at += 1;
        }
        (self.s.get(at) == Some(&b'>')).then_some(at + 1)
    }

    /// Blanks, a name, and perhaps a value from `at` on: where they end.
    fn attribute(&mut self, at: usize) -> Option<usize> {
        let start = at + self.spaces(at);
        let first = *self.s.get(start)?;
        if start == at || !(first.is_ascii_alphabetic() || matches!(first, b'_' | b':')) {
            return None;
        }
        let name = self.run(start, |b| {
            b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'_' | b'-')
        });
        let name = start + name;
        let equals = name + self.spaces(name);
        if self.s.get(equals) != Some(&b'=') {
            return Some(name);
        }
        let value = equals + 1 + self.spaces(equals + 1);
        // Without a legal value the `=` stays, and the tag ends in nothing.
        Some(match self.s.get(value) {
            Some(quote @ (b'"' | b'\'')) => {
                let end = value + 1 + self.run(value + 1, |b| b != *quote);
                if end == self.s.len() { name } else { end + 1 }
            }
            _ => match self.run(value, |b| !is_space(b) && !b"\"'=<>`".contains(&b)) {
                0 => name,
                len => value + len,
            },
        })
    }

    /// A comment, after the `<!--`, which is not one of the two short forms.
    pub fn comment(&mut self) -> End {
        let mut at = 0;
        loop {
            at += self.run(at, |b| b != b'-');
            match (self.s.get(at + 1), self.s.get(at + 2)) {
                (Some(b'-'), Some(b'>')) => return End::At(at + 3),
                (Some(b'-'), Some(_)) => at += 3,
                (Some(next), _) if *next != b'-' => at += 2,
                _ => return End::Missing,
            }
        }
    }

    /// `CDATA[…]]>`, after the `<![`.
    pub fn cdata(&mut self) -> End {
        let name = self.s.get(..6);
        if !name.is_some_and(|s| s.eq_ignore_ascii_case(b"CDATA[")) {
            return End::None;
        }
        let mut at = 6;
        loop {
            at += self.run(at, |b| b != b']');
            match (self.s.get(at + 1), self.s.get(at + 2)) {
                (Some(b']'), Some(b'>')) => return End::At(at + 3),
                (Some(b']'), Some(_)) => at += 3,
                (Some(next), _) if *next != b']' => at += 2,
                _ => return End::Missing,
            }
        }
    }

    /// `NAME …>`, after the `<!`.
    pub fn declaration(&mut self) -> End {
        let name = self.run(0, |b| b.is_ascii_alphabetic());
        if name == 0 || !self.s.get(name).is_some_and(|b| is_space(*b)) {
            return End::None;
        }
        let end = self.run(0, |b| b != b'>');
        if end == self.s.len() {
            End::Missing
        } else {
            End::At(end + 1)
        }
    }

    /// `…?>`, after the `<?`.
    pub fn instruction(&mut self) -> End {
        let mut at = 0;
        loop {
            at += self.run(at, |b| b != b'?');
            match self.s.get(at + 1) {
                Some(b'>') => return End::At(at + 2),
                Some(_) => at += 2,
                None => return End::Missing,
            }
        }
    }

    /// The end of `\(` or `\[`: a backslash and `close`, where a backslash takes
    /// the next character with it.
    pub fn latex(&mut self, close: u8) -> End {
        let mut at = 0;
        loop {
            at += self.run(at, |b| b != b'\\');
            match self.s.get(at + 1) {
                Some(b) if *b == close => return End::At(at + 2),
                Some(_) => at += 2,
                None => return End::Missing,
            }
        }
    }

    /// Where a link leads to, from `from` on: the address, and the end. With
    /// `<`, the address is the inside.
    pub fn destination(&mut self, from: usize) -> Option<(Range<usize>, usize)> {
        let mut at = from;
        if self.s.get(at) == Some(&b'<') {
            at += 1;
            loop {
                self.steps += 1;
                match self.s.get(at)? {
                    b'>' => break,
                    b'\n' | b'<' => return None,
                    b'\\' => at += 2,
                    _ => at += 1,
                }
            }
            // It is followed by a `)` at least.
            return (at + 1 < self.s.len()).then_some((from + 1..at, at + 1));
        }
        let mut depth = 0;
        while let Some(b) = self.s.get(at) {
            self.steps += 1;
            match b {
                b'\\' if self.s.get(at + 1).is_some_and(u8::is_ascii_punctuation) => at += 1,
                b'(' if depth == 32 => return None,
                b'(' => depth += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                b if is_blank(*b) || (b.is_ascii_control() && *b != 0) => {
                    if at == from {
                        return None;
                    }
                    break;
                }
                _ => {}
            }
            at += 1;
        }
        (depth == 0).then_some((from..at, at))
    }

    /// A title with its quotes, from `from` on; 0 if there is none.
    ///
    /// A quote after a backslash ends the title only if no other one does.
    pub fn title(&mut self, from: usize) -> usize {
        let s = &self.s[from..];
        let (close, open) = match s.first() {
            Some(q @ (b'"' | b'\'')) => (*q, None),
            Some(b'(') => (b')', Some(b'(')),
            _ => return 0,
        };
        let mut found = 0;
        for (i, b) in s.iter().enumerate().skip(1) {
            self.steps += 1;
            let escaped = i > 1 && s[i - 1] == b'\\';
            if *b == close {
                found = i + 1;
            } else if Some(*b) != open {
                continue;
            }
            if !escaped {
                break;
            }
        }
        found
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// The bound of the reader is as true as this count.
    #[test]
    fn what_is_looked_at_is_counted() {
        type Look = fn(&mut Scan<'_>);
        let looks: [(&str, &str, Look); 11] = [
            ("aa:", "a", |s| assert_eq!(s.uri(), None)),
            ("", "a", |s| assert_eq!(s.email(), None)),
            ("a b=", "a", |s| assert_eq!(s.tag(), None)),
            ("a b='", "a", |s| assert_eq!(s.tag(), None)),
            ("a", " ", |s| assert_eq!(s.tag(), None)),
            ("", "a", |s| assert_eq!(s.comment(), End::Missing)),
            ("CDATA[", "a", |s| assert_eq!(s.cdata(), End::Missing)),
            ("A ", "a", |s| assert_eq!(s.declaration(), End::Missing)),
            ("", "a", |s| assert_eq!(s.instruction(), End::Missing)),
            ("<", "a", |s| assert_eq!(s.destination(0), None)),
            ("'", "a", |s| assert_eq!(s.title(0), 0)),
        ];
        for (start, unit, look) in looks {
            let text = start.to_owned() + &unit.repeat(1000);
            let mut scan = Scan::new(text.as_bytes());
            look(&mut scan);
            assert!(
                (1000..3100).contains(&scan.steps),
                "{start}: {}",
                scan.steps
            );
        }
    }

    #[test]
    fn a_missing_end_is_told_from_no_opening() {
        assert_eq!(Scan::new(b" a -->b").comment(), End::At(6));
        assert_eq!(Scan::new(b" a --").comment(), End::Missing);
        assert_eq!(Scan::new(b"CDATA[a]b]]>c").cdata(), End::At(12));
        assert_eq!(Scan::new(b"CDATA[a]]").cdata(), End::Missing);
        assert_eq!(Scan::new(b"CDAT[a]]>").cdata(), End::None);
        assert_eq!(Scan::new(b"X y>z").declaration(), End::At(4));
        assert_eq!(Scan::new(b"X y").declaration(), End::Missing);
        assert_eq!(Scan::new(b"X>").declaration(), End::None);
        assert_eq!(Scan::new(b"a ?>").instruction(), End::At(4));
        assert_eq!(Scan::new(b"a ?").instruction(), End::Missing);
    }

    #[test]
    fn targets() {
        for (s, want) in [
            ("a(b)c) x", Some((0..5, 5))),
            ("a b", Some((0..1, 1))),
            ("<a b>)", Some((1..4, 5))),
            ("<a<b>)", None),
            ("<a", None),
            (" a", None),
            ("a(b", None),
            (")", Some((0..0, 0))),
        ] {
            assert_eq!(Scan::new(s.as_bytes()).destination(0), want, "{s:?}");
        }
        let nested = |n: usize| "(".repeat(n) + &")".repeat(n) + ")";
        assert_eq!(
            Scan::new(nested(32).as_bytes()).destination(0),
            Some((0..64, 64))
        );
        assert_eq!(Scan::new(nested(33).as_bytes()).destination(0), None);
        for (s, want) in [
            ("\"a\" b", 3),
            ("\"\"", 2),
            ("'a\\'b' c", 6),
            ("(a(b)", 0),
            ("(a)", 3),
            ("\"a", 0),
            ("a", 0),
        ] {
            assert_eq!(Scan::new(s.as_bytes()).title(0), want, "{s:?}");
        }
    }
}
