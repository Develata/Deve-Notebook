//! B6 second delta review 1, 2, 4, 5: the run's role and preflight, the
//! output directory probe, the build receipt, the run receipt, and the
//! report (module docs of [`super::harness`], "Procedure").
//!
//! - `spike2-run --mode build-receipt --out PATH [--repo DIR]` (the build
//!   receipt, [`cmd_build_receipt`]): made in the checkout right after the
//!   build, it refuses a checkout with any change or untracked file, or at
//!   another commit than the one compiled in, and records the commit, the
//!   toolchain, the profile and the binary's SHA-256.
//! - `spike2-run [--role diagnostic|official] ...` (the launcher,
//!   [`super::harness::cmd`]) writes a [`RunReceipt`] next to the raw
//!   results as soon as the worker has exited, syncs it and its directory,
//!   and exits. It parses nothing of the worker's output.
//! - `spike2-run --mode report --receipt PATH [--raw PATH] [--out PATH]`
//!   (the report, [`cmd_report`]), in a process outside the measured
//!   cgroup, reads the receipt and the raw results and publishes the
//!   artifact. Everything about the run comes from the receipt: its role,
//!   host, build, cgroup readings and the worker's exit. A missing or
//!   damaged raw file still gives a failure artifact, from the receipt.

use super::corpus::{SetupMeta, sha256_file};
use super::harness::{
    self, CGROUP_MAX, DbMount, ExitReading, LaunchCgroup, LaunchFacts, RunParams, WorkerExit,
};
use super::sample::Final;
use super::worker::read_raw;
use crate::args::Args;
use crate::host::{BuildInfo, now_utc};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The run receipt's schema.
pub const RUN_RECEIPT_SCHEMA: &str = "deve-proto-bench/b6-spike2-receipt/v1";
/// The build receipt's schema.
pub const BUILD_RECEIPT_SCHEMA: &str = "deve-proto-bench/b6-spike2-build-receipt/v1";
/// The official run's architecture (the Mac's Debian 13 container, D40).
pub const OFFICIAL_ARCH: &str = "aarch64";
/// The official run's CPUs (`--cpuset-cpus=0,1`).
pub const OFFICIAL_CPUS: usize = 2;
/// The build command a build receipt stands for.
pub const BUILD_COMMAND: &str = r#"DEVE_BUILD_COMMIT="$(git rev-parse HEAD)" cargo build --locked --release -p deve-proto-bench"#;

/// What a run may conclude (B6 second delta review 4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Never an official verdict (the default; hostdare-e and the Mac).
    #[default]
    Diagnostic,
    /// Preflighted before the database is used; may give a verdict.
    Official,
}

impl Role {
    /// `--role`, `diagnostic` by default.
    pub fn of(args: &Args) -> Result<Self> {
        match args.get("role").unwrap_or("diagnostic") {
            "diagnostic" => Ok(Self::Diagnostic),
            "official" => Ok(Self::Official),
            other => bail!("--role {other}: it is `diagnostic` or `official`"),
        }
    }
}

/// The build receipt (B6 second delta review 5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildReceipt {
    /// [`BUILD_RECEIPT_SCHEMA`].
    pub schema: String,
    /// The commit compiled in (`DEVE_BUILD_COMMIT`), which was the
    /// checkout's `HEAD` when the receipt was made.
    pub commit: String,
    /// `git status --porcelain --untracked-files=all` was empty.
    pub clean: bool,
    /// `rustc -V` in the checkout (its `rust-toolchain.toml` applies).
    pub rustc: Option<String>,
    /// `cargo -V` in the checkout.
    pub cargo: Option<String>,
    /// The profile compiled (`release` unless `debug_assertions`).
    pub profile: String,
    /// The binary's path when the receipt was made.
    pub binary_path: String,
    /// The binary's SHA-256.
    pub binary_sha256: String,
    /// When the receipt was made, Unix seconds.
    pub made_unix: u64,
    /// The build command it stands for ([`BUILD_COMMAND`]).
    pub build_command: String,
}

