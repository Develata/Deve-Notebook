//! What the CLI's own suites share: its command lines, what it says, and what it leaves.

use super::{DEADLINE, Fixture, Running, WAIT, deve, private};
use deve_local::state;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs::{self, File, Permissions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            fs::{MetadataExt, PermissionsExt},
            net::UnixListener,
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Command, Output},
    rc::Rc,
    sync::mpsc,
    thread,
    time::Instant,
};

/// `deve` with a clean environment, in the test's own directory.
pub fn bare(f: &Fixture, args: &[&str]) -> Command {
    let mut command = Command::new(deve());
    command.env_clear().current_dir(f.base.path()).args(args);
    command
}

pub fn root(f: &Fixture) -> PathBuf {
    f.base.path().canonicalize().unwrap().join("state")
}

/// Give the store at `store` a configuration with this pin.
pub fn configure(f: &Fixture, store: &Path, pin: &[u8]) -> PathBuf {
    let configuration = state::configuration(&root(f), &state::instance(store).unwrap());
    for directory in [&root(f), &root(f).join("repos"), &configuration] {
        if !directory.exists() {
            private(directory);
        }
    }
    let file = configuration.join("repo.pin");
    fs::write(&file, pin).unwrap();
    fs::set_permissions(file, Permissions::from_mode(0o600)).unwrap();
    configuration
}

pub fn output(command: Command) -> Output {
    Running::spawn(command).output(Instant::now() + DEADLINE)
}

/// The exit code and both streams.
pub fn said(command: Command) -> (i32, String, String) {
    let out = output(command);
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (
        out.status.code().unwrap(),
        text(out.stdout),
        text(out.stderr),
    )
}

/// A command in the places of `f`, which are its state root, its key and its sockets.
pub fn in_places(f: &Fixture, state_dir: &Path, words: &[&str], args: &[&str]) -> Command {
    let mut command = bare(f, words);
    command
        .arg("--state-dir")
        .arg(state_dir)
        .arg("--device-dir")
        .arg(&f.device)
        .arg("--runtime-dir")
        .arg(&f.run)
        .args(args);
    command
}

/// The same for the store of `f`, with its repository.
pub fn ask(f: &Fixture, words: &[&str], args: &[&str]) -> Command {
    let mut command = in_places(f, &root(f), words, args);
    command
        .arg("--store")
        .arg(&f.store)
        .arg("--repo")
        .arg(f.pin());
    command
}

/// What a refused command says to people, after its first line. That line names the code,
/// and nothing goes to standard output.
pub fn refused_as(command: Command, words: &str, code: &str) -> String {
    let (exit, out, err) = said(command);
    assert_eq!((exit, &out[..]), (1, ""), "{err}");
    let first = format!("deve {words}: {code}\n");
    err.strip_prefix(&first)
        .unwrap_or_else(|| panic!("{code}: {err}"))
        .to_owned()
}

/// What a command that is done says to people.
pub fn done(command: Command) -> String {
    let (exit, out, err) = said(command);
    assert_eq!((exit, &err[..]), (0, ""), "{out}");
    out
}

/// The result of a `--json` command that is done and reads nothing in pages.
pub fn result(mut command: Command) -> Value {
    command.arg("--json");
    let (exit, mut line) = last_line(command);
    assert_eq!(
        (exit, &line["outcome"]),
        (0, &Value::from("done")),
        "{line}"
    );
    line["result"].take()
}

/// The pages of a `--json` command that is done. Its last line has no result of its own.
pub fn listed(mut command: Command) -> Vec<Value> {
    command.arg("--json");
    let (exit, out, err) = said(command);
    assert_eq!((exit, &err[..]), (0, ""), "{out}");
    let mut lines: Vec<Value> = out
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let last = lines.pop().unwrap();
    assert_eq!(last["outcome"], "done");
    assert!(last.get("result").is_none(), "{last}");
    lines
        .into_iter()
        .map(|mut line| {
            assert_eq!(line.as_object().unwrap().len(), 1);
            line["page"].take()
        })
        .collect()
}

/// The one line of a `--json` command that failed, and the message in it apart: that is for
/// people.
pub fn failed_line(command: Command) -> (i32, Value, String) {
    let (exit, mut line) = last_line(command);
    let error = line["error"].as_object_mut().unwrap();
    let Some(Value::String(message)) = error.remove("message") else {
        panic!("{line}")
    };
    (exit, line, message)
}

