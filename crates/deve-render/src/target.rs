//! What a host may do with the target of a link or an image (ADR 0022 §5).

/// The class of a target. It is a property of the text alone: whether a relative
/// path stays inside of the repository is for the host to find out, on the
/// object that it opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TargetClass {
    /// `http:` or `https:`. Opened, or loaded, on an explicit gesture only.
    Web,
    /// `mailto:`. Handed to the mail handler on an explicit gesture only.
    Mail,
    /// A path from the directory of the document that holds the link.
    Relative,
    /// `#…`, or nothing: a place in the document that holds the link.
    Fragment,
    /// Anything else: another scheme, a `//host/…`, an absolute path. It is
    /// shown, and neither opened nor loaded.
    Inert,
}

impl TargetClass {
    /// The class of a target as Markdown gives it, with its escapes and entities
    /// replaced.
    ///
    /// In doubt it is [`Inert`](Self::Inert). So is what a program that opens
    /// addresses may read as another class: one with a control character, which
    /// browsers drop, and one that starts with `\`, which they read as `/`.
    #[must_use]
    pub fn of(target: &str) -> Self {
        let first = match target.bytes().next() {
            None | Some(b'#') => return Self::Fragment,
            Some(first) => first,
        };
        if matches!(first, b'/' | b'\\') || target.contains(char::is_control) {
            return Self::Inert;
        }
        // The scheme ends at a `:` before any `/`, `?` and `#` (RFC 3986 §4.2).
        // Without one, a `:` there makes no relative reference either.
        let end = target.find([':', '/', '\\', '?', '#']);
        let Some(scheme) = end.filter(|&end| target.as_bytes()[end] == b':') else {
            return Self::Relative;
        };
        let scheme = &target[..scheme];
        let is = |name: &str| scheme.eq_ignore_ascii_case(name);
        if is("http") || is("https") {
            Self::Web
        } else if is("mailto") {
            Self::Mail
        } else {
            Self::Inert
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_has_the_class_of_the_policy() {
        use TargetClass::{Fragment, Inert, Mail, Relative, Web};
        for (target, class) in [
            ("https://a.example/b", Web),
            ("HTTP://a.example", Web),
            ("mailto:a@b.example", Mail),
            ("a.md", Relative),
            ("../a b/c.md#d", Relative),
            ("./a:b.md", Relative),
            ("a?b:c", Relative),
            ("a#b:c", Relative),
            ("目录/a.md", Relative),
            ("", Fragment),
            ("#a:b", Fragment),
            ("//a.example/b", Inert),
            (r"\\server\share", Inert),
            (r"/\a.example", Inert),
            ("/etc/passwd", Inert),
            ("file:///etc/passwd", Inert),
            ("javascript:alert(1)", Inert),
            (" javascript:alert(1)", Inert),
            ("java\nscript:alert(1)", Inert),
            ("\u{1}https://a.example", Inert),
            ("a\t.md", Inert),
            ("data:text/html,a", Inert),
            (r"C:\a.md", Inert),
            ("httpsx:a", Inert),
            ("目:a", Inert),
        ] {
            assert_eq!(TargetClass::of(target), class, "{target:?}");
        }
    }
}
