//! The crate reads no file, clock, environment or network, starts no thread and
//! never scans the disk for fonts. The compiler does not say so, so the source
//! is read.

use std::path::Path;

/// Paths into the standard library, and one constructor of cosmic-text that
/// loads the fonts of the system.
const FORBIDDEN: [&str; 8] = [
    "std::fs",
    "std::net",
    "std::env",
    "std::time",
    "std::thread",
    "std::process",
    "FontSystem::new()",
    "load_system_fonts",
];

/// The forbidden names in `source`, outside comments.
fn found(source: &str) -> Vec<&'static str> {
    let code: String = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .flat_map(|l| [l, "\n"])
        .collect();
    let flat: String = code.split_whitespace().collect();
    FORBIDDEN
        .into_iter()
        .filter(|name| {
            let (path, item) = name.rsplit_once("::").unwrap_or(("", name));
            // `use std::{fs, …}` names the module without its full path.
            let grouped = path == "std"
                && flat
                    .split("usestd::{")
                    .skip(1)
                    .filter_map(|s| s.split_once(';'))
                    .any(|(list, _)| {
                        list.split([',', '{', '}'])
                            .any(|i| i.split("::").next() == Some(item))
                    });
            flat.contains(name) || grouped
        })
        .collect()
}

fn read(dir: &Path, out: &mut Vec<(String, Vec<&'static str>)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "tests") {
                read(&path, out);
            }
        } else {
            let source = std::fs::read_to_string(&path).unwrap();
            out.push((path.display().to_string(), found(&source)));
        }
    }
}

#[test]
fn the_source_names_nothing_ambient() {
    let mut files = Vec::new();
    read(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(files.len() > 5, "{files:?}");
    for (path, names) in files {
        assert!(names.is_empty(), "{path}: {names:?}");
    }
}

#[test]
fn the_scan_finds_what_it_should() {
    assert_eq!(found("let a = std::fs::read(p);"), ["std::fs"]);
    assert_eq!(
        found("use std::{cell::Cell, time::Instant};"),
        ["std::time"]
    );
    assert_eq!(
        found("use std::{\n    env,\n    fs,\n};"),
        ["std::fs", "std::env"]
    );
    assert_eq!(found("FontSystem::new()"), ["FontSystem::new()"]);
    assert!(found("// std::fs\nuse std::ops::Range;").is_empty());
}