/// The one line of a `--json` command that reads nothing in pages.
pub fn last_line(command: Command) -> (i32, Value) {
    let (exit, out, err) = said(command);
    assert_eq!(err, "", "nothing goes to standard error");
    assert_eq!(
        (out.lines().count(), out.ends_with('\n')),
        (1, true),
        "{out}"
    );
    (exit, serde_json::from_str(&out).unwrap())
}

/// Everything under `path`: mode, time of the last change, and bytes.
pub fn everything(path: &Path) -> BTreeMap<PathBuf, (u32, i64, i64, Vec<u8>)> {
    let mut found = BTreeMap::new();
    let mut left = vec![path.to_owned()];
    while let Some(path) = left.pop() {
        let meta = path.symlink_metadata().unwrap();
        let mut bytes = Vec::new();
        if meta.is_dir() {
            left.extend(
                fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        } else if meta.is_file() {
            bytes = fs::read(&path).unwrap();
        }
        found.insert(path, (meta.mode(), meta.mtime(), meta.mtime_nsec(), bytes));
    }
    found
}

/// A listener at the endpoint of `f`, to show that a command did not contact its host.
pub struct Untouched(UnixListener);

impl Untouched {
    pub fn new(f: &Fixture) -> Self {
        let listener = UnixListener::bind(f.socket()).unwrap();
        listener.set_nonblocking(true).unwrap();
        Self(listener)
    }

    pub fn check(&self) {
        let error = self.0.accept().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    }
}

/// The streams of a CLI that runs in the test's process.
#[derive(Clone, Default)]
pub struct Stream(pub Rc<RefCell<Vec<u8>>>);

impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Both ends of a new pseudo-terminal: the user's, and the program's.
pub fn terminal() -> (File, File) {
    let (mut user, mut program) = (-1, -1);
    // SAFETY: both descriptors are writable, and the other arguments may be null.
    #[allow(unsafe_code)]
    unsafe {
        use std::ptr::null_mut;
        let made = libc::openpty(&mut user, &mut program, null_mut(), null_mut(), null_mut());
        assert_eq!(made, 0, "{}", io::Error::last_os_error());
        // Else the host that a command starts has both for its whole life, and on Linux
        // the terminal does not end before it.
        for end in [user, program] {
            let marked = libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC);
            assert_eq!(marked, 0, "{}", io::Error::last_os_error());
        }
        (File::from_raw_fd(user), File::from_raw_fd(program))
    }
}

/// Give the child a session of its own, and with it `terminal` as its controlling one, or
/// none. The caller keeps the terminal open until the child has started.
pub fn at_terminal(command: &mut Command, terminal: Option<&File>) {
    let terminal = terminal.map(AsRawFd::as_raw_fd);
    // SAFETY: setsid and ioctl are async-signal-safe, and act on the child alone.
    #[allow(unsafe_code)]
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            match terminal {
                Some(fd) if libc::ioctl(fd, libc::TIOCSCTTY as _, 0) == -1 => {
                    Err(io::Error::last_os_error())
                }
                _ => Ok(()),
            }
        });
    }
}

/// Type `typed` once the program at this terminal asks, and give all that it showed after
/// its end. What the child writes is read meanwhile: on macOS its end waits until the
/// terminal is drained.
pub fn types(mut user: File, typed: &'static str) -> mpsc::Receiver<String> {
    let (send, shown) = mpsc::channel();
    thread::spawn(move || {
        let (mut bytes, mut all) = ([0; 256], Vec::new());
        let mut typed = Some(typed);
        while let Ok(count @ 1..) = user.read(&mut bytes) {
            all.extend_from_slice(&bytes[..count]);
            if all.ends_with(b"to go on: ")
                && let Some(typed) = typed.take()
            {
                user.write_all(typed.as_bytes()).unwrap();
            }
        }
        let _ = send.send(String::from_utf8_lossy(&all).into_owned());
    });
    shown
}

/// Run a command at a terminal where its user types this when asked. Gives what it says as
/// [`said`] does, and what the terminal showed.
pub fn asked(mut command: Command, typed: &'static str) -> ((i32, String, String), String) {
    let (user, program) = terminal();
    at_terminal(&mut command, Some(&program));
    let shown = types(user, typed);
    let said = said(command);
    // The end of the terminal ends the reader.
    drop(program);
    (said, shown.recv_timeout(WAIT).unwrap())
}
