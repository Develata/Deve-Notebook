//! The cases a run has finished, kept beside its output until that is written.
//!
//! The output holds a whole scenario or does not exist. A case that fails, or a
//! launcher that is killed, would lose the finished ones with it, so each case
//! goes to `<output>.cases.jsonl` when it ends, failed ones with their error.
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

pub(super) struct Journal {
    file: File,
    path: PathBuf,
    output: PathBuf,
    failures: Vec<String>,
}

/// Where a run that has not written `output` keeps its cases.
pub fn journal_path(output: &Path) -> PathBuf {
    let mut path = output.as_os_str().to_owned();
    path.push(".cases.jsonl");
    path.into()
}

impl Journal {
    /// `head` says which source, binary and command the lines belong to.
    /// The file of an earlier failed run is kept, and stops this one.
    pub fn create(output: &Path, head: &Value) -> Result<Self> {
        let path = journal_path(output);
        let file = File::create_new(&path).with_context(|| {
            let why = if path.exists() {
                "holds the cases of an unfinished run; move it away to start again"
            } else {
                "cannot be created"
            };
            format!("{} {why}", path.display())
        })?;
        let mut journal = Self {
            file,
            path,
            output: output.to_owned(),
            failures: Vec::new(),
        };
        journal.line(head)?;
        Ok(journal)
    }

    fn line(&mut self, value: &Value) -> Result<()> {
        // In one write: formatted into the file, a case is thousands of them.
        let line = format!("{value}\n");
        let written = self
            .file
            .write_all(line.as_bytes())
            .and_then(|()| self.file.sync_data());
        if written.is_err() {
            // A full disk must not lose what was just measured.
            eprint!("{line}");
        }
        written.with_context(|| format!("writing {}", self.path.display()))
    }

    /// Keeps a case's result and gives it back if the case passed. Findings
    /// (see `load::commands`) are measured, kept and still a failure.
    pub fn record(
        &mut self,
        case: &str,
        answer: Result<(Value, i32)>,
    ) -> Result<Option<(Value, i32)>> {
        let failure = match &answer {
            Ok((result, code)) => {
                let findings = result["findings"].as_array().map_or(0, Vec::len);
                let failure = (findings > 0).then(|| {
                    format!(
                        "{case}: {findings} findings, the first: {}",
                        result["findings"][0]
                    )
                });
                self.line(
                    &json!({"case":case, "exit_code":code, "failure":failure, "result":result}),
                )?;
                failure
            }
            Err(e) => {
                let failure = format!("{e:#}");
                self.line(&json!({"case":case, "failure":failure}))?;
                Some(failure)
            }
        };
        if let Some(failure) = failure {
            eprintln!("FAILED {failure}");
            self.failures.push(failure);
            return Ok(None);
        }
        Ok(answer.ok())
    }

    /// An error if a case failed. The finished ones stay in the file.
    pub fn check(&self) -> Result<()> {
        if self.failures.is_empty() {
            return Ok(());
        }
        bail!(
            "{} failed; no {}; every finished case is in {}\n{}",
            self.failures.len(),
            self.output.display(),
            self.path.display(),
            self.failures.join("\n")
        )
    }

    /// Writes the output whole, then drops the file: the output holds every case.
    pub fn publish(self, output: &Value) -> Result<()> {
        self.check()?;
        let mut part = self.output.clone().into_os_string();
        part.push(".part");
        let mut file = File::create(&part)?;
        file.write_all(&serde_json::to_vec_pretty(output)?)?;
        file.sync_all()?;
        std::fs::rename(&part, &self.output)?;
        std::fs::remove_file(&self.path)?;
        Ok(())
    }
}

#[test]
fn a_failed_case_keeps_the_finished_ones() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("p5-journal-{}", std::process::id()));
    let _remove = super::fixture::Directory(dir.clone());
    std::fs::create_dir(&dir)?;
    let output = dir.join("out.json");
    let head = json!({"source_sha":"x"});
    let lines = || -> Result<Vec<Value>> {
        std::fs::read_to_string(journal_path(&output))?
            .lines()
            .map(|l| Ok(serde_json::from_str(l)?))
            .collect()
    };

    let mut run = Journal::create(&output, &head)?;
    assert!(run.record("one", Ok((json!({"n":1}), 0)))?.is_some());
    // Written when the case ends, not when the run does.
    assert_eq!(lines()?[1]["result"]["n"], 1);
    assert!(run.record("two", Err(anyhow::anyhow!("broke")))?.is_none());
    let found = json!({"n":3, "findings":[{"code":"EmptyUndo"}]});
    assert!(run.record("three", Ok((found, 0)))?.is_none());
    assert!(
        run.record("four", Ok((json!({"findings":[]}), 0)))?
            .is_some()
    );
    let error = run.publish(&json!({})).unwrap_err().to_string();
    assert!(error.contains("2 failed") && error.contains("broke") && error.contains("EmptyUndo"));
    assert!(!output.exists());
    let kept = lines()?;
    assert_eq!((kept.len(), &kept[0]), (5, &head));
    assert_eq!(kept[2]["failure"], "broke");
    assert_eq!(kept[3]["result"]["n"], 3);

    // The next run does not write over them.
    let error = Journal::create(&output, &head).err().expect("refused");
    assert!(error.to_string().contains("move it away"));
    assert_eq!(lines()?, kept);
    std::fs::remove_file(journal_path(&output))?;

    let mut run = Journal::create(&output, &head)?;
    run.record("one", Ok((json!({}), 0)))?;
    run.publish(&json!({"whole":true}))?;
    assert!(output.exists() && !journal_path(&output).exists());
    Ok(())
}