/// A build receipt checked against the running binary.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildCheck {
    /// The receipt's path.
    pub path: String,
    /// The receipt, if it could be read.
    pub receipt: Option<BuildReceipt>,
    /// The running binary's SHA-256.
    pub running_binary_sha256: Option<String>,
    /// The commit compiled into the running binary.
    pub compiled_commit: Option<String>,
    /// The running binary's profile.
    pub running_profile: String,
    /// What does not hold (empty if the receipt is valid).
    pub failures: Vec<String>,
}

/// The running binary's profile.
pub fn running_profile() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

/// What makes a build receipt invalid for the running binary: unreadable,
/// another schema, a commit other than the one compiled in, a checkout
/// that was not clean, a build that is not release, or a binary whose
/// SHA-256 differs from the receipt's.
pub fn build_failures(
    receipt: Result<&BuildReceipt, &str>,
    running_sha256: Option<&str>,
    compiled_commit: Option<&str>,
    running_profile: &str,
) -> Vec<String> {
    let r = match receipt {
        Ok(r) => r,
        Err(e) => return vec![format!("no readable build receipt: {e}")],
    };
    let mut bad = Vec::new();
    if r.schema != BUILD_RECEIPT_SCHEMA {
        bad.push(format!(
            "build receipt schema {}, not {BUILD_RECEIPT_SCHEMA}",
            r.schema
        ));
    }
    match compiled_commit {
        None => bad.push("this binary was built without DEVE_BUILD_COMMIT".to_string()),
        Some(c) if c != r.commit => bad.push(format!(
            "this binary was built from {c}, the build receipt is for {}",
            r.commit
        )),
        Some(_) => {}
    }
    if !r.clean {
        bad.push("the build receipt's checkout was not clean".to_string());
    }
    if r.profile != "release" || running_profile != "release" {
        bad.push(format!(
            "a {} build (receipt: {}), not release",
            running_profile, r.profile
        ));
    }
    match running_sha256 {
        None => bad.push("the running binary could not be hashed".to_string()),
        Some(h) if !h.eq_ignore_ascii_case(&r.binary_sha256) => bad.push(format!(
            "the running binary's SHA-256 is {h}, the build receipt's is {}",
            r.binary_sha256
        )),
        Some(_) => {}
    }
    bad
}

/// Reads the build receipt at `path` and checks it against this binary.
pub fn check_build(path: &Path) -> BuildCheck {
    let receipt: Result<BuildReceipt, String> = std::fs::read(path)
        .map_err(|e| format!("{}: {e}", path.display()))
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", path.display())));
    let running = std::env::current_exe()
        .ok()
        .and_then(|p| sha256_file(&p).ok());
    let compiled = option_env!("DEVE_BUILD_COMMIT");
    let failures = build_failures(
        receipt.as_ref().map_err(String::as_str),
        running.as_deref(),
        compiled,
        running_profile(),
    );
    BuildCheck {
        path: path.display().to_string(),
        receipt: receipt.ok(),
        running_binary_sha256: running,
        compiled_commit: compiled.map(str::to_string),
        running_profile: running_profile().to_string(),
        failures,
    }
}

