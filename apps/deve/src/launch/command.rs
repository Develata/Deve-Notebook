use deve_local::launch::{Host, host_command};
use std::{ffi::OsStr, path::Path};

/// Even init sends the store and descriptor only after UID verification.
#[test]
fn host_argv_holds_only_public_values() {
    let cmd = host_command(Host {
        program: Path::new("/bin/deve"),
        device_dir: Path::new("/device"),
        runtime_dir: Some(Path::new("/runtime")),
    });
    assert_eq!(cmd.get_program(), "/bin/deve");
    assert!(
        cmd.get_args().eq([
            "host",
            "--spawned",
            "--device-dir",
            "/device",
            "--runtime-dir",
            "/runtime"
        ]
        .map(OsStr::new))
    );
}
