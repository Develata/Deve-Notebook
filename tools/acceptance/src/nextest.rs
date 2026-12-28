use crate::{
    Result,
    check::{Build, Key},
    environment,
    matrix::BinaryId,
    output,
};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
    process::{self, Command},
    time::SystemTime,
};

pub const VERSION: &str = "0.9.151";

fn command(root: &Path, action: &str, build: &Build, targets: &BTreeSet<&str>) -> Command {
    let mut cmd = environment::command(root, "cargo");
    cmd.current_dir(root).args([
        "nextest",
        action,
        "--locked",
        "--workspace",
        "--profile",
        "default",
        "--color",
        "never",
    ]);
    if build.heavy {
        cmd.args(["--release", "--run-ignored", "all"]);
    }
    let features = &build.features;
    if !features.is_empty() {
        cmd.arg(format!("--features={features}"));
    }
    for target in targets {
        cmd.args(["--test", target]);
    }
    cmd
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct List {
    rust_suites: BTreeMap<String, Suite>,
}
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Suite {
    binary_name: String,
    binary_id: String,
    package_name: String,
    kind: String,
    status: String,
    testcases: BTreeMap<String, Case>,
}
#[derive(Deserialize)]
struct Case {
    ignored: bool,
}

pub fn check_version(root: &Path) -> Result<()> {
    let version = output(environment::command(root, "cargo").args(["nextest", "--version"]))
        .map_err(|e| format!("cargo-nextest {VERSION} required: {e}"))?;
    if version.split_whitespace().nth(1) != Some(VERSION) {
        return Err(format!(
            "cargo-nextest {VERSION} required, found {}",
            version.lines().next().unwrap_or("unknown")
        )
        .into());
    }
    Ok(())
}

pub fn discover(root: &Path, build: &Build, targets: &BTreeSet<&str>) -> Result<List> {
    let list: List = serde_json::from_str(&output(
        command(root, "list", build, targets).args(["--message-format", "json"]),
    )?)?;
    Ok(list)
}

impl List {
    pub fn issue(&self, key: &Key, heavy: bool) -> Option<String> {
        let Some(suite) = self.rust_suites.get(&key.binary) else {
            return Some(format!("missing binary for {key}"));
        };
        let Some(id) = BinaryId::parse(&key.binary) else {
            return Some(format!("invalid binary for {key}"));
        };
        if suite.binary_id != key.binary
            || suite.package_name != id.package
            || id
                .integration
                .is_some_and(|name| suite.kind != "test" || suite.binary_name != name)
            || self
                .rust_suites
                .values()
                .filter(|s| s.binary_name == suite.binary_name)
                .nth(1)
                .is_some()
        {
            return Some(format!("ambiguous binary {} for {key}", suite.binary_name));
        }
        match suite.testcases.get(&key.test) {
            Some(case) if suite.status == "listed" => {
                (case.ignored && !heavy).then(|| format!("ignored test: {key}"))
            }
            _ => Some(format!("test not listed: {key}")),
        }
    }
}

pub struct Run {
    pub evidence: Evidence,
    pub path: PathBuf,
    // A slow, concurrent check may predate the check doing retention.
    _owner: File,
}

pub struct Evidence {
    pub failures: BTreeMap<Key, &'static str>,
    pub sha: String,
}

// Called once under the ledger lock, after publication. Only touch our
// own files. An interrupted run may predate the owner-lock convention.
pub fn prune(evidence: &Path, started: SystemTime, retained: &BTreeSet<PathBuf>) -> Result<()> {
    let parent = evidence.join("nextest");
    if parent.ancestors().any(Path::is_symlink) {
        return Err("redirected nextest directory".into());
    }
    if !parent.try_exists()? {
        return Ok(());
    }
    let mut completed = Vec::new();
    let mut expired = Vec::new();
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !entry.file_type()?.is_dir() || !name.starts_with("acceptance-") {
            continue;
        }
        let dir = entry.path();
        let marker = dir.join(".completed");
        if fs::read(&marker).is_ok_and(|data| data == b"deve-acceptance") {
            completed.push((marker.metadata()?.modified()?, dir));
        } else if !marker.try_exists()?
            && entry.metadata()?.modified()? < started
            && fs::read_to_string(dir.join("nextest.toml")).is_ok_and(|s| {
                s.lines()
                    .any(|line| line == format!("report-name = \"{name}\""))
            })
        {
            expired.push(dir);
        }
    }
    completed.sort_unstable();
    expired.extend(
        completed
            .into_iter()
            .rev()
            .skip(8)
            .filter_map(|(when, dir)| (when < started).then_some(dir)),
    );
    for dir in expired {
        if retained.contains(&dir.join("report.xml")) {
            continue;
        }
        let owner = dir.join(".running");
        if owner.try_exists()? {
            let file = File::options().read(true).write(true).open(owner)?;
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        for name in ["report.xml", "nextest.toml", ".completed", ".running"] {
            let path = dir.join(name);
            if path.is_file() {
                fs::remove_file(path)?;
            }
        }
        if fs::read_dir(&dir)?.next().is_none() {
            fs::remove_dir(dir)?;
        }
    }
    Ok(())
}

fn exact(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "_:-".contains(c) {
                c.to_string()
            } else {
                format!("\\u{{{:x}}}", c as u32)
            }
        })
        .collect()
}