/// `spike2-run --mode build-receipt --out PATH [--repo DIR]`: the build
/// receipt for this binary, made in the checkout `DIR` (default `.`) right
/// after [`BUILD_COMMAND`]. Refuses a checkout with any change or untracked
/// file (`git status --porcelain --untracked-files=all`), a `HEAD` other
/// than the commit compiled in, and a build that is not release.
pub fn cmd_build_receipt(args: &Args) -> Result<()> {
    let out = PathBuf::from(
        args.get("out")
            .context("--mode build-receipt needs --out PATH")?,
    );
    let repo = PathBuf::from(args.get("repo").unwrap_or("."));
    let commit = option_env!("DEVE_BUILD_COMMIT").with_context(|| {
        format!("this binary was built without DEVE_BUILD_COMMIT: build it with `{BUILD_COMMAND}`")
    })?;
    if running_profile() != "release" {
        bail!(
            "a build receipt is for a release build, this one is {}",
            running_profile()
        );
    }
    let git = |a: &[&str]| -> Result<String> {
        let o = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(a)
            .output()
            .with_context(|| format!("running git {a:?} in {}", repo.display()))?;
        if !o.status.success() {
            bail!(
                "git {a:?} in {} failed: {}",
                repo.display(),
                String::from_utf8_lossy(&o.stderr).trim()
            );
        }
        Ok(String::from_utf8(o.stdout)?)
    };
    let status = git(&["status", "--porcelain", "--untracked-files=all"])?;
    if !status.is_empty() {
        bail!(
            "the checkout is not clean (git status --porcelain --untracked-files=all):\n{status}"
        );
    }
    let head = git(&["rev-parse", "HEAD"])?.trim().to_string();
    if head != commit {
        bail!("the checkout is at {head}, this binary was built from {commit}");
    }
    let tool = |cmd: &str| {
        Command::new(cmd)
            .arg("-V")
            .current_dir(&repo)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
    };
    let exe = std::env::current_exe()?;
    let receipt = BuildReceipt {
        schema: BUILD_RECEIPT_SCHEMA.to_string(),
        commit: commit.to_string(),
        clean: true,
        rustc: tool("rustc"),
        cargo: tool("cargo"),
        profile: running_profile().to_string(),
        binary_path: exe.display().to_string(),
        binary_sha256: sha256_file(&exe)?,
        made_unix: now_utc().0,
        build_command: BUILD_COMMAND.to_string(),
    };
    write_new_json(&out, &receipt)?;
    println!("{}", out.display());
    Ok(())
}

/// The number of CPUs in a cgroup CPU list such as `0-1`, `0,1` or
/// `0-3,6`; `None` if it does not parse. An empty list has none.
pub fn cpu_count(list: &str) -> Option<usize> {
    let list = list.trim();
    if list.is_empty() {
        return Some(0);
    }
    let mut n = 0;
    for part in list.split(',') {
        let part = part.trim();
        match part.split_once('-') {
            Some((a, b)) => {
                let (a, b): (usize, usize) = (a.parse().ok()?, b.parse().ok()?);
                if b < a {
                    return None;
                }
                n += b - a + 1;
            }
            None => {
                part.parse::<usize>().ok()?;
                n += 1;
            }
        }
    }
    Some(n)
}

/// Why an official run must not start (B6 second delta review 4); empty if
/// it may. Checked before the database is opened: the architecture, the
/// cgroup's effective CPUs (exactly [`OFFICIAL_CPUS`]), its `memory.max`
/// and `memory.swap.max`, and a valid build receipt. The output directory
/// is probed for every run ([`probe_out_dir`]).
pub fn official_preflight(
    arch: &str,
    cpuset_cpus_effective: Option<&str>,
    cgroup: &Final,
    build: Option<&BuildCheck>,
) -> Vec<String> {
    let mut bad = Vec::new();
    if arch != OFFICIAL_ARCH {
        bad.push(format!("the architecture is {arch}, not {OFFICIAL_ARCH}"));
    }
    match cpuset_cpus_effective.map(|s| (s, cpu_count(s))) {
        None => bad.push("cpuset.cpus.effective was not read".to_string()),
        Some((s, Some(n))) if n != OFFICIAL_CPUS => bad.push(format!(
            "cpuset.cpus.effective is {s:?}: {n} CPUs, not {OFFICIAL_CPUS}"
        )),
        Some((s, None)) => bad.push(format!("cpuset.cpus.effective {s:?} does not parse")),
        Some(_) => {}
    }
    if cgroup.cgroup.is_none() {
        bad.push("no cgroup v2 for the process".to_string());
    }
    if cgroup.memory_max != Some(CGROUP_MAX) {
        bad.push(format!(
            "memory.max is {:?}, not {CGROUP_MAX}",
            cgroup.memory_max
        ));
    }
    if cgroup.memory_swap_max != Some(0) {
        bad.push(format!(
            "memory.swap.max is {:?}, not 0",
            cgroup.memory_swap_max
        ));
    }
    match build {
        None => bad.push("no build receipt (--build-receipt PATH)".to_string()),
        Some(b) => bad.extend(b.failures.iter().cloned()),
    }
    bad
}

/// The directory holding `path` (`.` for a bare file name).
pub fn parent_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    }
}

