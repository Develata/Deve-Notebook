//! Desktop application and main-thread test entry point.
#![deny(unsafe_code)]

#[cfg(target_os = "macos")]
mod connector;
#[cfg(target_os = "macos")]
mod layout;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::Application;

/// Read the same layout as startup without constructing a native window.
#[cfg(all(feature = "testkit", target_os = "macos"))]
pub fn restored_windows(dir: &std::path::Path) -> usize {
    layout::Layout::read(dir).windows.len()
}

use deve_model::NodeId;
use std::{ffi::OsString, path::PathBuf};

/// Locations supplied before starting the window system.
#[derive(Clone)]
pub struct Options {
    /// CLI state root.
    pub root: PathBuf,
    /// The sibling CLI, never resolved via PATH.
    pub program: PathBuf,
    /// None for the account's normal runtime directory.
    pub runtime: Option<PathBuf>,
    /// Store as supplied by the reader.
    pub store: PathBuf,
    /// Main branch document ID.
    pub doc: Option<NodeId>,
}

/// Parse a store and optional ID. Keep store paths as OS bytes.
pub fn arguments(args: impl IntoIterator<Item = OsString>) -> Option<(PathBuf, Option<NodeId>)> {
    let mut args = args.into_iter();
    let mut store = None;
    let mut doc = None;
    for _ in 0..2 {
        let Some(flag) = args.next() else { break };
        let value = args.next()?;
        if value.is_empty() || value.as_encoded_bytes().starts_with(b"--") {
            return None;
        }
        match flag.to_str()? {
            "--store" if store.is_none() => store = Some(PathBuf::from(value)),
            "--doc" if doc.is_none() => {
                let text = value.to_str()?;
                if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                let mut bytes = [0; 32];
                for (i, b) in bytes.iter_mut().enumerate() {
                    *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
                }
                let id = NodeId(bytes);
                if id.is_reserved() {
                    return None;
                }
                doc = Some(id);
            }
            _ => return None,
        }
    }
    if args.next().is_some() {
        return None;
    }
    if store.is_none() && doc.is_none() {
        return Some((PathBuf::new(), None));
    }
    Some((store?, doc))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_id_and_store() {
        let parse = |args: &[&str]| arguments(args.iter().map(OsString::from));
        assert_eq!(parse(&[]), Some((PathBuf::new(), None)));
        let id = "ab".repeat(32);
        assert_eq!(parse(&["--store", "notes"]), Some(("notes".into(), None)));
        assert_eq!(
            parse(&["--doc", &id, "--store", "notes"]),
            Some(("notes".into(), Some(NodeId([0xab; 32]))))
        );
        assert!(parse(&["--store", "a", "--doc", &("+1".repeat(32))]).is_none());
        for id in ["00".repeat(32), "ff".repeat(32)] {
            assert!(parse(&["--store", "notes", "--doc", &id]).is_none());
        }
        for args in [
            &["--store", "notes", "--doc", "name"][..],
            &["--store", "a", "--store", "b"],
            &["--doc", &id],
            &["--store", "notes", "--doc", &id, "--extra"],
        ] {
            assert!(parse(args).is_none());
        }
    }
}

#[cfg(feature = "trace")]
fn allowed(success: bool, out: &[u8]) -> bool {
    success && out == b"1\n"
}
/// Check the hypervisor flag before any AppKit initialization.
#[cfg(feature = "trace")]
pub fn guest() -> bool {
    std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "kern.hv_vmm_present"])
        .output()
        .is_ok_and(|o| allowed(o.status.success(), &o.stdout))
}
#[test]
#[cfg(feature = "trace")]
fn vm_only() {
    assert!(allowed(true, b"1\n"));
    assert!(!allowed(false, b"1\n"));
    for s in ["", "0\n", "11\n", " 1\n"] {
        assert!(!allowed(true, s.as_bytes()));
    }
}
