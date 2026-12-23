//! Command rows produce JSON evidence with bounded excerpts, independently of nextest.
use crate::{Result, check::External, environment, git, ledger::Source};
use serde::Deserialize;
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
    "stderr_excerpt",
    "dependency_tree",
    "selections",
    "dependency_trees",
    "script_exit_code",
    "fingerprint",
];
pub const TIMEOUT: Duration = Duration::from_secs(600);
const LIMIT: usize = 4096;
const JSON_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectionEvidence {
    selections: Vec<Vec<String>>,
    dependency_trees: Vec<String>,
}

impl SelectionEvidence {
    fn parse(bytes: &[u8]) -> Option<Self> {
        // A derived struct also accepts a positional array. Require the object
        // form and let serde_json check the entire stream, including whitespace.
        if !bytes.trim_ascii_start().starts_with(b"{") {
            return None;
        }
        let evidence: Self = serde_json::from_slice(bytes).ok()?;
        let invalid =
            |s: &String| s.contains('\0') || s.bytes().all(|b| matches!(b, b' ' | b'\t'..=b'\r'));
        if evidence.selections.is_empty()
            || evidence.selections.len() != evidence.dependency_trees.len()
            || evidence
                .selections
                .iter()
                .any(|args| args.is_empty() || args.iter().any(invalid))
            || evidence.dependency_trees.iter().any(invalid)
        {
            return None;
        }
        Some(evidence)
    }
}

struct Stream {
    sha: String,
    excerpt: String,
    count: u64,
    complete: bool,
    evidence: Option<SelectionEvidence>,
}

fn capture(mut reader: impl Read, head: usize, selections: bool) -> io::Result<Stream> {
    let mut hash = Sha256::new();
    let mut count = 0u64;
    let mut prefix = Vec::new();
    let mut tail = Vec::new();
    let mut buffer = [0; 8192];
    let keep = if selections { JSON_LIMIT } else { head };
    loop {
        let n = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hash.update(&buffer[..n]);
        count += n as u64;
        let take = n.min(keep - prefix.len());
        prefix.extend_from_slice(&buffer[..take]);
        if head < LIMIT {
            tail.extend_from_slice(&buffer[take..n]);
            tail.drain(..tail.len().saturating_sub(LIMIT - head));
        }
    }
    // Never decode an oversized stream, even if its prefix is valid JSON.
    let evidence = if selections && count <= JSON_LIMIT as u64 {
        SelectionEvidence::parse(&prefix)
    } else {
        None
    };
    prefix.truncate(head);
    if count > LIMIT as u64 && !tail.is_empty() {
        prefix.extend_from_slice(b"\n[... omitted ...]\n");
    }
    prefix.extend(tail);
    Ok(Stream {
        sha: format!("{:x}", hash.finalize()),
        excerpt: String::from_utf8_lossy(&prefix).into_owned(),
        count,
        complete: count <= LIMIT as u64 && std::str::from_utf8(&prefix).is_ok(),
        evidence,
    })
}

pub struct Run {
    pub spawned: bool,
    pub verdict: &'static str,
    pub reason: String,
    data: serde_json::Value,
}

impl Run {
    fn from_output(
        external: &External,
        spawned: bool,
        mut verdict: &'static str,
        mut reason: String,
        code: Option<i32>,
        stdout: Stream,
        stderr: Stream,
    ) -> Self {
        let mut data = serde_json::json!({
            "exit_code": code,
            "stdout_sha256": stdout.sha, "stderr_sha256": stderr.sha,
            "stdout_excerpt": stdout.excerpt, "stderr_excerpt": stderr.excerpt,
        });
        let text = stdout.excerpt.trim();
        for field in &external.fields {
            let value = match field.as_str() {
                "script_exit_code" | "dependency_tree" if !stdout.complete => {
                    serde_json::Value::Null
                }
                "script_exit_code" if text.bytes().all(|b| b.is_ascii_digit()) => {
                    serde_json::json!(text.parse::<u8>().ok())
                }
                "script_exit_code" => serde_json::Value::Null,
                "dependency_tree" if text.is_empty() => serde_json::Value::Null,
                "dependency_tree" => text.into(),
                _ => continue,
            };
            if code == Some(0) && value.is_null() {
                verdict = "BLOCKED";
                reason.push_str(&format!(", missing or incomplete {field} on stdout"));
            }
            data[field] = value;
        }
        if external.fields.iter().any(|f| f == "selections") {
            if let Some(evidence) = stdout.evidence {
                data["selections"] = evidence.selections.into();
                data["dependency_trees"] = evidence.dependency_trees.into();
            } else {
                data["selections"] = serde_json::Value::Null;
                data["dependency_trees"] = serde_json::Value::Null;
                if stdout.count > JSON_LIMIT as u64 {
                    verdict = "BLOCKED";
                    reason.push_str(&format!(
                        ", selections and dependency_trees stdout ({} bytes) exceeds 4 MiB ({JSON_LIMIT} bytes)",
                        stdout.count
                    ));
                } else if code == Some(0) {
                    verdict = "BLOCKED";
                    reason.push_str(
                        ", missing or invalid selections and dependency_trees JSON on stdout",
                    );
                }
            }
        }
        Self {
            spawned,
            verdict,
            reason,
            data,
        }
    }
}