/// Probes the output directory before anything is used (B6 second delta
/// review 1): it must exist, and a new file must be creatable, linkable and
/// removable in it (the raw results, the receipt and the artifact are
/// created there, and the artifact is published by a hard link). The probe
/// files are `<out>.<run_id>.probe` and `.probe-link`.
pub fn probe_out_dir(out: &Path, run_id: &str) -> Result<()> {
    let dir = parent_dir(out);
    if !dir.is_dir() {
        bail!(
            "the output directory {} does not exist: create it first (it holds the raw results, the receipt and the artifact)",
            dir.display()
        );
    }
    let beside = |ext: &str| {
        let mut name = out.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{run_id}.{ext}"));
        out.with_file_name(name)
    };
    let (probe, link) = (beside("probe"), beside("probe-link"));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .with_context(|| format!("creating a probe file {}", probe.display()))?;
    let written = f.write_all(b"probe\n").and_then(|()| f.sync_all());
    drop(f);
    let linked = std::fs::hard_link(&probe, &link);
    let unlinked = if linked.is_ok() {
        std::fs::remove_file(&link)
    } else {
        Ok(())
    };
    let removed = std::fs::remove_file(&probe);
    written.with_context(|| format!("writing the probe {}", probe.display()))?;
    linked.with_context(|| {
        format!(
            "hard-linking a probe in {} (the artifact is published by a hard link)",
            dir.display()
        )
    })?;
    unlinked.with_context(|| format!("removing {}", link.display()))?;
    removed.with_context(|| format!("removing {}", probe.display()))?;
    harness::sync_parent(out)
}

/// Writes `value` as JSON to a new file at `path` (never over an existing
/// one), syncs it, then syncs its directory.
pub fn write_new_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    let mut w = std::io::BufWriter::new(f);
    serde_json::to_writer_pretty(&mut w, value)?;
    w.write_all(b"\n")?;
    let f = w.into_inner().map_err(|e| e.into_error())?;
    f.sync_all()?;
    harness::sync_parent(path)
}

/// What the launcher records as soon as the worker has exited (B6 second
/// delta review 2): every fact about the run that the report needs and
/// that only the launcher, in the measured cgroup, can read.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunReceipt {
    /// [`RUN_RECEIPT_SCHEMA`].
    pub schema: String,
    /// The run's role.
    pub role: Role,
    /// The run ID.
    pub run_id: String,
    /// When the launcher started, Unix seconds.
    pub launched_unix: u64,
    /// When it wrote the receipt, Unix seconds.
    pub ended_unix: u64,
    /// The database, canonical.
    pub db: String,
    /// The frame file.
    pub frames: String,
    /// The artifact's path the launcher was given.
    pub out: String,
    /// The raw results' path.
    pub raw: String,
    /// The run parameters.
    pub params: RunParams,
    /// The setup record.
    pub meta: SetupMeta,
    /// The host, read by the launcher before the worker started
    /// ([`harness::host_block`]).
    pub host: serde_json::Value,
    /// The launcher's build.
    pub build: BuildInfo,
    /// The build receipt, checked (required for an official run).
    pub build_check: Option<BuildCheck>,
    /// What the official preflight found, for any role (an official run
    /// with any of these does not start).
    pub official_preflight: Vec<String>,
    /// The launcher ran on Linux.
    pub linux: bool,
    /// The mount holding the database file.
    pub db_mount: Option<DbMount>,
    /// The frame file's SHA-256 as the launcher recomputed it.
    pub frames_sha256: Option<String>,
    /// The frame file's `(device, inode)` the launcher hashed.
    pub frames_file: Option<(u64, u64)>,
    /// What differs from D39's inputs ([`harness::input_checks`]).
    pub input_failures: Vec<String>,
    /// The cgroup at launch, read just before the worker started.
    pub launch_cgroup: LaunchCgroup,
    /// The worker's process ID.
    pub worker_pid: u32,
    /// The worker's cgroup path read by the launcher from
    /// `/proc/<pid>/cgroup` right after it started (Linux).
    pub worker_cgroup_at_spawn: Option<String>,
    /// The same, read after the worker's seal, if it sealed.
    pub worker_cgroup_at_seal: Option<String>,
    /// The worker's handshake line (`sealed`, or what it printed instead).
    pub handshake: String,
    /// The worker's `VmHWM` and `VmRSS` read by the launcher after the seal.
    pub exit_reading: Option<ExitReading>,
    /// How the worker ended.
    pub worker_exit: WorkerExit,
    /// The cgroup read as soon as the worker had exited (its `vm_*` fields
    /// are the launcher's own).
    pub cgroup_end: Final,
}

