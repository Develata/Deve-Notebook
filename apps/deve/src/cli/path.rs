//! The two spellings of a ledger path, and a name's printed form (S2 §7). A path is found
//! wrong here, before a host is contacted.

use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

/// Why a text is no path.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum PathError {
    /// Both spellings start at the root.
    #[error("a path starts with /")]
    Relative,
    /// Two separators together, or one at the end.
    #[error("component {0} is empty")]
    Empty(usize),
    /// `.` or `..`, a `/` or a NUL once decoded, or more than 255 bytes.
    #[error("component {0} is no name")]
    Name(usize),
    /// A `%` without two hexadecimal digits.
    #[error("component {0} has a % without two hexadecimal digits")]
    Escape(usize),
    /// Its bytes, decoded or as they were given, are no UTF-8.
    #[error("component {0} is not UTF-8")]
    Utf8(usize),
}

/// An argument as text. A name is UTF-8, so other bytes are in no path.
pub fn text(argument: &OsStr) -> Result<&str, PathError> {
    argument.to_str().ok_or_else(|| {
        let mut components = argument.as_bytes().split(|&byte| byte == b'/').skip(1);
        let wrong = components.position(|component| std::str::from_utf8(component).is_err());
        wrong.map_or(PathError::Relative, PathError::Utf8)
    })
}

/// `--path`: each component is the name itself.
pub fn literal(text: &str) -> Result<Vec<String>, PathError> {
    components(text, |_, component| Ok(component.to_owned()))
}

/// `--path-encoded`: each component is decoded once.
pub fn encoded(text: &str) -> Result<Vec<String>, PathError> {
    components(text, |index, component| {
        let mut bytes = Vec::with_capacity(component.len());
        let mut rest = component.bytes();
        while let Some(byte) = rest.next() {
            bytes.push(match byte {
                b'%' => {
                    let mut digit = || (rest.next()? as char).to_digit(16);
                    let pair = digit().zip(digit());
                    let (high, low) = pair.ok_or(PathError::Escape(index))?;
                    (high << 4 | low) as u8
                }
                byte => byte,
            });
        }
        String::from_utf8(bytes).map_err(|_| PathError::Utf8(index))
    })
}

fn components(
    text: &str,
    name: impl Fn(usize, &str) -> Result<String, PathError>,
) -> Result<Vec<String>, PathError> {
    let rest = text.strip_prefix('/').ok_or(PathError::Relative)?;
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for (index, component) in rest.split('/').enumerate() {
        if component.is_empty() {
            return Err(PathError::Empty(index));
        }
        let name = name(index, component)?;
        // The host's own rule.
        deve_core::check_components([name.as_str()]).map_err(|_| PathError::Name(index))?;
        names.push(name);
    }
    Ok(names)
}

/// The `--path-encoded` form of a path with these names. It holds nothing that a terminal
/// or a shell would take for its own.
pub fn printed<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut text = String::new();
    for name in names {
        text.push('/');
        encode(&mut text, name.as_bytes(), "");
    }
    if text.is_empty() {
        text.push('/');
    }
    text
}

/// A path of the file system for programs: as it is, or in the same encoding where it is
/// not UTF-8.
pub fn of_file(path: &[u8]) -> String {
    std::str::from_utf8(path).map_or_else(
        |_| {
            let mut text = String::new();
            encode(&mut text, path, "/");
            text
        },
        str::to_owned,
    )
}

fn encode(text: &mut String, bytes: &[u8], plain: &str) {
    use std::fmt::Write;
    for &byte in bytes {
        if byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~')
            || plain.as_bytes().contains(&byte)
        {
            text.push(byte as char);
        } else {
            write!(text, "%{byte:02X}").expect("a string takes everything");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_spellings_of_a_name() {
        // (the literal path, the encoded one, the names)
        for (path, code, names) in [
            ("/", "/", &[][..]),
            ("/a/b", "/a/b", &["a", "b"]),
            ("/100%25", "/100%2525", &["100%25"]),
            ("/lit%2F", "/lit%252F", &["lit%2F"]),
            ("/x.", "/x.", &["x."]),
            ("/x ", "/x%20", &["x "]),
            ("/.git/.trash", "/.git/.trash", &[".git", ".trash"]),
            ("/a\\b", "/a%5Cb", &["a\\b"]),
            ("/a\nb", "/a%0Ab", &["a\nb"]),
            ("/a%0Ab", "/a%250Ab", &["a%0Ab"]),
            ("/\u{202e}é", "/%E2%80%AE%C3%A9", &["\u{202e}é"]),
        ] {
            assert_eq!(literal(path).unwrap(), names, "{path:?}");
            assert_eq!(encoded(code).unwrap(), names, "{code:?}");
            assert_eq!(printed(names.iter().copied()), code);
        }
        assert_eq!(encoded("/%c3%A9").unwrap(), ["é"], "either case is read");
        let long = "n".repeat(255);
        assert_eq!(literal(&format!("/{long}")).unwrap(), [long]);
    }

    #[test]
    fn every_scalar_comes_back() {
        for scalar in ('\u{1}'..=char::MAX).filter(|&scalar| scalar != '/') {
            let name = format!("x{scalar}");
            assert_eq!(encoded(&printed([name.as_str()])).unwrap(), [name]);
        }
    }

    #[test]
    fn refused_forms() {
        use PathError::*;
        let long = format!("/{}", "n".repeat(256));
        for (path, why) in [
            ("", Relative),
            ("a", Relative),
            ("//", Empty(0)),
            ("/a//b", Empty(1)),
            ("/a/", Empty(1)),
            ("/.", Name(0)),
            ("/a/..", Name(1)),
            ("/a\0", Name(0)),
            (&long, Name(0)),
        ] {
            assert_eq!(literal(path), Err(why), "{path:?}");
            assert_eq!(encoded(path), Err(why), "{path:?}");
        }
        for (path, why) in [
            ("/lit%2F", Name(0)),
            ("/%2e", Name(0)),
            ("/a/%2E.", Name(1)),
            ("/%00", Name(0)),
            ("/a%", Escape(0)),
            ("/a%2", Escape(0)),
            ("/a%+1", Escape(0)),
            ("/a%2g", Escape(0)),
            ("/a/%ff", Utf8(1)),
        ] {
            assert_eq!(encoded(path), Err(why), "{path:?}");
        }
    }
}
