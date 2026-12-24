//! Small questions that only comrak can answer: what an entity stands for, and
//! what a link target means. Its tables are private, so it parses a document of
//! one token. A second table here would be a second authority.

use std::collections::HashMap;

use comrak::{Arena, Options, nodes::NodeValue};

/// The longest entity of HTML5 has 33 bytes; numeric ones are shorter.
const LONGEST: usize = 40;
/// Different tokens to remember. A document uses a few of them.
const REMEMBERED: usize = 1024;

/// The entities met so far. A cache: it changes no result.
#[derive(Default)]
pub(crate) struct Entities(HashMap<String, Option<String>>);

impl Entities {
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
        if !self.0.contains_key(token) {
            if self.0.len() == REMEMBERED {
                self.0.clear();
            }
            let value = reparse_text(token).filter(|value| value != token);
            self.0.insert(token.to_owned(), value);
        }
        Some((token.len(), self.0.get(token)?.as_deref()?))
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

/// Reads the end of an inline link, from its `]` on: the target and the title.
pub(crate) fn reparse_link(tail: &str) -> Option<(String, String)> {
    let arena = Arena::new();
    let root = comrak::parse_document(&arena, &format!("[x{tail}"), &Options::default());
    let link = root.first_child()?.first_child()?;
    if link.next_sibling().is_some() {
        return None;
    }
    match &link.data().value {
        NodeValue::Link(link) => Some((link.url.clone(), link.title.clone())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_are_decoded_as_comrak_does() {
        let mut entities = Entities::default();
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
            assert_eq!(entities.decode(source), want, "{source:?}");
            assert_eq!(entities.decode(source), want, "{source:?}, remembered");
        }
    }

    #[test]
    fn a_link_target_is_read_again() {
        assert_eq!(reparse_link("](a$b 't')"), Some(("a$b".into(), "t".into())));
        assert_eq!(reparse_link("](a) b"), None);
    }
}
