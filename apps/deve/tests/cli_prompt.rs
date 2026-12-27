//! P7 part 1: a question on the controlling terminal, on a pseudo-terminal of the test's.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Running, WAIT,
    cli::{at_terminal, terminal, types},
};
use deve_app::cli::prompt;
use std::{
    env,
    fs::File,
    io::{self, Write},
    os::unix::process::CommandExt,
    process::Command,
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
    println!(
        "answer: {:?}",
        prompt::confirmed(&[QUESTION.to_owned()]).unwrap()
    );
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
    at_terminal(&mut child, terminal);
    let out = Running::spawn(child).output(Instant::now() + WAIT);
    assert!(out.status.success(), "{out:?}");
    let out = String::from_utf8(out.stdout).unwrap();
    let answer = out
        .split_once("answer: ")
        .unwrap_or_else(|| panic!("{out}"));
    answer.1.lines().next().unwrap().to_owned()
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
        let shown = types(user, typed);
        assert_eq!(ask(Some(&program)), answer, "{typed:?}");
        drop(program);
        // The end of the terminal ends the reader.
        let shown = shown.recv_timeout(WAIT).unwrap();
        assert!(shown.contains("Merge onto \\u{1b}[2J"), "{shown:?}");
        assert!(!shown.contains('\u{1b}'), "{shown:?}");
    }
}

#[test]
fn without_a_terminal_nobody_answers() {
    assert_eq!(ask(None), "None");
}