fn terminate(child: &mut Child) {
    // Kill the pipeline too. A surviving child could hold a capture pipe open.
    // The group goes before the wait, while the leader still holds its ID.
    // Without `--`, procps 4.0.4 can read a group starting with 1 as -1.
    // kill(-1, SIGKILL) signals every process the caller may signal
    // except PID 1 and the caller itself.
    #[cfg(unix)]
    let _ = std::process::Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

pub fn run(root: &Path, external: &External, timeout: Duration) -> io::Result<Run> {
    let script = external.command.as_deref().unwrap();
    let selections = external.fields.iter().any(|field| field == "selections");
    let start = Instant::now();
    let mut cmd = environment::bash(root);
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
            return Ok(Run::from_output(
                external,
                false,
                if e.kind() == io::ErrorKind::NotFound {
                    "BLOCKED"
                } else {
                    "NOT TESTED"
                },
                format!("cannot spawn bash (no exit code): {e}"),
                None,
                capture(io::empty(), LIMIT, false)?,
                capture(io::empty(), LIMIT, false)?,
            ));
        }
    };
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    // Both keep their end: `cargo test` names the tests that failed, and why,
    // on stdout, after everything else.
    let head = if selections { LIMIT } else { LIMIT / 8 };
    let stdout = thread::spawn(move || capture(out, head, selections));
    let stderr = thread::spawn(move || capture(err, LIMIT / 8, false));
    let status = loop {
        // try_wait reaps an exited leader. Keep its PID reserved while
        // a pipe is open and a timeout could still signal the group.
        let poll = if stdout.is_finished() && stderr.is_finished() {
            child.try_wait()
        } else {
            Ok(None)
        };
        match poll {
            Ok(Some(status)) => break Some(status),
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
                "timeout after {timeout:?} (no exit code): {}{}",
                stderr.excerpt, stdout.excerpt
            ),
        ),
        Some(s) => {
            let missing = code == Some(127);
            (
                if missing { "BLOCKED" } else { "NOT TESTED" },
                format!(
                    "{s} after {:.3}s: {}{}",
                    start.elapsed().as_secs_f64(),
                    stderr.excerpt,
                    stdout.excerpt
                ),
            )
        }
    };
    Ok(Run::from_output(
        external, true, verdict, reason, code, stdout, stderr,
    ))
}

// Index object IDs catch staging even when worktree bytes don't change.
// Compare the full unstaged patch too: porcelain status alone can't see
// another edit to an already dirty file.
pub fn tracked_state(root: &Path) -> Result<[u8; 32]> {
    let index = git(root, &["ls-files", "--stage", "-z"])?;
    let diff = std::process::Command::new("git")
        .current_dir(root)
        .args([
            "diff",
            "--binary",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
        ])
        .output()?;
    if !diff.status.success() {
        return Err(format!("git diff: {}", String::from_utf8_lossy(&diff.stderr)).into());
    }
    Ok(Sha256::new()
        .chain_update(Sha256::digest(index))
        .chain_update(diff.stdout)
        .finalize()
        .into())
}

fn artifact_path(root: &Path, target: &Path, pattern: &str, source: &Source) -> Result<PathBuf> {
    let relative = pattern
        .strip_prefix("target/")
        .ok_or("missing target prefix")?
        .replace("{source_sha}", &source.commit)
        .replace("{os}", &source.os);
    fs::create_dir_all(target)?;
    let target = target.canonicalize()?;
    let path = target.join(relative);
    let parent = path.parent().ok_or("missing artifact parent")?;
    for dir in parent.ancestors().take_while(|dir| *dir != target) {
        if dir.is_symlink() {
            return Err(format!("redirected artifact path: {}", dir.display()).into());
        }
    }
    fs::create_dir_all(parent)?;
    if parent.canonicalize()? != parent || path.is_symlink() {
        return Err(format!("redirected artifact path: {}", path.display()).into());
    }
    if let Ok(local) = path.strip_prefix(root)
        && !git(
            root,
            &[
                "--literal-pathspecs",
                "ls-files",
                "--",
                local.to_str().ok_or("non-UTF8 artifact path")?,
            ],
        )?
        .is_empty()
    {
        return Err(format!("refusing to replace tracked artifact: {}", path.display()).into());
    }
    Ok(path)
}

