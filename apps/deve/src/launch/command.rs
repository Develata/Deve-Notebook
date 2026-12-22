//! The argv of a host that this process starts, for the CLI and for `init`.

use crate::host;
use deve_model::RepoId;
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

/// The one place that builds the argv of a host this process starts. It reads
/// only the host's own `Config`, which holds paths, the repository pin and, for
/// `init` alone, the public descriptor (root *public* key and nonce): no seed,
/// passphrase, card or token ever reaches an argument (D5).
pub fn host_command(exe: &Path, config: &host::Config) -> Command {
    let mut command = Command::new(exe);
    command
        .args(["host", "--spawned", "--store"])
        .arg(&config.store)
        .arg("--repo")
        .arg(repo_to_hex(config.repo))
        .arg("--device-dir")
        .arg(&config.device_dir);
    if let Some(dir) = &config.runtime_dir {
        command.arg("--runtime-dir").arg(dir);
    }
    if let Some(descriptor) = &config.descriptor {
        command
            .arg("--descriptor")
            .arg(super::descriptor_to_hex(descriptor));
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_ledger::Descriptor;
    use deve_model::SignerKey;
    use std::{ffi::OsString, path::PathBuf};

    /// The whole argv of a host that `init` starts is pinned: paths, the pin,
    /// and a descriptor that is the root's public key then the nonce, nothing
    /// else. `Config` has no field for a seed, a passphrase or a card, so a
    /// secret cannot reach the builder; a new argument fails this equality.
    #[test]
    fn host_argv_holds_only_public_values() {
        let descriptor = Descriptor {
            root_key: SignerKey([0xab; 32]),
            nonce: [0xcd; 16],
        };
        let mut config = host::Config::new(
            PathBuf::from("/store"),
            RepoId([0x11; 32]),
            PathBuf::from("/device"),
        );
        config.runtime_dir = Some(PathBuf::from("/runtime"));
        let argv = |config: &host::Config| -> (OsString, Vec<OsString>) {
            let command = host_command(Path::new("/bin/deve"), config);
            (
                command.get_program().to_owned(),
                command.get_args().map(OsString::from).collect(),
            )
        };
        let text = |s: &str| OsString::from(s);
        let mut expected = vec![
            text("host"),
            text("--spawned"),
            text("--store"),
            text("/store"),
            text("--repo"),
            text(&"11".repeat(32)),
            text("--device-dir"),
            text("/device"),
            text("--runtime-dir"),
            text("/runtime"),
        ];
        // The branch `status` takes: no descriptor, so no such argument.
        let (program, args) = argv(&config);
        assert_eq!(program, "/bin/deve");
        assert_eq!(args, expected);
        // The branch `init` takes: the two public values and nothing more.
        config.descriptor = Some(descriptor);
        expected.extend([
            text("--descriptor"),
            text(&format!("{}{}", "ab".repeat(32), "cd".repeat(16))),
        ]);
        assert_eq!(argv(&config).1, expected);
    }
}