/// A test is stopped after `period * terminate_after` seconds: ten minutes, or
/// thirty for a heavy run, whose rows may include one that waits the host's
/// ten-minute idle exit for real (P6 part 3).
fn slow_timeout(heavy: bool) -> (u32, u32) {
    (60, if heavy { 30 } else { 10 })
}

fn config_text(report: &Path, name: &str, heavy: bool) -> Result<String> {
    let (period, terminate_after) = slow_timeout(heavy);
    Ok(format!(
        "[profile.default]\nslow-timeout = {{ period = \"{period}s\", terminate-after = {terminate_after} }}\n[profile.default.junit]\npath = {}\nreport-name = \"{name}\"\n",
        serde_json::to_string(report)?
    ))
}

pub fn run(
    root: &Path,
    evidence: &Path,
    build: &Build,
    targets: &BTreeSet<&str>,
    keys: &BTreeSet<Key>,
) -> Result<Run> {
    let filter = keys
        .iter()
        .map(|k| {
            format!(
                "(binary_id(={}) & test(={}))",
                exact(&k.binary),
                exact(&k.test)
            )
        })
        .collect::<Vec<_>>()
        .join(" | ");
    let name = format!(
        "acceptance-{}-{}",
        process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos()
    );
    let dir = evidence.join("nextest").join(&name);
    crate::ledger::directory(dir.parent().unwrap())?;
    fs::create_dir(&dir)?;
    let owner = File::create_new(dir.join(".running"))?;
    owner.lock()?;
    let config = dir.join("nextest.toml");
    let path = dir.join("report.xml");
    fs::write(&config, config_text(&path, &name, build.heavy)?)?;
    let start = fs::metadata(&config)?.modified()?;
    let result = command(root, "run", build, targets)
        .arg("--tool-config-file")
        .arg(format!("deve-acceptance:{}", config.display()))
        .args(["--no-fail-fast", "--retries", "0", "-E", &filter])
        .output()?;
    let log = String::from_utf8_lossy(&result.stderr);
    // 100 is nextest's ordinary test-failure exit. Build errors and aborts
    // must not be converted into a partial set of successful rows.
    if !matches!(result.status.code(), Some(0 | 100)) {
        return Err(format!("nextest run {}: {log}", result.status).into());
    }
    let uuid = log
        .lines()
        .find_map(|l| l.trim_start().strip_prefix("Nextest run ID "))
        .and_then(|s| s.split_whitespace().next())
        .ok_or_else(|| format!("nextest run ID unavailable: {log}"))?;
    let evidence = report(&path, start, &name, uuid, keys)?;
    if !result.status.success() && evidence.failures.is_empty() {
        return Err(format!("nextest failed without a reported failure: {log}").into());
    }
    Ok(Run {
        evidence,
        path,
        _owner: owner,
    })
}

