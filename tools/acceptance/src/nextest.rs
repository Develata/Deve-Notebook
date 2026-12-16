use crate::{Result, check::Key, output};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::{self, Command},
    time::SystemTime,
};

pub const VERSION: &str = "0.9.151";

fn command(root: &Path, action: &str, features: &str) -> Command {
    let mut cmd = Command::new("cargo");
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
    if !features.is_empty() {
        cmd.arg(format!("--features={features}"));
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
    status: String,
    testcases: BTreeMap<String, Case>,
}
#[derive(Deserialize)]
struct Case {
    ignored: bool,
}

pub fn discover(root: &Path, features: &str) -> Result<List> {
    let version = output(
        Command::new("cargo")
            .current_dir(root)
            .args(["nextest", "--version"]),
    )
    .map_err(|e| format!("cargo-nextest {VERSION} required: {e}"))?;
    if version.split_whitespace().nth(1) != Some(VERSION) {
        return Err(format!(
            "cargo-nextest {VERSION} required, found {}",
            version.lines().next().unwrap_or("unknown")
        )
        .into());
    }
    let list: List = serde_json::from_str(&output(
        command(root, "list", features).args(["--message-format", "json"]),
    )?)?;
    Ok(list)
}

impl List {
    pub fn issue(&self, key: &Key) -> Option<String> {
        let Some(suite) = self.rust_suites.get(&key.binary) else {
            return Some(format!("missing binary for {key}"));
        };
        if suite.binary_id != key.binary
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
                case.ignored.then(|| format!("ignored test: {key}"))
            }
            _ => Some(format!("test not listed: {key}")),
        }
    }
}

pub struct Run {
    pub failures: BTreeMap<Key, &'static str>,
    pub sha: String,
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

pub fn run(root: &Path, target: &Path, features: &str, keys: &BTreeSet<Key>) -> Result<Run> {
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
    let dir = target.join("nextest").join(&name);
    fs::create_dir_all(dir.parent().unwrap())?;
    fs::create_dir(&dir)?;
    let config = dir.join("nextest.toml");
    let path = dir.join("report.xml");
    fs::write(
        &config,
        format!(
            "[profile.default.junit]\npath = {}\nreport-name = \"{name}\"\n",
            serde_json::to_string(&path)?
        ),
    )?;
    let start = fs::metadata(&config)?.modified()?;
    let result = command(root, "run", features)
        .arg("--config-file")
        .arg(&config)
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
    let run = report(&path, start, &name, uuid, keys)?;
    if !result.status.success() && run.failures.is_empty() {
        return Err(format!("nextest failed without a reported failure: {log}").into());
    }
    Ok(run)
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
) -> Result<Run> {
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
    Ok(Run {
        failures,
        sha: format!("{:x}", Sha256::digest(&bytes)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junit_requires_fresh_complete_exact_evidence() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/fixture-{}.xml", process::id()));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let keys = BTreeSet::from(["bound", "second"].map(|name| Key {
            binary: "sample::gate".into(),
            test: name.into(),
        }));
        let valid = r#"<testsuites name="fresh" uuid="id" tests="2" errors="0" failures="0" skipped="0">
            <testsuite name="sample::gate">
            <testcase classname="sample::gate" name="bound"/>
            <testcase classname="sample::gate" name="second"/>
            </testsuite></testsuites>"#;
        let check = |data: &str| {
            fs::write(&path, data).unwrap();
            report(&path, SystemTime::UNIX_EPOCH, "fresh", "id", &keys)
        };
        assert!(check(valid).unwrap().failures.is_empty());
        let future = SystemTime::now() + std::time::Duration::from_secs(10);
        assert!(report(&path, future, "fresh", "id", &keys).is_err());
        let second = r#"<testcase classname="sample::gate" name="second"/>"#;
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
