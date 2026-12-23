//! P7 part 1: a question on the controlling terminal, on a pseudo-terminal of the test's.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{Running, WAIT};
use deve_app::cli::prompt;
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    process::Command,
    sync::mpsc,
    thread,
    time::Instant,
};

const CHILD: &str = "deve-prompt-test";
const QUESTION: &str = "Merge onto \u{1b}[2Jan old version?";

/// The process that asks. It prints the answer on standard output.
#[test]
fn asker() {
    // Only as the child: the terminal of whoever runs the tests is not asked.
    if env::args_os().next().as_deref() != Some(CHILD.as_ref()) {
        return;
    }
    println!("answer: {:?}", prompt::confirmed(QUESTION).unwrap());
}

/// Run [asker] in a session of its own, with `terminal` as its controlling terminal. Its
/// standard input always says yes.
fn ask(terminal: Option<&File>) -> String {
    // In the pipe before the child starts: a child that does not read it may be gone first.
    let (input, mut yes) = io::pipe().unwrap();
    yes.write_all(b"yes\n").unwrap();
    let mut child = Command::new(env::current_exe().unwrap());
    child
        .arg0(CHILD)
        .args(["--exact", "asker", "--nocapture"])
        .stdin(input);
    let terminal = terminal.map(AsRawFd::as_raw_fd);
    // SAFETY: setsid and ioctl are async-signal-safe, and act on the child alone. The
    // parent keeps the descriptor open until the child has started.
    #[allow(unsafe_code)]
    unsafe {
        child.pre_exec(move || {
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
    let out = Running::spawn(child).output(Instant::now() + WAIT);
    assert!(out.status.success(), "{out:?}");
    let out = String::from_utf8(out.stdout).unwrap();
    let answer = out
        .split_once("answer: ")
        .unwrap_or_else(|| panic!("{out}"));
    answer.1.lines().next().unwrap().to_owned()
}

/// Both ends of a new pseudo-terminal: the user's, and the program's.
fn terminal() -> (File, File) {
    let (mut user, mut program) = (-1, -1);
    // SAFETY: both descriptors are writable, and the other arguments may be null.
    #[allow(unsafe_code)]
    unsafe {
        use std::ptr::null_mut;
        let made = libc::openpty(&mut user, &mut program, null_mut(), null_mut(), null_mut());
        assert_eq!(made, 0, "{}", io::Error::last_os_error());
        (File::from_raw_fd(user), File::from_raw_fd(program))
    }
}

#[test]
fn only_a_typed_yes_confirms() {
    for (typed, answer) in [
        ("yes\n", "Some(true)"),
        ("no\n", "Some(false)"),
        ("\n", "Some(false)"),
        ("y\n", "Some(false)"),
        ("yes please\n", "Some(false)"),
        // The end of input, typed on an empty line.
        ("\u{4}", "Some(false)"),
    ] {
        let (mut user, program) = terminal();
        // Typed too early.
        user.write_all(b"yes\n").unwrap();
        // What the child writes is read meanwhile: on macOS its end waits until the
        // terminal is drained.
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
            let _ = send.send(all);
        });
        assert_eq!(ask(Some(&program)), answer, "{typed:?}");
        drop(program);
        // The end of the terminal ends the reader.
        let all = shown.recv_timeout(WAIT).unwrap();
        let shown = String::from_utf8_lossy(&all);
        assert!(shown.contains("Merge onto \\u{1b}[2J"), "{shown:?}");
        assert!(!shown.contains('\u{1b}'), "{shown:?}");
    }
}

#[test]
fn without_a_terminal_nobody_answers() {
    assert_eq!(ask(None), "None");
}