fn attr(tag: &BytesStart<'_>, key: &str) -> Result<String> {
    let attr = tag
        .try_get_attribute(key)?
        .ok_or_else(|| format!("missing JUnit {key}"))?;
    Ok(attr
        .normalized_value(quick_xml::XmlVersion::Explicit1_0)?
        .into_owned())
}

fn report(
    path: &Path,
    start: SystemTime,
    name: &str,
    uuid: &str,
    expected: &BTreeSet<Key>,
) -> Result<Evidence> {
    if path.metadata()?.modified()? < start {
        return Err("stale JUnit report".into());
    }
    let bytes = fs::read(path)?;
    let mut xml = Reader::from_reader(bytes.as_slice());
    xml.config_mut().expand_empty_elements = true;
    let mut seen = BTreeSet::new();
    let mut failures = BTreeMap::new();
    let mut suite = String::new();
    let mut case = None;
    let mut depth = 0;
    let mut complete = false;
    let mut counts = [0usize; 3];
    loop {
        match xml.read_event()? {
            Event::Start(tag) => {
                match (depth, tag.name().as_ref()) {
                    (0, b"testsuites") if !complete => {
                        if attr(&tag, "name")? != name || attr(&tag, "uuid")? != uuid {
                            return Err("JUnit report from another run".into());
                        }
                        if attr(&tag, "tests")?.parse::<usize>()? != expected.len() {
                            return Err("JUnit test count mismatch".into());
                        }
                        for (i, field) in ["failures", "errors", "skipped"].iter().enumerate() {
                            counts[i] = attr(&tag, field)?.parse()?;
                        }
                    }
                    (1, b"testsuite") => suite = attr(&tag, "name")?,
                    (2, b"testcase") => {
                        let key = Key {
                            binary: attr(&tag, "classname")?,
                            test: attr(&tag, "name")?,
                        };
                        if suite != key.binary
                            || !expected.contains(&key)
                            || !seen.insert(key.clone())
                        {
                            return Err(
                                format!("unexpected or duplicate JUnit result: {key}").into()
                            );
                        }
                        case = Some(key);
                    }
                    (3, b"failure" | b"error" | b"skipped") => {
                        let (i, kind) = match tag.name().as_ref() {
                            b"failure" => (0, "failed"),
                            b"error" => (1, "error"),
                            _ => (2, "skipped"),
                        };
                        counts[i] = counts[i]
                            .checked_sub(1)
                            .ok_or("inconsistent JUnit counts")?;
                        failures.insert(case.take().ok_or("duplicate JUnit status")?, kind);
                    }
                    (3, b"system-out" | b"system-err") => {}
                    _ => return Err(format!("unexpected JUnit element {:?}", tag.name()).into()),
                }
                depth += 1;
            }
            Event::End(_) => {
                depth -= 1;
                if depth == 0 {
                    complete = true;
                }
            }
            Event::Eof => break,
            Event::Text(t) if depth < 3 && !t.iter().all(u8::is_ascii_whitespace) => {
                return Err("invalid JUnit text".into());
            }
            _ => {}
        }
    }
    if !complete || depth != 0 || seen != *expected || counts != [0; 3] {
        return Err(format!(
            "incomplete JUnit report, missing {}",
            expected
                .difference(&seen)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )
        .into());
    }
    Ok(Evidence {
        failures,
        sha: format!("{:x}", Sha256::digest(&bytes)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integration_identity_must_match_the_bound_key() {
        let key = Key {
            binary: "sample::gate".into(),
            test: "bound".into(),
        };
        let original = serde_json::json!({
            "binary-id": "sample::gate", "binary-name": "gate",
            "package-name": "sample", "kind": "test", "status": "listed",
            "testcases": { "bound": { "ignored": false } }
        });
        let issue = |suite| {
            let list: List = serde_json::from_value(serde_json::json!({
                "rust-suites": { "sample::gate": suite }
            }))
            .unwrap();
            list.issue(&key, true)
        };
        assert!(issue(original.clone()).is_none());
        for (field, value) in [
            ("binary-id", "peer::gate"),
            ("binary-name", "peer"),
            ("package-name", "peer"),
            ("kind", "lib"),
        ] {
            let mut bad = original.clone();
            bad[field] = value.into();
            assert!(issue(bad).is_some(), "{field}");
        }
    }

    #[test]
    fn heavy_runs_get_thirty_minutes_and_ordinary_runs_ten() {
        let report = Path::new("/tmp/report.xml");
        let seconds = |heavy| {
            let text = config_text(report, "n", heavy).unwrap();
            let value: toml::Table = text.parse().unwrap();
            let timeout = &value["profile"]["default"]["slow-timeout"];
            let period: u64 = timeout["period"]
                .as_str()
                .unwrap()
                .trim_end_matches('s')
                .parse()
                .unwrap();
            period * timeout["terminate-after"].as_integer().unwrap() as u64
        };
        assert_eq!(seconds(false), 600);
        assert_eq!(seconds(true), 1800);
    }

    #[test]
    fn prune_respects_running_completed_and_contemporaneous_reports() -> Result<()> {
        let ns = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/retention-{}-{ns}", process::id()));
        let dir = |n| root.join(format!("nextest/acceptance-0-{n}"));
        let time = |n| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(n);
        for n in 1..=11 {
            fs::create_dir_all(dir(n))?;
            let mut marker = File::create_new(dir(n).join(".completed"))?;
            std::io::Write::write_all(&mut marker, b"deve-acceptance")?;
            marker.set_modified(time(n))?;
        }
        let owner = File::create_new(dir(2).join(".running"))?;
        owner.lock()?;
        let retained = BTreeSet::from([dir(1).join("report.xml")]);
        prune(&root, time(3), &retained)?;
        for n in 1..=11 {
            assert!(dir(n).is_dir(), "pruned {n}");
        }
        // A child that another test forks right now shares this lock until
        // it execs. Closing our file would leave it held, unlocking does not.
        owner.unlock()?;
        prune(&root, time(12), &retained)?;
        for n in 1..=11 {
            assert_eq!(dir(n).is_dir(), n == 1 || n > 3);
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn junit_requires_fresh_complete_exact_evidence() {
        for binary in ["sample::gate", "sample", "sample::bin/sample"] {
            check_junit(binary);
        }
    }

    fn check_junit(binary: &str) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/fixture-{}.xml", process::id()));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let keys = BTreeSet::from(["bound", "second"].map(|name| Key {
            binary: binary.into(),
            test: name.into(),
        }));
        let valid = format!(
            r#"<testsuites name="fresh" uuid="id" tests="2" errors="0" failures="0" skipped="0">
            <testsuite name="{binary}">
            <testcase classname="{binary}" name="bound"/>
            <testcase classname="{binary}" name="second"/>
            </testsuite></testsuites>"#
        );
        let check = |data: &str| {
            fs::write(&path, data).unwrap();
            report(&path, SystemTime::UNIX_EPOCH, "fresh", "id", &keys)
        };
        assert!(check(&valid).unwrap().failures.is_empty());
        let future = SystemTime::now() + std::time::Duration::from_secs(10);
        assert!(report(&path, future, "fresh", "id", &keys).is_err());
        let second = &format!(r#"<testcase classname="{binary}" name="second"/>"#);
        for bad in [
            String::new(),
            valid.replace(second, ""),
            valid.replace("fresh", "stale"),
            valid.replace("\"id\"", "\"another\""),
            valid.replace("second", "bound"),
            valid.replace("second", "extra"),
            valid.replace("</testsuites>", ""),
            valid.replace(
                second,
                &format!("{second}{}", second.replace("second", "extra")),
            ),
        ] {
            assert!(check(&bad).is_err(), "{bad}");
        }
        let skipped = valid
            .replace("skipped=\"0\"", "skipped=\"1\"")
            .replace(second, &second.replace("/>", "><skipped/></testcase>"));
        assert_eq!(
            check(&skipped).unwrap().failures.values().next(),
            Some(&"skipped")
        );
    }
}
