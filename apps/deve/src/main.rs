//! Process-wide setup belongs to the executable, before parsing or threads.

#[cfg(unix)]
fn initialize() {
    // SAFETY: still single-threaded, before creating any files.
    #[allow(unsafe_code)]
    unsafe {
        libc::umask(0o077);
    }
    deve_app::host::log::install_panic_hook();
}

#[cfg(unix)]
fn close_inherited() -> std::io::Result<()> {
    use std::io;

    // Only at executable entry: no threads or owned files yet. Never
    // sweep the descriptor limit, which can be in the millions.
    #[cfg(target_os = "linux")]
    // SAFETY: close_range takes two unsigned bounds and flags, no pointers.
    #[allow(unsafe_code)]
    if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } == 0 {
        return Ok(());
    }

    // Darwin and older Linux kernels. Finish the snapshot before closing
    // anything, including the directory stream itself.
    let directory = if cfg!(target_os = "linux") {
        "/proc/self/fd"
    } else {
        "/dev/fd"
    };
    let mut inherited = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let name = entry?.file_name();
        let fd = name
            .to_str()
            .and_then(|s| s.parse::<i32>().ok())
            .ok_or(io::ErrorKind::InvalidData)?;
        if fd > 2 {
            inherited.push(fd);
        }
    }
    for fd in inherited {
        // SAFETY: only inherited descriptors remain. The snapshot can
        // include the now closed directory fd, which reports EBADF.
        #[allow(unsafe_code)]
        if unsafe { libc::close(fd) } == -1 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EBADF) {
                return Err(error);
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    // The flag can follow the paths. Descriptor arguments to other
    // commands (including --passphrase-fd and --card-fd) are theirs.
    let mut args = std::env::args_os();
    if args
        .nth(1)
        .is_some_and(|arg| arg == "host" || arg == "serve")
        && args.any(|arg| arg == "--spawned")
        && let Err(error) = close_inherited()
    {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "deve host: inherited descriptors: {error}"
        );
        return std::process::ExitCode::FAILURE;
    }
    initialize();
    deve_app::cli::run(deve_app::cli::Env::product()).into()
}

#[cfg(not(unix))]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "deve host requires Unix");
    std::process::ExitCode::FAILURE
}

#[cfg(all(test, unix))]
#[test]
fn entry_panic_aborts() {
    use std::os::unix::process::ExitStatusExt;
    if std::env::var_os("DEVE_ENTRY_TEST_CHILD").is_some() {
        initialize();
        panic!("entry panic must not unwind");
    }
    let dir = tempfile::tempdir().unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "entry_panic_aborts", "--nocapture"])
        .env("DEVE_ENTRY_TEST_CHILD", "1")
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert_eq!(child.status.signal(), Some(libc::SIGABRT));
    assert!(!String::from_utf8_lossy(&child.stderr).contains("entry panic"));
}
