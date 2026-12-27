//! File names are proposals. Only the file system can tell if one is free.
use std::fmt::Write;
use std::path::Path;

use deve_ledger::store::folder::Fingerprint;
use deve_model::{NodeId, NodeKind};
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::folder::Code;

pub(in crate::folder) struct Rules {
    matcher: Gitignore,
    pub(in crate::folder) source: Fingerprint,
    pub(in crate::folder) bad: Option<(Code, u64)>,
}

impl Rules {
    pub(in crate::folder) fn parse(bytes: &[u8]) -> Result<Self, ignore::Error> {
        // Decode each physical line separately. Neither an invalid
        // glob nor a broken scalar discards any later exclusions.
        let mut builder = GitignoreBuilder::new("");
        let mut bad = None;
        let source = Fingerprint::of(bytes);
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        for (i, raw) in bytes.split_inclusive(|&b| b == b'\n').enumerate() {
            let line = raw
                .strip_suffix(b"\r\n")
                .or_else(|| raw.strip_suffix(b"\n"))
                .unwrap_or(raw);
            let code = match std::str::from_utf8(line) {
                Ok(s) if builder.add_line(None, s).is_ok() => continue,
                Ok(_) => Code::FolderIo,
                Err(_) => Code::NotUtf8,
            };
            bad.get_or_insert((code, i as u64 + 1));
        }
        Ok(Self {
            matcher: builder.build()?,
            source,
            bad,
        })
    }

    /// Relative to the root of the folder. A negation cannot re-open a
    /// directory that a traversal would never have entered.
    pub(in crate::folder) fn ignored(&self, path: &Path, dir: bool) -> bool {
        path.ancestors()
            .take_while(|p| !p.as_os_str().is_empty())
            .any(|p| {
                p.file_name()
                    .is_none_or(|s| s.as_encoded_bytes().starts_with(b"."))
                    || self.matcher.matched(p, dir || p != path).is_ignore()
            })
    }
}

pub(in crate::folder) fn markdown(name: &str) -> bool {
    name.as_bytes()
        .last_chunk::<3>()
        .is_some_and(|tail| tail.eq_ignore_ascii_case(b".md"))
}

fn device(stem: &str) -> bool {
    let first = stem
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        first.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || first
        .strip_prefix("COM")
        .or_else(|| first.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn disallowed(ch: char) -> bool {
    ch.is_control() || r#"\/:*?"<>|"#.contains(ch)
}

/// The first choice and successive changed names. On a system that
/// rejects a Unicode spelling, retry with the ASCII fallback.
pub(in crate::folder) fn proposals(
    id: NodeId,
    kind: NodeKind,
    name: &str,
    ascii: bool,
) -> impl Iterator<Item = String> + '_ {
    const LIMIT: usize = 255;
    let doc = kind == NodeKind::Doc;
    let stem = if doc && markdown(name) {
        &name[..name.len() - 3]
    } else {
        name
    };
    let suffix = if doc { ".md" } else { "" };
    let mut plain = name.to_owned();
    if doc && !markdown(&plain) {
        plain.push_str(suffix);
    }
    let unsafe_char = |c: char| disallowed(c) || ascii && !c.is_ascii();
    let reserved = device(stem);
    let first = (!reserved
        && !name.ends_with(['.', ' '])
        && !name.contains(unsafe_char)
        && plain.len() <= LIMIT
        && !name.starts_with('.'))
    .then_some(plain);
    let end = if stem == name {
        stem.trim_end_matches(['.', ' ']).len()
    } else {
        stem.len()
    };
    let clean: String = stem
        .char_indices()
        .map(|(i, ch)| {
            if unsafe_char(ch) || i >= end || i == 0 && (reserved || ch == '.') {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let mut hex = String::with_capacity(64);
    for b in id.0 {
        write!(hex, "{b:02x}").unwrap();
    }
    first.into_iter().chain((8..=64).step_by(2).map(move |n| {
        let keep = clean.floor_char_boundary((LIMIT - n - 3 - suffix.len()).min(clean.len()));
        format!("{} ({}){suffix}", &clean[..keep], &hex[..n])
    }))
}
