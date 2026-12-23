//! Process-wide setup belongs to the executable, before parsing or threads.

#[cfg(unix)]
fn initialize() {
    // SAFETY: this is the first operation in the single-threaded entry.
    #[allow(unsafe_code)]
    unsafe {
        libc::umask(0o077);
    }
    deve_app::host::log::install_panic_hook();
}

#[cfg(unix)]
fn main() -> std::process::ExitCode {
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
