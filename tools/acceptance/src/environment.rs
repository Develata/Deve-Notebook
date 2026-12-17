//! Discovery, execution and identity share one environment policy.
use std::{env, ffi::OsStr, path::Path, process::Command};

fn remove(name: &str) -> bool {
    matches!(
        name,
        "CARGO" | "CARGO_CRATE_NAME" | "CARGO_BIN_NAME" | "CARGO_PRIMARY_PACKAGE"
    ) || ["PROPTEST_", "CARGO_MANIFEST_", "CARGO_PKG_"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

pub fn proptest_set() -> bool {
    env::vars_os().any(|(k, _)| k.as_encoded_bytes().starts_with(b"PROPTEST_"))
}

pub fn command(root: &Path, program: impl AsRef<OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(root);
    for (key, _) in env::vars_os() {
        if remove(&key.to_string_lossy()) {
            cmd.env_remove(key);
        }
    }
    cmd
}

pub fn tracked(name: &str, literal: bool) -> bool {
    !remove(name)
        && !matches!(
            name,
            "CARGO_HOME" | "CARGO_TARGET_DIR" | "RUST_RECURSION_COUNT"
        )
        && !name.starts_with("RUSTUP_")
        && !name.starts_with("CARGO_TERM_")
        && (literal
            || name.starts_with("RUST")
            || name.starts_with("CARGO_")
            || name.starts_with("NEXTEST_"))
}

pub fn shell_override(name: &str) -> bool {
    matches!(
        name,
        "BASH_ENV" | "ENV" | "SHELLOPTS" | "BASHOPTS" | "LC_ALL"
    ) || name.starts_with("BASH_FUNC_")
}

pub fn bash(root: &Path) -> Command {
    let mut cmd = command(root, "bash");
    for (key, _) in env::vars_os() {
        if shell_override(&key.to_string_lossy()) {
            cmd.env_remove(key);
        }
    }
    cmd.env("LC_ALL", "C");
    cmd
}
