//! The parent kills its own child at an observed step. It opens the same
//! directory only after reaping the child. This exercises process death,
//! not power loss (the model supplies the latter).
use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

const TEST: &str = "files::tests::process::real_kill_after_each_step";
const HOME: &str = "DEVE_CLIENT_TEST_PRIVATE";
const WAIT: Duration = Duration::from_secs(15);

fn child(path: PathBuf) {
    if std::env::var_os("DEVE_CLIENT_TEST_LOCK").is_some() {
        assert!(matches!(Files::open(path), Err(FileError::Locked)));
        return;
    }
    let files = Files::open(path).unwrap();
    let b = example();
    let (mut window, roots) = files.claim(b.repo, b.address).unwrap();
    let mut new = joined(roots);
    if std::env::var_os("DEVE_CLIENT_TEST_UPDATE").is_some() {
        window.save(&new).unwrap();
        new = text("c");
    }
    if std::env::var_os("DEVE_CLIENT_TEST_EMPTY").is_some() {
        new.entries.clear();
    }
    let cut: usize = std::env::var("DEVE_CLIENT_TEST_STEP")
        .unwrap()
        .parse()
        .unwrap();
    let successor = window.id;
    let mut n = 0;
    window
        .save_with(&new, |step| {
            n += 1;
            if n == cut {
                // Only the child knows the random name of its successor.
                let step = if step == Step::Remove(successor) {
                    Step::Remove([0; 16])
                } else {
                    step
                };
                println!("at-cut {step:?}");
                io::stdout().flush().unwrap();
                // The parent never sends. A closed pipe also ends an orphan.
                let mut byte = [0];
                let _ = io::Read::read_exact(&mut io::stdin(), &mut byte);
                panic!("child passed its cut");
            }
        })
        .unwrap();
    panic!("cut was not reached");
}

struct Owned(Child);

impl Drop for Owned {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn command(tmp: &Scratch) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", TEST, "--nocapture"])
        .env(HOME, &tmp.0);
    command
}

fn kill_after(mut command: Command, expected: Step) {
    let mut owned = Owned(
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    // Child::wait closes its stdin before reaping. Keep the pipe here
    // so the child cannot reach EOF in the interval after kill returns.
    let _until_reaped = owned.0.stdin.take().unwrap();
    let pipe = owned.0.stdout.take().unwrap();
    let (send, recv) = mpsc::sync_channel(1);
    let lines = std::thread::spawn(move || {
        for line in BufReader::new(pipe).lines().take(32) {
            if let Some((_, observed)) = line.unwrap().split_once("at-cut ") {
                send.send(observed.to_string()).unwrap();
                return;
            }
        }
    });
    assert_eq!(recv.recv_timeout(WAIT).unwrap(), format!("{expected:?}"));
    lines.join().unwrap();
    owned.0.kill().unwrap();
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(owned.0.wait().unwrap().signal(), Some(9));
}

#[test]
fn real_kill_after_each_step() {
    if let Some(path) = std::env::var_os(HOME) {
        return child(path.into());
    }
    let mut cuts = 0;
    for update in [false, true] {
        for empty in [false, true] {
            let predecessors = [[1; 16], [2; 16], [3; 16]];
            let mut steps = Vec::new();
            replace(
                [0; 16],
                if update { &[] } else { &predecessors },
                empty,
                |step| {
                    steps.push(step);
                    Ok(())
                },
            )
            .unwrap();
            for (n, step) in steps.into_iter().enumerate() {
                let tmp = Scratch::new();
                let files = Files::open(&tmp.0).unwrap();
                write(&files, 1, "a", &[]);
                write(&files, 2, "a", &[1, 9]);
                write(&files, 3, "b", &[]);
                drop(files);
                let mut cmd = command(&tmp);
                cmd.env("DEVE_CLIENT_TEST_STEP", (n + 1).to_string());
                if update {
                    cmd.env("DEVE_CLIENT_TEST_UPDATE", "yes");
                }
                if empty {
                    cmd.env("DEVE_CLIENT_TEST_EMPTY", "yes");
                }
                kill_after(cmd, step);
                let b = example();
                let files = Files::open(&tmp.0).unwrap();
                let observed = files.saved(b.repo, b.address).unwrap();
                assert!(observed.unreadable.is_empty());
                let after = words(&observed.texts);
                let published = n >= 3;
                if empty && (published || update) {
                    assert!(after.is_empty());
                } else if update && published {
                    assert_eq!(after, ["c"]);
                } else {
                    assert_eq!(after, ["a", "b"]);
                }
                let (mut next, roots) = files.claim(b.repo, b.address).unwrap();
                next.save(&joined(roots)).unwrap();
                assert_eq!(words(&files.saved(b.repo, b.address).unwrap().texts), after);
                assert!(
                    fs::read_dir(&tmp.0).unwrap().all(|entry| entry
                        .unwrap()
                        .path()
                        .extension()
                        .is_none_or(|e| e != "tmp"))
                );
                cuts += 1;
            }
        }
    }
    assert_eq!(cuts, 32);
    println!("process cuts {cuts}");
}

#[test]
fn a_second_process_cannot_claim_the_same_directory() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let mut cmd = command(&tmp);
    let status = cmd.env("DEVE_CLIENT_TEST_LOCK", "yes").output().unwrap();
    assert!(status.status.success(), "{status:?}");
    let stdout = String::from_utf8(status.stdout).unwrap();
    assert!(stdout.contains("1 passed"), "{stdout}");
    drop(files);
    assert!(Files::open(&tmp.0).is_ok());
}
