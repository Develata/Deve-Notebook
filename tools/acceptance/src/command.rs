//! Command rows produce bounded JSON evidence, independently of nextest.
use crate::{Result, environment, git, ledger::Source};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

pub const FIELDS: &[&str] = &[
    "source_sha",
    "dirty",
    "toolchain",
    "os",
    "command",
    "exit_code",
    "verdict",
    "stdout_sha256",
    "stderr_sha256",
    "stdout_excerpt",
    "fingerprint",
];
pub const TIMEOUT: Duration = Duration::from_secs(600);
const LIMIT: usize = 4096;

struct Stream {
    sha: String,
    excerpt: String,
}

fn capture(mut reader: impl Read) -> io::Result<Stream> {
    let mut hash = Sha256::new();
    let mut prefix = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        prefix.extend_from_slice(&buffer[..n.min(LIMIT - prefix.len())]);
    }
    Ok(Stream {
        sha: format!("{:x}", hash.finalize()),
        excerpt: String::from_utf8_lossy(&prefix).into_owned(),
    })
}

pub struct Run {
    pub verdict: &'static str,
    pub reason: String,
    code: Option<i32>,
    stdout: Stream,
    stderr: Stream,
}

fn terminate(child: &mut Child) {
    // Kill the pipeline too. A surviving child could hold a capture pipe open.
    #[cfg(unix)]
    let _ = std::process::Command::new("/bin/kill")
        .args(["-KILL", &format!("-{}", child.id())])
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

pub fn run(root: &Path, script: &str, timeout: Duration) -> io::Result<Run> {
    let start = Instant::now();
    let mut cmd = environment::command(root, "bash");
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = match cmd
        .args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            return Ok(Run {
                verdict: if e.kind() == io::ErrorKind::NotFound {
                    "BLOCKED"
                } else {
                    "NOT TESTED"
                },
                reason: format!("cannot spawn bash (no exit code): {e}"),
                code: None,
                stdout: capture(io::empty())?,
                stderr: capture(io::empty())?,
            });
        }
    };
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let stdout = thread::spawn(move || capture(out));
    let stderr = thread::spawn(move || capture(err));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) if stdout.is_finished() && stderr.is_finished() => break Some(status),
            Err(e) => {
                terminate(&mut child);
                return Err(e);
            }
            _ if start.elapsed() >= timeout => {
                terminate(&mut child);
                // A detached descendant may still own one of the pipes.
                // Never wait indefinitely for EOF or certify partial hashes.
                let grace = Instant::now();
                while !stdout.is_finished() || !stderr.is_finished() {
                    if grace.elapsed() >= Duration::from_secs(1) {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "timeout (no exit code), output pipes still open",
                        ));
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                break None;
            }
            _ => thread::sleep(Duration::from_millis(10)),
        }
    };
    let stdout = stdout
        .join()
        .map_err(|_| io::Error::other("stdout capture failed"))??;
    let stderr = stderr
        .join()
        .map_err(|_| io::Error::other("stderr capture failed"))??;
    let code = status.and_then(|s| s.code());
    let (verdict, reason) = match status {
        Some(s) if s.success() => (
            "RAN PASS",
            format!("(exit 0, {:.3}s)", start.elapsed().as_secs_f64()),
        ),
        None => (
            "NOT TESTED",
            format!(
                "timeout after {timeout:?} (no exit code): {}",
                stderr.excerpt
            ),
        ),
        Some(s) => {
            let missing = code == Some(127) && !stderr.excerpt.is_empty()
                || stderr.excerpt.lines().any(|line| {
                    line.contains(": command not found")
                        || line.contains(": No such file or directory") && line.starts_with("bash:")
                });
            (
                if missing { "BLOCKED" } else { "NOT TESTED" },
                format!("{s}: {}", stderr.excerpt),
            )
        }
    };
    Ok(Run {
        verdict,
        reason,
        code,
        stdout,
        stderr,
    })
}

impl Run {
    pub fn publish(
        &self,
        root: &Path,
        pattern: &str,
        source: &Source,
        script: &str,
        fp: &str,
    ) -> Result<(PathBuf, String)> {
        let relative = pattern
            .replace("{source_sha}", &source.commit)
            .replace("{os}", &source.os);
        let path = root.join(&relative);
        let parent = path.parent().ok_or("missing artifact parent")?;
        if !git(root, &["--literal-pathspecs", "ls-files", "--", &relative])?.is_empty() {
            return Err(format!("refusing to replace tracked artifact: {relative}").into());
        }
        // Refuse redirection before creating any directories or replacing a file.
        for dir in parent.ancestors().take_while(|dir| *dir != root) {
            if dir.is_symlink() {
                return Err(format!("redirected artifact path: {}", dir.display()).into());
            }
        }
        fs::create_dir_all(parent)?;
        if parent.canonicalize()? != parent || path.is_symlink() {
            return Err(format!("redirected artifact path: {}", path.display()).into());
        }
        let bytes = serde_json::to_vec_pretty(&serde_json::json!({
            "source_sha": source.commit, "dirty": source.dirty, "toolchain": source.toolchain,
            "os": source.os, "command": script, "exit_code": self.code, "verdict": self.verdict,
            "stdout_sha256": self.stdout.sha, "stderr_sha256": self.stderr.sha,
            "stdout_excerpt": self.stdout.excerpt, "fingerprint": fp,
        }))?;
        let temp = parent.join(format!(".acceptance-{}-{fp}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&temp)?;
        let write = file.write_all(&bytes).and_then(|()| file.sync_all());
        drop(file);
        if let Err(error) = write.and_then(|()| fs::rename(&temp, &path)) {
            let _ = fs::remove_file(temp);
            return Err(error.into());
        }
        Ok((path, format!("{:x}", Sha256::digest(bytes))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_timeout_catches_a_pipeline() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/workspace");
        let start = Instant::now();
        let result = run(&root, "bash slow.sh", Duration::from_millis(500)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(result.verdict, "NOT TESTED");
        assert!(result.reason.contains("timeout after"));
        assert!(result.reason.contains("before timeout"));
        assert_eq!(result.code, None);
    }
}
