//! The argv of a host that this process starts, for the CLI and for `init`.

use deve_model::RepoId;
use std::ffi::OsString;
use std::{path::Path, process::Command};

/// A repository ID as argv text: 64 lowercase hexadecimal digits.
pub fn repo_to_hex(repo: RepoId) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for byte in repo.0 {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

/// Public arguments only. The CLI encodes its optional descriptor.
pub struct Host<'a> {
    /// Sibling executable or the CLI itself.
    pub program: &'a Path,
    /// Resolved store.
    pub store: &'a Path,
    /// Repository pin.
    pub repo: RepoId,
    /// Private device directory.
    pub device_dir: &'a Path,
    /// Override the account default.
    pub runtime_dir: Option<&'a Path>,
    /// Further public arguments.
    pub extra: &'a [OsString],
}

/// Build the command the launcher will detach.
pub fn host_command(config: Host<'_>) -> Command {
    let mut command = Command::new(config.program);
    command
        .args(["host", "--spawned", "--store"])
        .arg(config.store)
        .arg("--repo")
        .arg(repo_to_hex(config.repo))
        .arg("--device-dir")
        .arg(config.device_dir);
    if let Some(dir) = config.runtime_dir {
        command.arg("--runtime-dir").arg(dir);
    }
    command.args(config.extra);
    command
}
