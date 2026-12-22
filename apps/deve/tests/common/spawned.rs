//! A `deve` whose detached hosts a test can end: the launcher starts a script
//! that writes its process ID down and then becomes the product binary.

use super::{deve, mode};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub struct Spawner {
    pub exe: PathBuf,
    pids: PathBuf,
}

impl Spawner {
    /// The script and its list live in `dir`, which the test owns.
    pub fn new(dir: &Path) -> Self {
        let exe = dir.join("deve-recorded");
        let pids = dir.join("deve-recorded.pids");
        let quoted = |path: &Path| {
            let text = path.to_str().expect("a test path in UTF-8");
            assert!(!text.contains('\''), "{text}");
            format!("'{text}'")
        };
        let script = format!(
            "#!/bin/sh\necho $$ >> {}\nexec {} \"$@\"\n",
            quoted(&pids),
            quoted(deve())
        );
        fs::write(&exe, script).unwrap();
        mode(&exe, 0o700);
        Self { exe, pids }
    }

    /// Every process started through the script.
    pub fn pids(&self) -> Vec<i32> {
        fs::read_to_string(&self.pids)
            .unwrap_or_default()
            .lines()
            .map(|line| line.parse().unwrap())
            .collect()
    }

    /// Kills every one of them and waits until none runs. It ends only this
    /// process's own children: a host that a child process started is left.
    pub fn end(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        for pid in self.pids() {
            // Nonzero: the launcher reaped it, or it is reaped now. Its ID is
            // then not this test's to signal.
            let gone = || {
                let mut status = 0;
                // SAFETY: status is writable; only this process's children answer.
                #[allow(unsafe_code)]
                let reaped = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
                reaped != 0
            };
            if gone() {
                continue;
            }
            // SAFETY: a running child of this process keeps its ID until reaped.
            #[allow(unsafe_code)]
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
            while !gone() {
                assert!(Instant::now() < deadline, "host {pid} did not die");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let _ = fs::remove_file(&self.pids);
    }
}

impl Drop for Spawner {
    fn drop(&mut self) {
        self.end();
    }
}
