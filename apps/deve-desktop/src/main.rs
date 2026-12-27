//! Desktop entry point.
use std::process::ExitCode;

#[cfg(not(target_os = "macos"))]
fn main() -> ExitCode {
    eprintln!("No desktop yet on this platform.");
    ExitCode::FAILURE
}

#[cfg(target_os = "macos")]
fn main() -> ExitCode {
    use deve_desktop::{Application, Options, arguments};
    let Some((store, doc)) = arguments(std::env::args_os().skip(1)) else {
        eprintln!("Usage: deve-desktop --store <dir> --doc <id>");
        return ExitCode::from(2);
    };
    let run = || {
        let root =
            deve_local::state::default_root().map_err(|_| "Cannot find the state directory.")?;
        let program = std::env::current_exe()
            .map_err(|_| "Cannot locate the application.")?
            .with_file_name("deve");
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
