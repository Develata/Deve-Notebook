//! Desktop entry point.
use std::process::ExitCode;

#[cfg(not(target_os = "macos"))]
fn main() -> ExitCode {
    eprintln!("No desktop yet on this platform.");
    ExitCode::FAILURE
}

#[cfg(target_os = "macos")]
fn sibling(path: std::path::PathBuf) -> std::io::Result<std::path::PathBuf> {
    let host = path.canonicalize()?.with_file_name("deve");
    if host.is_symlink() {
        return Err(std::io::Error::other("Expected a sibling executable"));
    }
    Ok(host)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn a_link_uses_the_real_sibling() {
    let link = std::env::temp_dir().join(format!("desktop-link-{}", std::process::id()));
    let exe = std::env::current_exe().unwrap();
    std::os::unix::fs::symlink(&exe, &link).unwrap();
    let found = sibling(link.clone());
    std::fs::remove_file(link).unwrap();
    assert_eq!(
        found.unwrap(),
        exe.canonicalize().unwrap().with_file_name("deve")
    );
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn bundled_host_is_absolute() {
    let bundle = std::env::var_os("DEVE_BUNDLE_TEST");
    let exe = match &bundle {
        Some(dir) => std::path::Path::new(dir).join("deve-desktop"),
        None => std::env::current_exe().unwrap(),
    };
    let dir = exe.canonicalize().unwrap().parent().unwrap().to_owned();
    let program = sibling(exe).unwrap();
    assert!(program.is_absolute());
    assert_eq!(program, dir.join("deve"));
    if bundle.is_some() {
        assert!(program.is_file());
    }
}

#[cfg(target_os = "macos")]
fn main() -> ExitCode {
    use deve_desktop::{Application, Options, arguments};
    #[cfg(feature = "trace")]
    if !deve_desktop::guest() {
        return ExitCode::FAILURE;
    }
    let Some((store, doc)) = arguments(std::env::args_os().skip(1)) else {
        eprintln!("Usage: deve-desktop [--store <dir> [--doc <id>]]");
        return ExitCode::from(2);
    };
    let run = || {
        let root =
            deve_local::state::default_root().map_err(|_| "Cannot find the state directory.")?;
        let program = std::env::current_exe()
            .and_then(sibling)
            .map_err(|_| "Cannot locate the application.")?;
        let start = std::time::Instant::now();
        let app = Application::new(
            Options {
                root,
                program,
                runtime: None,
                store,
                doc,
            },
            true,
            move || start.elapsed().as_millis() as u64,
        )?;
        app.run();
        Ok::<_, &str>(())
    };
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
