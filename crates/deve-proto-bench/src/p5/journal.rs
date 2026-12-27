//! The cases a run has finished, kept beside its output until that is written.
//!
//! The output holds a whole scenario or does not exist. A case that fails, or a
//! launcher that is killed, would lose the finished ones with it, so each case
//! goes to `<output>.cases.jsonl` when it ends, failed ones with their error.
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    fs::{self, File, Metadata},
    io::Write,
    path::{Path, PathBuf},
};

pub(super) struct Journal {
    file: File,
    path: PathBuf,
    output: PathBuf,
    part: PathBuf,
    previous: Option<Metadata>,
    failures: Vec<String>,
}

/// Where a run that has not written `output` keeps its cases.
pub fn journal_path(output: &Path) -> PathBuf {
    let mut path = output.as_os_str().to_owned();
    path.push(".cases.jsonl");
    path.into()
}

// No result can be another run's staging file or journal. Check the
// component even when absent. Long s, for example, can alias ASCII s.
fn check_output_name(output: &Path) -> Result<()> {
    let name = output.file_name().context("missing output name")?;
    let folded = name.to_string_lossy().to_uppercase();
    if folded.ends_with(".PART") || folded.ends_with(".CASES.JSONL") {
        bail!("{} is reserved for P5 publication", output.display());
    }
    Ok(())
}

// A trial alone may reuse a single-link regular file it checked before the run.
// Compare the identity and change time, without reading a possibly large file.
fn check_name(path: &Path, previous: Option<&Metadata>) -> Result<()> {
    #[cfg(unix)]
    let stamp = |m: &Metadata| {
        use std::os::unix::fs::MetadataExt;
        (
            m.dev(),
            m.ino(),
            m.len(),
            m.ctime(),
            m.ctime_nsec(),
            m.nlink(),
        )
    };
    match (path.symlink_metadata(), previous) {
        (Err(e), None) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        (Err(e), _) => Err(e).with_context(|| format!("checking {}", path.display())),
        #[cfg(unix)]
        (Ok(now), Some(old)) if now.is_file() && stamp(&now) == stamp(old) => Ok(()),
        _ => bail!("{} already exists or changed", path.display()),
    }
}

