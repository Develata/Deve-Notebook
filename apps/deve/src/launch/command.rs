use crate::host;
use deve_model::RepoId;
use std::path::Path;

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
            let command = crate::session::host_command(Path::new("/bin/deve"), config);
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
