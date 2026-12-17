//! Command rows produce JSON evidence with bounded excerpts, independently of nextest.
use crate::{Result, check::External, environment, git, ledger::Source};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectionEvidence {
    selections: Vec<Vec<String>>,
    dependency_trees: Vec<String>,
}

impl SelectionEvidence {
    fn read(mut reader: impl BufRead) -> io::Result<Option<Self>> {
        fn peek_nonspace(reader: &mut impl BufRead) -> io::Result<Option<u8>> {
            loop {
                match reader.fill_buf()?.first().copied() {
                    Some(b' ' | b'\t'..=b'\r') => reader.consume(1),
                    byte => return Ok(byte),
                }
            }
        }

        // Serde also accepts positional arrays for structs. Require an object
        // before decoding directly into the struct so duplicate keys fail.
        if peek_nonspace(&mut reader)? != Some(b'{') {
            return Ok(None);
        }
        let evidence =
            match Self::deserialize(&mut serde_json::Deserializer::from_reader(&mut reader)) {
                Ok(value) => value,
                Err(e) if e.is_io() => return Err(e.into()),
                Err(_) => return Ok(None),
            };
        if evidence.selections.is_empty()
            || evidence.selections.len() != evidence.dependency_trees.len()
            || evidence
                .selections
                .iter()
                .any(|args| args.is_empty() || args.iter().any(String::is_empty))
            || evidence.dependency_trees.iter().any(String::is_empty)
            || peek_nonspace(&mut reader)?.is_some()
        {
            return Ok(None);
        }
        Ok(Some(evidence))
    }
}

struct Stream {
    sha: String,
    excerpt: String,
    complete: bool,
    evidence: Option<SelectionEvidence>,
}

struct Capture<R> {
    reader: R,
    head: usize,
    hash: Sha256,
    prefix: Vec<u8>,
    tail: Vec<u8>,
    count: u64,
}

impl<R: Read> Read for Capture<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let n = self.reader.read(buffer)?;
        self.hash.update(&buffer[..n]);
        self.count += n as u64;
        let take = n.min(self.head - self.prefix.len());
        self.prefix.extend_from_slice(&buffer[..take]);
        if self.head < LIMIT {
            self.tail.extend_from_slice(&buffer[take..n]);
            self.tail
                .drain(..self.tail.len().saturating_sub(LIMIT - self.head));
        }
        Ok(n)
    }
}

fn capture(reader: impl Read, head: usize, selections: bool) -> io::Result<Stream> {
    let mut stream = Capture {
        reader,
        head,
        hash: Sha256::new(),
        prefix: Vec::new(),
        tail: Vec::new(),
        count: 0,
    };
    let evidence = if selections {
        SelectionEvidence::read(BufReader::new(&mut stream))?
    } else {
        None
    };
    // A parse error can leave a pipe full. Always drain it for the child and digest.
    io::copy(&mut stream, &mut io::sink())?;
    let Capture {
        hash,
        mut prefix,
        tail,
        count,
        ..
    } = stream;
    if count > LIMIT as u64 && !tail.is_empty() {
        prefix.extend_from_slice(b"\n[... omitted ...]\n");
    }
    prefix.extend(tail);
    Ok(Stream {
        sha: format!("{:x}", hash.finalize()),
        excerpt: String::from_utf8_lossy(&prefix).into_owned(),
        complete: count <= LIMIT as u64 && std::str::from_utf8(&prefix).is_ok(),
        evidence,
    })
}

pub struct Run {
    pub spawned: bool,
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
            return Ok(Run {
                spawned: false,
                verdict: if e.kind() == io::ErrorKind::NotFound {
                    "BLOCKED"
                } else {
                    "NOT TESTED"
                },
                reason: format!("cannot spawn bash (no exit code): {e}"),
                code: None,
                stdout: capture(io::empty(), LIMIT, false)?,
                stderr: capture(io::empty(), LIMIT, false)?,
            });
        }
    };
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let stdout = thread::spawn(move || capture(out, LIMIT, selections));
    let stderr = thread::spawn(move || capture(err, LIMIT / 8, false));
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
            let missing = code == Some(127);
            (
                if missing { "BLOCKED" } else { "NOT TESTED" },
                format!("{s}: {}", stderr.excerpt),
            )
        }
    };
    Ok(Run {
        spawned: true,
        verdict,
        reason,
        code,
        stdout,
        stderr,
    })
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
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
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
        &self,
        root: &Path,
        target: &Path,
        row: &str,
        external: &External,
        source: &Source,
        fp: &str,
    ) -> Result<(PathBuf, String)> {
        let path = artifact_path(root, target, &external.artifact, source)?;
        let parent = path.parent().unwrap();
        let mut data = serde_json::json!({
            "row": row,
            "source_sha": source.commit, "dirty": source.dirty, "toolchain": source.toolchain,
            "os": source.os, "command": external.command, "exit_code": self.code, "verdict": self.verdict,
            "stdout_sha256": self.stdout.sha, "stderr_sha256": self.stderr.sha,
            "stdout_excerpt": self.stdout.excerpt, "stderr_excerpt": self.stderr.excerpt, "fingerprint": fp,
        });
        let mut missing = None;
        for field in &external.fields {
            let text = self.stdout.excerpt.trim();
            let value = match field.as_str() {
                "selections" => {
                    serde_json::json!(self.stdout.evidence.as_ref().map(|e| &e.selections))
                }
                "dependency_trees" => {
                    serde_json::json!(self.stdout.evidence.as_ref().map(|e| &e.dependency_trees))
                }
                "script_exit_code" | "dependency_tree" if !self.stdout.complete => {
                    serde_json::Value::Null
                }
                "script_exit_code" if text.bytes().all(|b| b.is_ascii_digit()) => {
                    serde_json::json!(text.parse::<u8>().ok())
                }
                "script_exit_code" => serde_json::Value::Null,
                "dependency_tree" if text.is_empty() => serde_json::Value::Null,
                "dependency_tree" => serde_json::json!(text),
                _ => continue,
            };
            if self.verdict == "RAN PASS" && value.is_null() {
                // Publish this blocked attempt before reporting the failed contract.
                data["verdict"] = "BLOCKED".into();
                missing.get_or_insert(field);
            }
            data[field] = value;
        }
        data["artifact_checksum"] = checksum(&data)?.into();
        let bytes = serde_json::to_vec_pretty(&data)?;
        let replace = path.try_exists()?;
        if replace && !owned(&path, row)? {
            return Err(format!(
                "refusing to overwrite non-artifact or other row: {}",
                path.display()
            )
            .into());
        }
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
        if let Some(field) = missing {
            if matches!(field.as_str(), "selections" | "dependency_trees") {
                return Err(
                    "missing or invalid selections and dependency_trees JSON on stdout".into(),
                );
            }
            return Err(format!("missing or incomplete {field} on stdout").into());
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
        let external = serde_json::from_value(serde_json::json!({
            "command": "bash slow.sh", "fields": [], "artifact": "unused"
        }))
        .unwrap();
        let result = run(&root, &external, Duration::from_millis(500)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(result.verdict, "NOT TESTED");
        assert!(result.reason.contains("timeout after"));
        assert!(result.reason.contains("before timeout"));
        assert_eq!(result.code, None);
    }
}
