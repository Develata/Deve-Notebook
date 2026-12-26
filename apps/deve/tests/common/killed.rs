//! The library's CLI in a process of its own, which stops for good at one of the steps
//! that it takes on its files, and is killed there. The product has no such steps.

use super::{DEADLINE, deve, until};
use deve_app::{cli, steps};
use std::{
    cell::Cell,
    env,
    ffi::OsString,
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command as Process,
    thread,
    time::{Duration, Instant},
};

const ARGS: &str = "DEVE_CLI_TEST_ARGS";
const STOP: &str = "DEVE_CLI_TEST_STOP";
const MARK: &str = "DEVE_CLI_TEST_MARK";
const EXIT: &str = "DEVE_CLI_TEST_EXIT";

/// The body of the test `cli_child`, which each suite with such a CLI has.
pub fn child() {
    let Ok(args) = env::var(ARGS) else { return };
    let stop = env::var(STOP).unwrap();
    let mark = PathBuf::from(env::var_os(MARK).unwrap());
    let taken = Cell::new(0_usize);
    steps::observe(move |step| {
        taken.set(taken.get() + 1);
        if step == stop || taken.get().to_string() == stop {
            fs::write(&mark, step).unwrap();
            // Only the kill ends this.
            thread::sleep(Duration::from_secs(600));
        }
    });
    let args: Vec<String> = serde_json::from_str(&args).unwrap();
    let exit = cli::run(cli::Env {
        args: args.into_iter().map(OsString::from).collect(),
        exe: Ok(deve().to_owned()),
        ..cli::Env::product()
    });
    fs::write(PathBuf::from(env::var_os(EXIT).unwrap()), exit.to_string()).unwrap();
}

/// Run a command to its step `stop`, a number or a name, and kill it there. Gives that step,
/// or the command's exit code if it ended before. Its standard output goes to `out`.
pub fn killed(line: &Process, stop: impl ToString, mark: &Path, out: &Path) -> Result<String, u8> {
    killed_with(line, stop, mark, out, |_| {})
}

/// The same, and `prepare` gives the process what is no argument.
pub fn killed_with(
    line: &Process,
    stop: impl ToString,
    mark: &Path,
    out: &Path,
    prepare: impl FnOnce(&mut Process),
) -> Result<String, u8> {
    let exit = mark.with_added_extension("exit");
    let args: Vec<_> = line.get_args().map(|arg| arg.to_str().unwrap()).collect();
    let mut child = Process::new(env::current_exe().unwrap());
    prepare(&mut child);
    let mut child = child
        .args(["--exact", "cli_child", "--nocapture"])
        .env(ARGS, serde_json::to_string(&args).unwrap())
        .env(STOP, stop.to_string())
        .env(MARK, mark)
        .env(EXIT, &exit)
        .stdout(File::create(out).unwrap())
        .spawn()
        .unwrap();
    let mut ended = None;
    until(Instant::now() + DEADLINE, || {
        ended = child.try_wait().unwrap();
        ended.is_some() || fs::read_to_string(mark).is_ok_and(|step| !step.is_empty())
    });
    if let Some(status) = ended {
        assert!(status.success());
        return Err(fs::read_to_string(exit).unwrap().parse().unwrap());
    }
    child.kill().unwrap();
    child.wait().unwrap();
    Ok(fs::read_to_string(mark).unwrap())
}