impl Journal {
    /// `head` says which source, binary and command the lines belong to.
    /// The file of an earlier failed run is kept, and stops this one.
    pub fn create(output: &Path, head: &Value, previous: Option<Metadata>) -> Result<Self> {
        check_output_name(output)?;
        if previous.is_some() {
            // A filesystem may resolve more aliases than string folding does.
            check_output_name(&output.canonicalize()?)?;
        }
        let path = journal_path(output);
        let file = File::create_new(&path).with_context(|| {
            let why = if path.exists() {
                "holds the cases of an unfinished run; move it away to start again"
            } else {
                "cannot be created"
            };
            format!("{} {why}", path.display())
        })?;
        // A container publisher claims .part and then checks for this journal.
        // Look in order: if its claim is already gone, its output must be seen.
        let mut part = output.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        if let Err(error) =
            check_name(&part, None).and_then(|()| check_name(output, previous.as_ref()))
        {
            if let Err(cleanup) = fs::remove_file(&path) {
                return Err(error.context(format!(
                    "could not remove empty journal {}: {cleanup}",
                    path.display()
                )));
            }
            return Err(error);
        }
        let mut journal = Self {
            part,
            previous,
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
        let _file = self.stage(output)?;
        self.install()
    }

    fn stage(&self, output: &Value) -> Result<File> {
        self.check()?;
        let mut file = File::create_new(&self.part)
            .with_context(|| format!("creating {}", self.part.display()))?;
        file.write_all(&serde_json::to_vec_pretty(output)?)?;
        file.sync_all()?;
        Ok(file)
    }

    fn install(self) -> Result<()> {
        if let Some(old) = &self.previous {
            // Cooperating publishers cannot change this name under both claims.
            check_name(&self.output, Some(old))?;
            fs::rename(&self.part, &self.output)?;
        } else {
            // The link installs the complete file or fails if a name got there first.
            fs::hard_link(&self.part, &self.output)
                .with_context(|| format!("publishing {}", self.output.display()))?;
            fs::remove_file(&self.part)?;
        }
        crate::spike2::harness::sync_parent(&self.output)?;
        fs::remove_file(&self.path)?;
        Ok(())
    }
}

#[test]
fn a_failed_case_keeps_the_finished_ones() -> Result<()> {
    let scratch = crate::test_dir::TestDir::create("journal")?;
    let output = scratch.path().join("out.json");
    let head = json!({"source_sha":"x"});
    let lines = || -> Result<Vec<Value>> {
        std::fs::read_to_string(journal_path(&output))?
            .lines()
            .map(|l| Ok(serde_json::from_str(l)?))
            .collect()
    };

    let mut run = Journal::create(&output, &head, None)?;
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
    let error = Journal::create(&output, &head, None)
        .err()
        .expect("refused");
    assert!(error.to_string().contains("move it away"));
    assert_eq!(lines()?, kept);
    std::fs::remove_file(journal_path(&output))?;

    let mut run = Journal::create(&output, &head, None)?;
    run.record("one", Ok((json!({}), 0)))?;
    run.publish(&json!({"whole":true}))?;
    assert_eq!(
        fs::read(&output)?,
        serde_json::to_vec_pretty(&json!({"whole":true}))?
    );
    assert!(!journal_path(&output).exists() && !output.with_extension("json.part").exists());
    Ok(())
}

#[test]
fn a_container_claim_or_result_blocks_the_header() -> Result<()> {
    let dir = crate::test_dir::TestDir::create("container-claim")?;
    let output = dir.path().join("result.json");
    let part = dir.path().join("result.json.part");
    // The other publisher can already have checked for our journal.
    std::fs::write(&part, b"theirs")?;
    assert!(Journal::create(&output, &json!({}), None).is_err());
    assert!(!journal_path(&output).exists());
    assert_eq!(std::fs::read(&part)?, b"theirs");
    std::fs::hard_link(&part, &output)?;
    let error = Journal::create(&output, &json!({}), None)
        .err()
        .expect("refused");
    assert!(error.to_string().contains("result.json.part"), "{error}");
    std::fs::remove_file(&part)?;
    assert!(Journal::create(&output, &json!({}), None).is_err());
    assert!(!journal_path(&output).exists());
    assert_eq!(std::fs::read(&output)?, b"theirs");
    Ok(())
}

#[test]
fn a_late_result_is_preserved() -> Result<()> {
    let dir = crate::test_dir::TestDir::create("late-result")?;
    let output = dir.path().join("result.json");
    let mut run = Journal::create(&output, &json!({}), None)?;
    run.record("finished", Ok((json!({"value":1}), 0)))?;
    let saved = std::fs::read(journal_path(&output))?;
    std::fs::write(&output, b"theirs")?;
    let result = run.publish(&json!({"ours":true}));
    assert_eq!(std::fs::read(&output)?, b"theirs");
    assert!(result.is_err());
    assert_eq!(std::fs::read(journal_path(&output))?, saved);
    Ok(())
}

#[test]
fn a_late_part_is_preserved() -> Result<()> {
    let dir = crate::test_dir::TestDir::create("late-part")?;
    let output = dir.path().join("result.json");
    let part = dir.path().join("result.json.part");
    let run = Journal::create(&output, &json!({}), None)?;
    std::fs::write(&part, b"theirs")?;
    let result = run.publish(&json!({"ours":true}));
    assert!(result.is_err());
    assert_eq!(std::fs::read(&part)?, b"theirs");
    assert!(!output.exists() && journal_path(&output).exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_part_link_never_truncates_its_target() -> Result<()> {
    let dir = crate::test_dir::TestDir::create("link")?;
    let output = dir.path().join("result.json");
    let part = dir.path().join("result.json.part");
    let other = dir.path().join("other.json");
    let run = Journal::create(&output, &json!({}), None)?;
    std::fs::write(&other, b"theirs")?;
    std::os::unix::fs::symlink(&other, &part)?;
    let result = run.publish(&json!({"ours":true}));
    assert_eq!(std::fs::read(&other)?, b"theirs");
    assert!(result.is_err() && part.is_symlink());
    assert!(!output.exists() && journal_path(&output).exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_dangling_name_is_still_taken() -> Result<()> {
    use std::os::unix::fs::symlink;
    let dir = crate::test_dir::TestDir::create("taken")?;
    let output = dir.path().join("out.json");
    let part = dir.path().join("out.json.part");
    let missing = dir.path().join("missing");
    for name in [&part, &output] {
        symlink(&missing, name)?;
        assert!(Journal::create(&output, &json!({}), None).is_err());
        assert!(!journal_path(&output).exists() && name.is_symlink());
        fs::remove_file(name)?;
    }
    let run = Journal::create(&output, &json!({}), None)?;
    symlink(&missing, &output)?;
    assert!(run.publish(&json!({})).is_err());
    assert!(journal_path(&output).exists() && output.is_symlink());
    assert!(!missing.exists());
    Ok(())
}

#[test]
fn a_smoke_cannot_replace_an_open_journal() -> Result<()> {
    let dir = crate::test_dir::TestDir::create("open-cases")?;
    let output = dir.path().join("r.json");
    let a = Journal::create(&output, &json!({"run":"A"}), None)?;
    let saved = fs::read(&a.path)?;
    let b = super::run::publish_smoke(&a.path);
    assert_eq!(fs::read(&a.path)?, saved);
    assert!(b.is_err());
    a.publish(&json!({"result":"A"}))
}

#[test]
fn a_smoke_cannot_replace_a_failed_journal() -> Result<()> {
    let dir = crate::test_dir::TestDir::create("failed-cases")?;
    let output = dir.path().join("r.json");
    let mut a = Journal::create(&output, &json!({"run":"A"}), None)?;
    a.record("case", Err(anyhow::anyhow!("failed")))?;
    assert!(a.publish(&json!({})).is_err());
    let path = journal_path(&output);
    let saved = fs::read(&path)?;
    let b = super::run::publish_smoke(&path);
    assert_eq!(fs::read(&path)?, saved);
    assert!(b.is_err());
    Ok(())
}

#[test]
fn a_smoke_cannot_replace_a_synced_part() -> Result<()> {
    let dir = crate::test_dir::TestDir::create("synced-part")?;
    let output = dir.path().join("r.json");
    let a = Journal::create(&output, &json!({"run":"A"}), None)?;
    let result = json!({"result":"A"});
    let _file = a.stage(&result)?;
    let b = super::run::publish_smoke(&a.part);
    a.install()?;
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(output)?)?, result);
    assert!(b.is_err());
    Ok(())
}

#[test]
fn a_smoke_cannot_replace_a_journal_by_an_alias() -> Result<()> {
    let dir = crate::test_dir::TestDir::create("alias")?;
    let output = dir.path().join("r.json");
    let a = Journal::create(&output, &json!({"run":"A"}), None)?;
    let saved = fs::read(&a.path)?;
    let alias = dir.path().join("r.json.ca\u{17f}es.jsonl");
    if alias.exists() {
        assert!(check_output_name(&alias.canonicalize()?).is_err());
    }
    let b = super::run::publish_smoke(&alias);
    assert_eq!(fs::read(&a.path)?, saved);
    assert!(b.is_err());
    Ok(())
}

#[test]
fn results_cannot_take_reserved_names_even_when_free() -> Result<()> {
    let dir = crate::test_dir::TestDir::create("reserved")?;
    for name in [
        ".part",
        ".cases.jsonl",
        "a.part",
        "a.Cases.JsOnL",
        "a.PaRt",
        "a.cases.jsonl",
        "a.ca\u{17f}es.jsonl",
    ] {
        let out = dir.path().join(name);
        assert!(Journal::create(&out, &json!({}), None).is_err(), "{name}");
        assert!(super::run::publish_smoke(&out).is_err(), "{name}");
        assert!(!out.exists() && !journal_path(&out).exists());
    }
    let out = dir.path().join("reservation");
    File::create_new(&out)?;
    super::run::publish_smoke(&out)?;
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(out)?)?,
        json!({"result":"B"})
    );
    Ok(())
}