/// `spike2-run --mode report --receipt PATH [--raw PATH] [--out PATH]`: the
/// artifact from a run receipt and its raw results (by default the paths
/// the receipt names), published to `--out` (by default the receipt's),
/// which must not exist. Exits non-zero, after writing the artifact, if the
/// run did not complete or a correctness check failed.
pub fn cmd_report(args: &Args) -> Result<()> {
    let receipt_path = PathBuf::from(
        args.get("receipt")
            .context("--mode report needs --receipt PATH")?,
    );
    let receipt: RunReceipt = serde_json::from_slice(
        &std::fs::read(&receipt_path)
            .with_context(|| format!("reading {}", receipt_path.display()))?,
    )
    .with_context(|| format!("parsing {}", receipt_path.display()))?;
    if receipt.schema != RUN_RECEIPT_SCHEMA {
        bail!(
            "{}: schema {}, not {RUN_RECEIPT_SCHEMA}",
            receipt_path.display(),
            receipt.schema
        );
    }
    let raw_path = args
        .get("raw")
        .map_or_else(|| PathBuf::from(&receipt.raw), PathBuf::from);
    let out = args
        .get("out")
        .map_or_else(|| PathBuf::from(&receipt.out), PathBuf::from);
    if out.exists() {
        bail!(
            "{} exists: every report publishes a new artifact",
            out.display()
        );
    }
    let (raw, seal) = read_raw(&raw_path);
    let mut raw_errors = Vec::new();
    let raw = raw.map_err(|e| raw_errors.push(e)).ok();
    let seal = seal.map_err(|e| raw_errors.push(e)).ok();
    let mut identity_failures = raw.as_ref().map_or_else(Vec::new, |r| {
        harness::identity_checks(
            &r.identity,
            seal.as_ref(),
            &receipt.run_id,
            &receipt.params,
            &receipt.db,
            &receipt.launch_cgroup,
            (receipt.meta.people.len(), receipt.meta.agents.len()),
            receipt.frames_file,
        )
    });
    // The worker's cgroup as the launcher read it from outside: after it
    // started always, after its seal if it sealed.
    let sealed = receipt.handshake == "sealed";
    for (when, path, read) in [
        ("after it started", &receipt.worker_cgroup_at_spawn, true),
        ("after its seal", &receipt.worker_cgroup_at_seal, sealed),
    ] {
        if read && *path != receipt.launch_cgroup.path {
            identity_failures.push(format!(
                "the launcher read the worker's cgroup {when} as {path:?}, its own is {:?}",
                receipt.launch_cgroup.path
            ));
        }
    }
    let run_id = receipt.run_id.clone();
    let launch = LaunchFacts {
        receipt_path: receipt_path.display().to_string(),
        raw_path: raw_path.display().to_string(),
        raw_written: raw.is_some(),
        seal,
        raw_errors,
        identity_failures,
        receipt,
    };
    let params = launch.receipt.params.clone();
    let meta = launch.receipt.meta.clone();
    let art = harness::assemble(&params, &meta, raw.unwrap_or_default(), launch);
    harness::publish(&out, &run_id, &art)?;
    eprintln!("[report] wrote {}", out.display());
    if !art.complete {
        bail!("the run did not complete: {:?}", art.failure);
    }
    if !art.correctness.passed {
        bail!("a correctness check failed (see `correctness` in the artifact)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_lists_are_counted() {
        assert_eq!(cpu_count("0-1"), Some(2));
        assert_eq!(cpu_count("0,1"), Some(2));
        assert_eq!(cpu_count("0-3"), Some(4));
        assert_eq!(cpu_count("2"), Some(1));
        assert_eq!(cpu_count("0-1,4"), Some(3));
        assert_eq!(cpu_count(""), Some(0));
        assert_eq!(cpu_count("\n"), Some(0));
        assert_eq!(cpu_count("x"), None);
        assert_eq!(cpu_count("3-1"), None);
    }

    fn receipt() -> BuildReceipt {
        BuildReceipt {
            schema: BUILD_RECEIPT_SCHEMA.into(),
            commit: "c0ffee".into(),
            clean: true,
            rustc: Some("rustc 1.97.0".into()),
            cargo: None,
            profile: "release".into(),
            binary_path: "/usr/local/bin/deve-proto-bench".into(),
            binary_sha256: "ab".repeat(32),
            made_unix: 0,
            build_command: BUILD_COMMAND.into(),
        }
    }

    #[test]
    fn a_build_receipt_must_match_the_running_binary() {
        let r = receipt();
        let sha = "ab".repeat(32);
        let check = |r: &BuildReceipt, sha: Option<&str>, commit: Option<&str>, p: &str| {
            build_failures(Ok(r), sha, commit, p)
        };
        assert!(check(&r, Some(&sha), Some("c0ffee"), "release").is_empty());
        let wrong = check(&r, Some(&"cd".repeat(32)), Some("c0ffee"), "release");
        assert!(
            wrong.len() == 1 && wrong[0].contains("SHA-256"),
            "{wrong:?}"
        );
        let wrong = check(&r, Some(&sha), Some("decaf"), "release");
        assert!(
            wrong.len() == 1 && wrong[0].contains("built from"),
            "{wrong:?}"
        );
        assert_eq!(check(&r, Some(&sha), None, "release").len(), 1);
        assert_eq!(check(&r, None, Some("c0ffee"), "release").len(), 1);
        assert_eq!(check(&r, Some(&sha), Some("c0ffee"), "debug").len(), 1);
        let dirty = BuildReceipt {
            clean: false,
            ..r.clone()
        };
        assert_eq!(
            check(&dirty, Some(&sha), Some("c0ffee"), "release").len(),
            1
        );
        assert_eq!(
            build_failures(Err("missing"), Some(&sha), Some("c0ffee"), "release").len(),
            1
        );
    }

    #[test]
    fn an_official_run_is_preflighted() {
        let cgroup = Final {
            cgroup: Some("/sys/fs/cgroup".into()),
            memory_max: Some(CGROUP_MAX),
            memory_swap_max: Some(0),
            ..super::super::sample::final_sample(&None)
        };
        let ok = BuildCheck::default();
        assert!(official_preflight("aarch64", Some("0-1"), &cgroup, Some(&ok)).is_empty());
        assert_eq!(
            official_preflight("x86_64", Some("0-1"), &cgroup, Some(&ok)).len(),
            1
        );
        assert_eq!(
            official_preflight("aarch64", Some("0-3"), &cgroup, Some(&ok)).len(),
            1
        );
        assert_eq!(
            official_preflight("aarch64", None, &cgroup, Some(&ok)).len(),
            1
        );
        assert_eq!(
            official_preflight("aarch64", Some("0-1"), &cgroup, None).len(),
            1
        );
        let bad_build = BuildCheck {
            failures: vec!["x".into()],
            ..BuildCheck::default()
        };
        assert_eq!(
            official_preflight("aarch64", Some("0,1"), &cgroup, Some(&bad_build)).len(),
            1
        );
        let unlimited = Final {
            memory_max: Some(u64::MAX),
            memory_swap_max: Some(u64::MAX),
            ..cgroup.clone()
        };
        assert_eq!(
            official_preflight("aarch64", Some("0-1"), &unlimited, Some(&ok)).len(),
            2
        );
    }

    #[test]
    fn the_output_directory_is_probed() {
        let dir = std::env::temp_dir().join(format!("deve-b6-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let out = dir.join("evidence").join("run.json");
        let err = probe_out_dir(&out, "r1").unwrap_err();
        assert!(format!("{err:#}").contains("does not exist"), "{err:#}");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        probe_out_dir(&out, "r1").unwrap();
        let left: Vec<_> = std::fs::read_dir(out.parent().unwrap()).unwrap().collect();
        assert!(left.is_empty(), "the probe files are removed");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
