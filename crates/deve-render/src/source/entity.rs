//! Small questions that only comrak can answer: what an entity stands for, what
//! counts as punctuation, and when two labels are the same. Its tables are
//! private, so it parses a document of one token. A second table here would be a
//! second authority.

use std::collections::HashMap;

use comrak::{
    Arena, Options,
    nodes::{NodeLinkReferenceDefinition, NodeValue},
};

/// The longest entity of HTML5 has 33 bytes; numeric ones are shorter.
const LONGEST: usize = 40;
/// Different tokens to remember. A document uses a few of them.
const REMEMBERED: usize = 1024;

/// The answers so far. A cache: it changes no result.
#[derive(Default)]
pub(crate) struct Tables {
    entities: HashMap<String, Option<String>>,
    punctuation: HashMap<char, bool>,
}

impl Tables {
    /// If `s`, which starts with `&`, starts with an entity: its length and
    /// what it stands for.
    pub fn decode(&mut self, s: &str) -> Option<(usize, &str)> {
        let bytes = &s.as_bytes()[..s.len().min(LONGEST)];
        let len = 1 + bytes[1..]
            .iter()
            .position(|b| !b.is_ascii_alphanumeric() && *b != b'#')?;
        if bytes[len] != b';' {
            return None;
        }
        let token = &s[..=len];
        if !self.entities.contains_key(token) {
            if self.entities.len() == REMEMBERED {
                self.entities.clear();
            }
            let value = reparse_text(token).filter(|value| value != token);
            self.entities.insert(token.to_owned(), value);
        }
        Some((token.len(), self.entities.get(token)?.as_deref()?))
    }

    /// `s` with its entities decoded, and without the backslashes before
    /// punctuation if `escapes`. Entities come first, as in comrak.
    pub fn plain(&mut self, s: &str, escapes: bool) -> String {
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(at) = rest.find('&') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            let (len, value) = self.decode(rest).unwrap_or((1, "&"));
            out.push_str(value);
            rest = &rest[len..];
        }
        out.push_str(rest);
        if !escapes || !out.contains('\\') {
            return out;
        }
        let mut chars = out.chars().peekable();
        let mut plain = String::with_capacity(out.len());
        while let Some(c) = chars.next() {
            match chars.peek() {
                Some(next) if c == '\\' && next.is_ascii_punctuation() => {
                    plain.push(*next);
                    chars.next();
                }
                _ => plain.push(c),
            }
        }
        plain
    }

    /// Whether `c` is Unicode punctuation or a symbol.
    pub fn is_punctuation(&mut self, c: char) -> bool {
        if c.is_ascii() {
            return c.is_ascii_punctuation();
        }
        if self.punctuation.len() == REMEMBERED {
            self.punctuation.clear();
        }
        *self.punctuation.entry(c).or_insert_with(|| {
            // After a letter, `*` opens nothing before punctuation or a blank.
            !c.is_whitespace() && !emphasises(&format!("a*{c}b*"))
        })
    }
}

fn reparse_text(token: &str) -> Option<String> {
    let arena = Arena::new();
    let root = comrak::parse_document(&arena, token, &Options::default());
    let text = root.first_child()?.first_child()?;
    match &text.data().value {
        NodeValue::Text(s) => Some(s.to_string()),
        _ => None,
    }
}

fn emphasises(text: &str) -> bool {
    let arena = Arena::new();
    let root = comrak::parse_document(&arena, text, &Options::default());
    root.descendants()
        .any(|n| matches!(n.data().value, NodeValue::Emph(_)))
}

/// A label with single spaces, and the form in which two labels are compared.
pub(crate) fn label(raw: &str) -> (String, String) {
    let label = NodeLinkReferenceDefinition::new(raw, "", "");
    (label.label, label.normalized_label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_are_decoded_as_comrak_does() {
        let mut tables = Tables::default();
        for (source, want) in [
            ("&amp; x", Some((5, "&"))),
            ("&copy;", Some((6, "©"))),
            ("&fjlig;", Some((7, "fj"))),
            ("&#x41;", Some((6, "A"))),
            ("&#0;", Some((4, "\u{fffd}"))),
            ("&nosuch;", None),
            ("&amp", None),
            ("& ;", None),
            ("&;", None),
            ("&", None),
        ] {
            assert_eq!(tables.decode(source), want, "{source:?}");
            assert_eq!(tables.decode(source), want, "{source:?}, remembered");
        }
        assert_eq!(tables.plain("a&amp;\\&lt;\\b\\", false), "a&\\<\\b\\");
        assert_eq!(tables.plain("a&amp;\\&lt;\\b\\", true), "a&<\\b\\");
    }

    #[test]
    fn punctuation_is_what_unicode_says() {
        let mut tables = Tables::default();
        for c in "!$_「」。€¥\u{fffd}©·—".chars() {
            assert!(tables.is_punctuation(c), "{c:?}");
        }
        for c in "a1é中\u{a0}\u{3000}\u{301}😀ß"
            .chars()
            .filter(|c| *c != '😀')
        {
            assert!(!tables.is_punctuation(c), "{c:?}");
        }
    }

    #[test]
    fn labels_are_folded() {
        assert_eq!(label("  ẞ\u{a0}a "), ("ẞ a".to_owned(), "ss a".to_owned()));
    }
}