fn checksum(value: &serde_json::Value) -> Result<String> {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, value)?;
    Ok(format!("{:x}", hash.finalize()))
}

// A failed run has no ledger record but still owns its intact artifact.
fn owned(path: &Path, row: &str) -> Result<bool> {
    if !path.is_file() || path.is_symlink() {
        return Ok(false);
    }
    let bytes = fs::read(path)?;
    let Ok(mut previous) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Ok(false);
    };
    if previous["row"] != row || serde_json::to_vec_pretty(&previous)? != bytes {
        return Ok(false);
    }
    let expected = previous
        .as_object_mut()
        .unwrap()
        .remove("artifact_checksum");
    Ok(expected == Some(checksum(&previous)?.into()))
}

impl Run {
    pub fn publish(
        &mut self,
        root: &Path,
        target: &Path,
        row: &str,
        external: &External,
        source: &Source,
        fp: &str,
    ) -> Result<(PathBuf, String)> {
        let path = artifact_path(root, target, &external.artifact, source)?;
        let parent = path.parent().unwrap();
        let replace = path.try_exists()?;
        if replace && !owned(&path, row)? {
            return Err(format!(
                "refusing to overwrite non-artifact or other row: {}",
                path.display()
            )
            .into());
        }
        // Reuse the captured arrays when a late ledger failure requires
        // republishing the same attempt with a blocked verdict.
        let data = &mut self.data;
        data.as_object_mut().unwrap().remove("artifact_checksum");
        data["row"] = row.into();
        data["source_sha"] = source.commit.as_str().into();
        data["dirty"] = source.dirty.into();
        data["toolchain"] = source.toolchain.as_str().into();
        data["os"] = source.os.as_str().into();
        data["command"] = external.command.as_deref().into();
        data["verdict"] = self.verdict.into();
        data["fingerprint"] = fp.into();
        data["artifact_checksum"] = checksum(data)?.into();
        let bytes = serde_json::to_vec_pretty(data)?;
        let temp = parent.join(format!(".acceptance-{}-{fp}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&temp)?;
        let write = file.write_all(&bytes).and_then(|()| file.sync_all());
        drop(file);
        let publish = write.and_then(|()| {
            if replace {
                fs::rename(&temp, &path)
            } else {
                // Create without clobbering a destination that appeared meanwhile.
                fs::hard_link(&temp, &path)
            }
        });
        if !replace || publish.is_err() {
            let _ = fs::remove_file(temp);
        }
        publish?;
        Ok((path, format!("{:x}", Sha256::digest(bytes))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn leader_stays_unreaped_while_a_pipe_is_open() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/workspace");
        // In a bash subshell, $$ still names the leader. Keep one pipe open
        // until the leader disappears or the timeout kills the group.
        for (excerpt, command) in [
            (
                "stdout_excerpt",
                r#"(echo watching; while kill -0 "$$"; do sleep 0.01; done; echo reaped) 2>/dev/null &"#,
            ),
            (
                "stderr_excerpt",
                r#"(echo watching >&2; while kill -0 "$$"; do sleep 0.01; done; echo reaped >&2) >/dev/null &"#,
            ),
        ] {
            let external = serde_json::from_value(serde_json::json!({
                "command": command, "fields": [], "artifact": "unused"
            }))
            .unwrap();
            let result = run(&root, &external, Duration::from_millis(500)).unwrap();
            assert_eq!(result.data[excerpt], "watching\n");
            assert_eq!(result.verdict, "NOT TESTED");
            assert!(result.reason.contains("timeout after"));
        }
    }

    #[test]
    fn a_failed_command_shows_the_end_of_its_output() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/workspace");
        let external = serde_json::from_value(serde_json::json!({
            "command": "echo first; printf '\u{e9}%.0s' {1..3000}; echo; echo the test failed; echo why >&2; exit 3",
            "fields": [], "artifact": "unused"
        }))
        .unwrap();
        let result = run(&root, &external, Duration::from_secs(30)).unwrap();
        assert_eq!(result.data["exit_code"], 3);
        assert!(result.reason.contains("why"), "{}", result.reason);
        assert!(
            result.reason.ends_with("the test failed\n"),
            "{}",
            result.reason
        );
        assert!(result.reason.contains("omitted"), "{}", result.reason);
    }

    #[test]
    fn command_timeout_catches_a_pipeline() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/workspace");
        let start = Instant::now();
        let external = serde_json::from_value(serde_json::json!({
            "command": "bash slow.sh", "fields": [], "artifact": "unused"
        }))
        .unwrap();
        let result = run(&root, &external, Duration::from_millis(500)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(result.verdict, "NOT TESTED");
        assert!(result.reason.contains("timeout after"));
        assert!(result.reason.contains("before timeout"));
        assert!(result.data["exit_code"].is_null());
    }
}
