//! B6 second delta review 1, 2, 4, 5 and third check 1–3, 6: the run's
//! role and preflight, the output directory probe, the build receipt, the
//! run receipt, and the report (module docs of [`super::harness`],
//! "Procedure").
//!
//! - `spike2-build-receipt --out PATH [--repo DIR]` (also `spike2-run
//!   --mode build-receipt`; the build
//!   receipt, [`cmd_build_receipt`]): made in the checkout right after the
//!   build, it refuses a checkout with any change or untracked file, or at
//!   another commit than the one compiled in, and records the commit, the
//!   toolchain, the profile and the binary's SHA-256.
//! - `spike2-run --mode host-preflight --host-evidence DIR`
//!   ([`cmd_host_preflight`]): checks the host evidence taken before the
//!   setup is consumed (Low Power Mode off for both power profiles, the
//!   Docker Desktop context and server).
//! - `spike2-run [--role diagnostic|official] ...` (the launcher,
//!   [`super::harness::cmd`]) reserves a [`RunReceipt`] before the worker
//!   starts ([`reserve_receipt`]), writes the final one over it as soon as
//!   the worker has exited, renames it into place, syncs it and its
//!   directory ([`finish_receipt`]), and exits. It parses nothing of the
//!   worker's output.
//! - `spike2-report --receipt PATH [--raw PATH] [--out PATH]
//!   [--container-state PATH] [--host-evidence DIR]` (also `spike2-run
//!   --mode report`; the report, [`cmd_report`]), in a process outside the
//!   measured cgroup, reads the receipt and the raw results and publishes
//!   the artifact. Everything about the run comes from the receipt: its
//!   role, host, build, cgroup readings and the worker's exit; the
//!   container's state and the host evidence are recorded and checked. A
//!   missing or damaged raw file still gives a failure artifact, from the
//!   receipt; a missing or reserved-only receipt gives an
//!   infrastructure-failure artifact ([`InfraFailure`]).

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
pub const RUN_RECEIPT_SCHEMA: &str = "deve-proto-bench/b6-spike2-receipt/v2";
/// A receipt written before the worker starts, to reserve its space.
pub const RECEIPT_RESERVED: &str = "reserved";
/// A receipt written after the worker exited.
pub const RECEIPT_FINAL: &str = "final";
/// The build receipt's schema.
pub const BUILD_RECEIPT_SCHEMA: &str = "deve-proto-bench/b6-spike2-build-receipt/v1";
/// The official run's architecture (the Mac's Debian 13 container, D40).
pub const OFFICIAL_ARCH: &str = "aarch64";
/// The official run's CPUs (`--cpuset-cpus=0,1`).
pub const OFFICIAL_CPUS: usize = 2;
/// The build command a build receipt stands for.
pub const BUILD_COMMAND: &str = r#"DEVE_BUILD_COMMIT="$(git rev-parse HEAD)" cargo build --locked --release -p deve-proto-bench"#;
const PRODUCTION_BUILD_COMMAND: &str = r#"DEVE_BUILD_COMMIT="$(git rev-parse HEAD)" cargo build --locked --release -p deve-proto-bench --features metrics"#;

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
    /// Digest of the patch and untracked-file archive applied to the clean
    /// baseline in the diagnostic image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_source_sha256: Option<String>,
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
    compiled_candidate: Option<&str>,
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
    if compiled_candidate != r.candidate_source_sha256.as_deref() {
        bad.push("the diagnostic source digest differs from the running binary".to_string());
    }
    if !r.clean && compiled_candidate.is_none() {
        bad.push("the build receipt's checkout was not clean".to_string());
    }
    if r.clean && compiled_candidate.is_some() {
        bad.push("a diagnostic overlay must have a diagnostic build receipt".to_string());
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
    check_build_for_run(path, false)
}

pub(super) fn check_build_for_run(path: &Path, allow_candidate: bool) -> BuildCheck {
    let receipt: Result<BuildReceipt, String> = std::fs::read(path)
        .map_err(|e| format!("{}: {e}", path.display()))
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", path.display())));
    let running = std::env::current_exe()
        .ok()
        .and_then(|p| sha256_file(&p).ok());
    let compiled = option_env!("DEVE_BUILD_COMMIT");
    let candidate = option_env!("DEVE_DIAGNOSTIC_SOURCE");
    let mut failures = build_failures(
        receipt.as_ref().map_err(String::as_str),
        running.as_deref(),
        compiled,
        running_profile(),
        candidate,
    );
    if candidate.is_some() && !allow_candidate {
        failures.push("a diagnostic source overlay cannot qualify for an official run".to_string());
    }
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
    let command = if super::production_requested(args)? {
        PRODUCTION_BUILD_COMMAND
    } else {
        BUILD_COMMAND
    };
    let out = PathBuf::from(
        args.get("out")
            .context("--mode build-receipt needs --out PATH")?,
    );
    let repo = PathBuf::from(args.get("repo").unwrap_or("."));
    let commit = option_env!("DEVE_BUILD_COMMIT").with_context(|| {
        format!("this binary was built without DEVE_BUILD_COMMIT: build it with `{command}`")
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
    let candidate = option_env!("DEVE_DIAGNOSTIC_SOURCE");
    if candidate.is_some() && !super::production_requested(args)? {
        bail!("diagnostic source overlays are for the production ledger");
    }
    let status = git(&["status", "--porcelain", "--untracked-files=all"])?;
    if !status.is_empty() && candidate.is_none() {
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
        clean: candidate.is_none(),
        candidate_source_sha256: candidate.map(str::to_string),
        rustc: tool("rustc"),
        cargo: tool("cargo"),
        profile: running_profile().to_string(),
        binary_path: exe.display().to_string(),
        binary_sha256: sha256_file(&exe)?,
        made_unix: now_utc().0,
        build_command: command.to_string(),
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

/// The files a run derives in its output directory, named from the run ID
/// alone (B6 third check 1): `<run-id>.<ext>`, never from `--out`, so their
/// length does not depend on the operator's file name.
pub const DERIVED_EXTS: [&str; 4] = ["raw.jsonl", "receipt.json", "receipt.tmp", "artifact.tmp"];

/// `<dir of out>/<run_id>.<ext>`.
pub fn derived(out: &Path, run_id: &str, ext: &str) -> PathBuf {
    parent_dir(out).join(format!("{run_id}.{ext}"))
}

/// The probe's names: as long as the longest derived name, padded.
fn probe_exts() -> (String, String) {
    let longest = DERIVED_EXTS.iter().map(|e| e.len()).max().unwrap_or(0);
    let pad = |s: &str| format!("{s}{}", "-".repeat(longest.saturating_sub(s.len())));
    (pad("probe"), pad("link"))
}

/// Probes the output directory before anything is used (B6 second delta
/// review 1, third check 1): it must exist; a file must be creatable,
/// linkable and removable in it under names as long as the longest derived
/// name ([`DERIVED_EXTS`]); and `out` itself must be creatable (it is
/// created and removed at once, never left behind). The raw results, the
/// receipt and the artifact are created there, and the artifact is
/// published by a hard link.
pub fn probe_out_dir(out: &Path, run_id: &str) -> Result<()> {
    let dir = parent_dir(out);
    if !dir.is_dir() {
        bail!(
            "the output directory {} does not exist: create it first (it holds the raw results, the receipt and the artifact)",
            dir.display()
        );
    }
    let (pe, le) = probe_exts();
    let (probe, link) = (derived(out, run_id, &pe), derived(out, run_id, &le));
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
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out)
        .with_context(|| format!("creating {} (the artifact's name)", out.display()))?;
    std::fs::remove_file(out).with_context(|| format!("removing {}", out.display()))?;
    harness::sync_parent(out)
}

/// The space reserved for the final receipt beyond the reserved one's own
/// size, bytes.
pub const RECEIPT_RESERVE_PAD: usize = 64 * 1024;

/// Reserves the receipt (B6 third check 2): `value` (the receipt with the
/// worker's fields not yet known, `phase = reserved`) is written in full
/// to the new file `tmp`, followed by [`RECEIPT_RESERVE_PAD`] bytes of
/// spaces, and synced with its directory, before the worker starts. The
/// final receipt is later written over it ([`finish_receipt`]).
pub fn reserve_receipt<T: Serialize>(tmp: &Path, value: &T) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    let pad = RECEIPT_RESERVE_PAD.max(bytes.len());
    bytes.resize(bytes.len() + pad, b' ');
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)
        .with_context(|| format!("reserving the receipt {}", tmp.display()))?;
    f.write_all(&bytes)
        .with_context(|| format!("reserving the receipt {}", tmp.display()))?;
    f.sync_all()?;
    harness::sync_parent(tmp)
}

/// Writes the final receipt over the reserved file `tmp` (in place, from
/// offset 0, then cut to its length), syncs it, renames it to `path`, and
/// syncs the directory: the final name only ever holds a whole receipt.
pub fn finish_receipt<T: Serialize>(tmp: &Path, path: &Path, value: &T) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .open(tmp)
        .with_context(|| format!("opening the reserved receipt {}", tmp.display()))?;
    f.write_all(&bytes)
        .with_context(|| format!("writing the receipt {}", tmp.display()))?;
    f.set_len(bytes.len() as u64)?;
    f.sync_all()?;
    drop(f);
    if path.exists() {
        bail!("{} exists", path.display());
    }
    std::fs::rename(tmp, path)
        .with_context(|| format!("renaming {} to {}", tmp.display(), path.display()))?;
    harness::sync_parent(path)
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
    /// [`RECEIPT_RESERVED`] while the worker runs (the worker's fields are
    /// placeholders), [`RECEIPT_FINAL`] once it has exited.
    pub phase: String,
    /// The keystroke interval's definition measured ([`harness::TIMING`]).
    pub timing: String,
    /// Its text ([`harness::KEYSTROKE_GATE`]).
    pub timing_definition: String,
    /// The run's role.
    pub role: Role,
    /// The run ID.
    pub run_id: String,
    /// When the launcher started, Unix seconds (wall clock): the run's
    /// start for the power window.
    pub launched_unix: u64,
    /// When the worker had exited and the launcher wrote the final
    /// receipt, Unix seconds (wall clock): the run's end for the power
    /// window.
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
    /// P2d's judging charge coefficients in events/scalars/links/fixed order;
    /// none since the store charges the heap (D106).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replica_charge_coefficients: Option<[u64; 4]>,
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
    /// Production setup evidence, separate from the measured worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_audit: Option<serde_json::Value>,
    /// Digest and length of the independent plan, fixed before worker spawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_plan: Option<(String, usize)>,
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
    /// The same, read once more just before the launcher closed the
    /// worker's stdin (B6 fourth check 6).
    pub exit_reading_before_close: Option<ExitReading>,
    /// How the worker ended.
    pub worker_exit: WorkerExit,
    /// The cgroup read as soon as the worker had exited (its `vm_*` fields
    /// are the launcher's own).
    pub cgroup_end: Final,
}

/// The measured container as `docker inspect` saw it from outside, after
/// it exited (B6 third check 2): the fields the report uses, from the
/// first element of the inspect output.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerState {
    /// The container's ID.
    pub id: Option<String>,
    /// Its name.
    pub name: Option<String>,
    /// Its image.
    pub image: Option<String>,
    /// Its platform.
    pub platform: Option<String>,
    /// `State.Status`.
    pub status: Option<String>,
    /// `State.OOMKilled`: Docker saw an OOM kill in the container.
    pub oom_killed: Option<bool>,
    /// `State.ExitCode`: the launcher's exit code.
    pub exit_code: Option<i64>,
    /// `State.Error`.
    pub error: Option<String>,
    /// `State.StartedAt`.
    pub started_at: Option<String>,
    /// `State.FinishedAt`.
    pub finished_at: Option<String>,
    /// `HostConfig.Memory`.
    pub memory: Option<i64>,
    /// `HostConfig.MemorySwap`.
    pub memory_swap: Option<i64>,
    /// `HostConfig.CpusetCpus`.
    pub cpuset_cpus: Option<String>,
}

impl ContainerState {
    /// The fields of `docker inspect` output (an array of one object, or
    /// the object).
    pub fn parse(text: &str) -> Result<Self> {
        let v: serde_json::Value = serde_json::from_str(text)?;
        let c = match &v {
            serde_json::Value::Array(a) => a.first().context("an empty docker inspect array")?,
            o => o,
        };
        let s = |p: &str| c.pointer(p).and_then(|x| x.as_str()).map(str::to_string);
        let i = |p: &str| c.pointer(p).and_then(serde_json::Value::as_i64);
        if i("/State/ExitCode").is_none()
            || c.pointer("/State/OOMKilled")
                .and_then(serde_json::Value::as_bool)
                .is_none()
        {
            bail!("no State.ExitCode or State.OOMKilled: not the state of an exited container");
        }
        Ok(Self {
            id: s("/Id"),
            name: s("/Name"),
            image: s("/Image"),
            platform: s("/Platform"),
            status: s("/State/Status"),
            oom_killed: c
                .pointer("/State/OOMKilled")
                .and_then(serde_json::Value::as_bool),
            exit_code: i("/State/ExitCode"),
            error: s("/State/Error"),
            started_at: s("/State/StartedAt"),
            finished_at: s("/State/FinishedAt"),
            memory: i("/HostConfig/Memory"),
            memory_swap: i("/HostConfig/MemorySwap"),
            cpuset_cpus: s("/HostConfig/CpusetCpus"),
        })
    }

    /// Why this is not the evidence of the run's exited container (B6 fifth
    /// check 2): its status is not `exited` (a snapshot of a running
    /// container), or its full ID is not the cidfile's.
    pub fn evidence_errors(&self, cid: Option<&str>) -> Vec<String> {
        let mut bad = Vec::new();
        if self.status.as_deref() != Some("exited") {
            bad.push(format!(
                "the container's state is {:?}, not \"exited\": not its final state",
                self.status
            ));
        }
        if let Some(cid) = cid
            && self.id.as_deref() != Some(cid)
        {
            bad.push(format!(
                "the container state is of {:?}, the cidfile names {cid}",
                self.id
            ));
        }
        bad
    }

    /// Where it disagrees with the receipt: the container is not the run's
    /// (its ID does not start with the hostname the launcher recorded,
    /// which Docker sets to the container's short ID), the launcher's exit
    /// code (0 when the worker exited 0, else 1), and an OOM kill Docker
    /// saw that the receipt's `oom_kill` delta does not show.
    pub fn disagreements(&self, rc: &RunReceipt) -> Vec<String> {
        let mut bad = Vec::new();
        let hostname = rc.host.get("hostname").and_then(serde_json::Value::as_str);
        match (self.id.as_deref(), hostname) {
            (Some(id), Some(h)) if !h.is_empty() && id.starts_with(h) => {}
            (id, h) => bad.push(format!(
                "the container {id:?} is not the run's: the launcher's hostname is {h:?}"
            )),
        }
        let want = if rc.worker_exit.code == Some(0) { 0 } else { 1 };
        if self.exit_code != Some(want) {
            bad.push(format!(
                "the container exited with {:?}, the receipt implies {want}",
                self.exit_code
            ));
        }
        let receipt_oom = harness::oom_attribution(
            &rc.worker_exit,
            rc.launch_cgroup.at_launch.oom_kill,
            rc.cgroup_end.oom_kill,
        )
        .delta
        .is_some_and(|d| d > 0);
        if self.oom_killed == Some(true) && !receipt_oom {
            bad.push(
                "Docker reports an OOM kill in the container that the receipt's oom_kill delta does not show"
                    .to_string(),
            );
        }
        bad
    }
}

/// The `pmset -g custom` readings an official run needs: before the setup
/// is consumed and after the run (B6 fifth check 3). Each must show
/// `lowpowermode 0` in both [`PMSET_PROFILES`], so a switch of power
/// source during the window cannot turn Low Power Mode on.
pub const PMSET_CUSTOM_FILES: [&str; 2] = ["pmset-custom-before.txt", "pmset-custom-after.txt"];

/// The window sampler's file (B6 fifth check, fix verification): one line
/// `<unix seconds> <lowpowermode>` from plain `pmset -g` (the effective
/// mode) every 10 s, from before the measured `docker run` to after the
/// post-run readings.
pub const PMSET_WINDOW_FILE: &str = "pmset-window.txt";

/// The longest gap allowed between two window samples, s: the sampler's
/// 10 s sleep plus the query's time.
pub const PMSET_WINDOW_MAX_GAP_S: u64 = 15;

/// The run's bounds on the host's clock (fix check of `3a172bbaf`): `date
/// +%s` immediately before the measured `docker run`, and immediately
/// after `docker wait` returns. The window samples are checked against
/// these, never against the receipt's times, which are the VM's clock.
pub const RUN_BOUND_FILES: [&str; 2] = ["run-start.txt", "run-end.txt"];

/// The operator's confirmation of the operating condition (fix check of
/// `3a172bbaf`): the file and the two lines it must hold, exactly.
pub const OPERATOR_CONFIRMATION_FILE: &str = "operator-confirmation.txt";
/// The lines [`OPERATOR_CONFIRMATION_FILE`] must hold.
pub const OPERATOR_CONFIRMATION_LINES: [&str; 2] = [
    "on-ac-power-throughout: yes",
    "no-power-mode-automation: yes",
];

/// Why the window samples (`text`, the sampler's file; `None` if missing)
/// do not show Low Power Mode off for the whole run from `start` to `end`
/// (Unix seconds, the receipt's launch and exit): every line must be
/// `<seconds> 0` exactly (a `1` is on; anything else is unknown), the
/// first sample at or before `start`, the last at or after `end`, and no
/// gap between consecutive samples over [`PMSET_WINDOW_MAX_GAP_S`].
pub fn window_failures(text: Option<&str>, start: u64, end: u64) -> Vec<String> {
    let Some(text) = text else {
        return vec![format!(
            "no {PMSET_WINDOW_FILE}: Low Power Mode during the window is unknown"
        )];
    };
    let mut bad = Vec::new();
    let mut times = Vec::new();
    for (n, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let f: Vec<&str> = line.split_whitespace().collect();
        let t = f.first().and_then(|t| t.parse::<u64>().ok());
        match (t, f.get(1).copied(), f.len()) {
            (Some(t), Some("0"), 2) => times.push(t),
            (Some(t), Some("1"), 2) => {
                times.push(t);
                bad.push(format!(
                    "Low Power Mode was on at {t} ({PMSET_WINDOW_FILE})"
                ));
            }
            _ => bad.push(format!(
                "{PMSET_WINDOW_FILE} line {}: {line:?} is not `<seconds> 0|1`: unknown",
                n + 1
            )),
        }
    }
    match (times.first(), times.last()) {
        (Some(&first), Some(&last)) => {
            if first > start {
                bad.push(format!(
                    "the window samples start at {first}, after the run's start at {start}"
                ));
            }
            if last < end {
                bad.push(format!(
                    "the window samples end at {last}, before the run's end at {end}"
                ));
            }
        }
        _ => bad.push(format!("{PMSET_WINDOW_FILE} holds no sample")),
    }
    for w in times.windows(2) {
        if w[1] < w[0] || w[1] - w[0] > PMSET_WINDOW_MAX_GAP_S {
            bad.push(format!(
                "a gap in the window samples from {} to {} (over {PMSET_WINDOW_MAX_GAP_S} s, or backwards)",
                w[0], w[1]
            ));
        }
    }
    bad
}

/// The power profiles of `pmset -g custom` that must both be checked.
pub const PMSET_PROFILES: [&str; 2] = ["Battery Power", "AC Power"];

/// `lowpowermode` per section of a `pmset -g` output: the section is the
/// last unindented line ending in `:` before it (`"Battery Power"`, `"AC
/// Power"`), or `""` before any (a plain `pmset -g`). Only an explicit
/// `0` or `1` is read; anything else is `None` (unknown).
pub fn pmset_low_power(text: &str) -> std::collections::BTreeMap<String, Option<bool>> {
    let mut out = std::collections::BTreeMap::new();
    let mut section = String::new();
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace)
            && let Some(s) = line.trim_end().strip_suffix(':')
        {
            section = s.to_string();
            continue;
        }
        let mut it = line.split_whitespace();
        if it.next() == Some("lowpowermode") {
            let v = match (it.next(), it.next()) {
                (Some("0"), None) => Some(false),
                (Some("1"), None) => Some(true),
                _ => None,
            };
            out.insert(section.clone(), v);
        }
    }
    out
}

/// What the operator recorded on the host around the run (B6 third check
/// 6, fourth check 4, fifth check 3–4), from `--host-evidence DIR`: each
/// regular file in `DIR` (not recursive, at most 1 MiB each, as text), and
/// Low Power Mode from every `pmset` output among them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HostEvidence {
    /// The directory.
    pub dir: String,
    /// File name to content.
    pub files: std::collections::BTreeMap<String, String>,
    /// Per file that holds a `pmset` output: `lowpowermode` per section
    /// ([`pmset_low_power`]); `None` where the value is not `0` or `1`.
    pub low_power_readings:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, Option<bool>>>,
    /// On if any reading is on; off if every reading is an explicit off;
    /// `None` otherwise (no reading, or an unknown one).
    pub low_power_mode: Option<bool>,
    /// The readings differ: the mode changed around the run.
    pub low_power_changed: bool,
}

impl HostEvidence {
    /// Reads `dir`.
    pub fn read(dir: &Path) -> Result<Self> {
        let mut files = std::collections::BTreeMap::new();
        for e in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let e = e?;
            if !e.file_type()?.is_file() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let bytes = std::fs::read(e.path())?;
            let text = if bytes.len() > 1 << 20 {
                format!("({} bytes, not recorded)", bytes.len())
            } else {
                String::from_utf8_lossy(&bytes).into_owned()
            };
            files.insert(name, text);
        }
        let low_power_readings: std::collections::BTreeMap<_, _> = files
            .iter()
            .map(|(name, t)| (name.clone(), pmset_low_power(t)))
            .filter(|(_, r)| !r.is_empty())
            .collect();
        let all: Vec<Option<bool>> = low_power_readings
            .values()
            .flat_map(|r| r.values().copied())
            .collect();
        let low_power_mode = if all.contains(&Some(true)) {
            Some(true)
        } else if !all.is_empty() && all.iter().all(|v| *v == Some(false)) {
            Some(false)
        } else {
            None
        };
        let low_power_changed = all.contains(&Some(true)) && all.contains(&Some(false));
        Ok(Self {
            dir: dir.display().to_string(),
            files,
            low_power_readings,
            low_power_mode,
            low_power_changed,
        })
    }

    /// Why the `pmset -g custom` output `file` does not show `lowpowermode
    /// 0` in both [`PMSET_PROFILES`].
    fn custom_failures(&self, file: &str) -> Vec<String> {
        let mut bad = Vec::new();
        for p in PMSET_PROFILES {
            match self.low_power_readings.get(file).and_then(|r| r.get(p)) {
                Some(Some(false)) => {}
                Some(Some(true)) => bad.push(format!("Low Power Mode is on for {p} ({file})")),
                Some(None) => bad.push(format!(
                    "the {p} lowpowermode in {file} is neither 0 nor 1: unknown"
                )),
                None => bad.push(format!(
                    "the host's Low Power Mode for {p} is unknown: no `pmset -g custom` reading in {file}"
                )),
            }
        }
        bad
    }

    /// Why the host evidence does not show Low Power Mode off for the
    /// whole run, for an official verdict: both profiles off in both
    /// `pmset -g custom` readings ([`PMSET_CUSTOM_FILES`]), no reading on
    /// or unknown anywhere, and no change.
    pub fn power_failures(&self) -> Vec<String> {
        let mut bad = Vec::new();
        for f in PMSET_CUSTOM_FILES {
            bad.extend(self.custom_failures(f));
        }
        for (f, r) in &self.low_power_readings {
            if PMSET_CUSTOM_FILES.contains(&f.as_str()) {
                continue;
            }
            for (s, v) in r {
                match v {
                    Some(false) => {}
                    Some(true) => bad.push(format!("Low Power Mode is on ({f} {s})")),
                    None => bad.push(format!("an unknown lowpowermode in {f} {s}")),
                }
            }
        }
        if self.low_power_changed {
            bad.push(format!(
                "the host's Low Power Mode changed around the run: {:?}",
                self.low_power_readings
            ));
        }
        bad
    }

    /// The run's bounds on the host's clock ([`RUN_BOUND_FILES`]), or why
    /// they are unknown.
    pub fn run_bounds(&self) -> std::result::Result<(u64, u64), Vec<String>> {
        let read = |f: &str| match self.files.get(f).map(|t| t.trim().parse::<u64>()) {
            Some(Ok(t)) => Ok(t),
            Some(Err(_)) => Err(format!(
                "{f} is not one Unix time: the run's bounds are unknown"
            )),
            None => Err(format!("no {f}: the run's bounds on the host are unknown")),
        };
        match (read(RUN_BOUND_FILES[0]), read(RUN_BOUND_FILES[1])) {
            (Ok(s), Ok(e)) if s <= e => Ok((s, e)),
            (Ok(s), Ok(e)) => Err(vec![format!(
                "the run ends at {e}, before its start at {s}"
            )]),
            (a, b) => Err([a.err(), b.err()].into_iter().flatten().collect()),
        }
    }

    /// Why the window samples do not show Low Power Mode off for the whole
    /// run, on the host's clock: the host bounds must be known
    /// ([`HostEvidence::run_bounds`]) and covered ([`window_failures`]).
    pub fn window_reasons(&self) -> Vec<String> {
        match self.run_bounds() {
            Ok((s, e)) => {
                window_failures(self.files.get(PMSET_WINDOW_FILE).map(String::as_str), s, e)
            }
            Err(why) => why,
        }
    }

    /// Why the operator's confirmation of the operating condition (AC
    /// power throughout, no power-mode automation) is missing.
    pub fn confirmation_failures(&self) -> Vec<String> {
        match self.files.get(OPERATOR_CONFIRMATION_FILE) {
            None => vec![format!(
                "no {OPERATOR_CONFIRMATION_FILE}: the operating condition (AC power, no power-mode automation) is not confirmed"
            )],
            Some(t) => OPERATOR_CONFIRMATION_LINES
                .iter()
                .filter(|l| !t.lines().any(|x| x.trim() == **l))
                .map(|l| format!("{OPERATOR_CONFIRMATION_FILE} does not confirm `{l}`"))
                .collect(),
        }
    }

    /// The host preflight (B6 fifth check 4), on the evidence taken before
    /// the setup is consumed: `pmset-custom-before.txt` shows
    /// `lowpowermode 0` in both profiles; `docker-context.json` is the
    /// `desktop-linux` context with a local socket endpoint (`unix://`);
    /// `docker-version.txt` has a `Server: Docker Desktop` section (the
    /// daemon answered).
    pub fn preflight_failures(&self) -> Vec<String> {
        let mut bad = self.custom_failures(PMSET_CUSTOM_FILES[0]);
        match self.files.get("docker-context.json") {
            None => bad.push("no docker-context.json".to_string()),
            Some(t) => {
                let v: Option<serde_json::Value> = serde_json::from_str(t).ok();
                let c = v.as_ref().and_then(|v| v.get(0));
                let name = c.and_then(|c| c.get("Name")).and_then(|x| x.as_str());
                let host = c
                    .and_then(|c| c.pointer("/Endpoints/docker/Host"))
                    .and_then(|x| x.as_str());
                if name != Some("desktop-linux") {
                    bad.push(format!(
                        "docker-context.json names {name:?}, not \"desktop-linux\""
                    ));
                }
                if !host.is_some_and(|h| h.starts_with("unix://")) {
                    bad.push(format!(
                        "docker-context.json's endpoint is {host:?}, not a local socket (unix://)"
                    ));
                }
            }
        }
        match self.files.get("docker-version.txt") {
            Some(t) if t.lines().any(|l| l.starts_with("Server: Docker Desktop")) => {}
            Some(_) => bad.push(
                "docker-version.txt has no `Server: Docker Desktop` section: the daemon did not answer, or is not Docker Desktop"
                    .to_string(),
            ),
            None => bad.push("no docker-version.txt".to_string()),
        }
        bad
    }
}

/// `spike2-run --mode host-preflight --host-evidence DIR` (B6 fifth check
/// 4): checks the host evidence taken before the run
/// ([`HostEvidence::preflight_failures`]), before the setup is consumed.
/// Exits non-zero, listing what fails.
pub fn cmd_host_preflight(args: &Args) -> Result<()> {
    let dir = args
        .get("host-evidence")
        .context("--mode host-preflight needs --host-evidence DIR")?;
    let h = HostEvidence::read(Path::new(dir))?;
    let bad = h.preflight_failures();
    if !bad.is_empty() {
        bail!(
            "the host preflight failed; do not start the run:\n- {}",
            bad.join("\n- ")
        );
    }
    println!("host preflight ok: {dir}");
    Ok(())
}
/// The schema of an infrastructure-failure artifact.
pub const INFRA_SCHEMA: &str = "deve-proto-bench/b6-spike2-infrastructure-failure/v1";

/// The artifact of a run whose receipt is missing or partial (B6 third
/// check 2): built from the container's state and whatever else exists.
/// It never carries a verdict.
#[derive(Clone, Debug, Serialize)]
pub struct InfraFailure {
    /// [`INFRA_SCHEMA`].
    pub schema: &'static str,
    /// Unix seconds.
    pub generated_unix: u64,
    /// UTC date.
    pub generated_utc_date: String,
    /// The declared run role, even when the worker could not seal.
    pub role: Role,
    /// Always false.
    pub complete: bool,
    /// What failed.
    pub failure: String,
    /// The receipt path looked for, and why it could not be used.
    pub receipt: serde_json::Value,
    /// The reserved receipt (`phase = reserved`), if one was found.
    pub reserved_receipt: Option<RunReceipt>,
    /// The container's state from outside, if given and valid.
    pub container_state: Option<ContainerState>,
    /// The host evidence, if given and readable.
    pub host_evidence: Option<HostEvidence>,
    /// Evidence that was given but could not be read or is not valid.
    pub evidence_errors: Vec<String>,
    /// The keystroke interval's definition this binary measures
    /// ([`harness::TIMING`]).
    pub timing: &'static str,
    /// Both gates: `not_evaluated`, with evidence of a breach as a
    /// diagnostic, and their definitions.
    pub gates: serde_json::Value,
}

/// Reads a receipt. The outer `Err` refuses it: a receipt of another
/// schema or timing (B6 fourth check 5), which this binary must not read
/// as its own. The inner `Err` is a missing, damaged or only reserved
/// receipt: an infrastructure failure.
fn read_receipt(path: &Path) -> Result<std::result::Result<RunReceipt, String>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => return Ok(Err(format!("{}: {e}", path.display()))),
    };
    let v: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(e) => return Ok(Err(format!("{}: {e}", path.display()))),
    };
    check_versions(&v).with_context(|| format!("refusing {}", path.display()))?;
    let r: RunReceipt = match serde_json::from_value(v) {
        Ok(r) => r,
        Err(e) => return Ok(Err(format!("{}: {e}", path.display()))),
    };
    if r.phase != RECEIPT_FINAL {
        return Ok(Err(format!(
            "{}: phase {}, not {RECEIPT_FINAL}",
            path.display(),
            r.phase
        )));
    }
    Ok(Ok(r))
}

/// A receipt this binary may read: [`RUN_RECEIPT_SCHEMA`] and the timing
/// it measures ([`harness::TIMING`]).
pub fn check_versions(v: &serde_json::Value) -> Result<()> {
    let schema = v.get("schema").and_then(serde_json::Value::as_str);
    if schema != Some(RUN_RECEIPT_SCHEMA) {
        bail!("receipt schema {schema:?}, this report reads {RUN_RECEIPT_SCHEMA}");
    }
    let timing = v.get("timing").and_then(serde_json::Value::as_str);
    if timing != Some(harness::TIMING) {
        bail!(
            "receipt timing {timing:?}, this report knows only {:?}",
            harness::TIMING
        );
    }
    Ok(())
}

/// `spike2-report --receipt PATH [--raw PATH] [--out PATH]
/// [--container-state PATH] [--cid PATH] [--host-evidence DIR]` (also
/// `spike2-run --mode report ...`): the artifact from a run receipt and its raw results (by
/// default the paths the receipt names), published to `--out` (by default
/// the receipt's), which must not exist. `--container-state` is the
/// measured container's `docker inspect` output; `--host-evidence` a
/// directory of what the operator recorded on the host. If the receipt is
/// missing or partial, an infrastructure-failure artifact is built instead
/// (it then needs `--out`), from the container state, the reserved receipt
/// (`<run-id>.receipt.tmp` beside it) and the host evidence. Exits non-zero,
/// after writing the artifact, if the run did not complete or a
/// correctness check failed.
pub fn cmd_report(args: &Args) -> Result<()> {
    let receipt_path = PathBuf::from(
        args.get("receipt")
            .context("the report needs --receipt PATH")?,
    );
    // Evidence given but unreadable or invalid is recorded, never a reason
    // to stop before the receipt is read (B6 fourth check 2).
    let mut evidence_errors = Vec::new();
    let container_state = args.get("container-state").and_then(|p| {
        std::fs::read_to_string(p)
            .map_err(anyhow::Error::from)
            .and_then(|t| ContainerState::parse(&t))
            .map_err(|e| evidence_errors.push(format!("--container-state {p}: {e:#}")))
            .ok()
    });
    let host_evidence = args.get("host-evidence").and_then(|d| {
        HostEvidence::read(Path::new(d))
            .map_err(|e| evidence_errors.push(format!("--host-evidence {d}: {e:#}")))
            .ok()
    });
    // The container's full ID from the cidfile `docker run` wrote.
    let cid = args.get("cid").and_then(|p| {
        match std::fs::read_to_string(p).map(|s| s.trim().to_string()) {
            Ok(s) if !s.is_empty() => Some(s),
            Ok(_) => {
                evidence_errors.push(format!("--cid {p}: empty"));
                None
            }
            Err(e) => {
                evidence_errors.push(format!("--cid {p}: {e}"));
                None
            }
        }
    });
    if let Some(c) = &container_state {
        evidence_errors.extend(c.evidence_errors(cid.as_deref()));
    }
    let receipt = match read_receipt(&receipt_path)? {
        Ok(r) => r,
        Err(why) => {
            return infra_failure(
                args,
                &receipt_path,
                why,
                container_state,
                host_evidence,
                evidence_errors,
            );
        }
    };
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
        container_state,
        host_evidence,
        evidence_errors,
        cid,
        receipt,
    };
    let params = launch.receipt.params.clone();
    let meta = launch.receipt.meta.clone();
    let production = launch.receipt.request_plan.is_some();
    let role = launch.receipt.role;
    if production && !cfg!(feature = "metrics") {
        bail!("reporting a production run requires --features metrics");
    }
    let art = harness::assemble(&params, &meta, raw.unwrap_or_default(), launch);
    harness::publish(&out, &run_id, &art)?;
    eprintln!("[report] wrote {}", out.display());
    if !art.complete {
        bail!("the run did not complete: {:?}", art.failure);
    }
    if !art.correctness.passed {
        bail!("a correctness check failed (see `correctness` in the artifact)");
    }
    if production
        && (role == Role::Official || art.plan_defaults)
        && art.production["validity"] == "invalid"
    {
        bail!("the production run was ineligible (see `eligibility` in the artifact)");
    }
    Ok(())
}

/// The infrastructure-failure artifact (see [`cmd_report`]).
fn infra_failure(
    args: &Args,
    receipt_path: &Path,
    why: String,
    container_state: Option<ContainerState>,
    host_evidence: Option<HostEvidence>,
    evidence_errors: Vec<String>,
) -> Result<()> {
    let out = PathBuf::from(args.get("out").with_context(|| {
        format!("the receipt cannot be used ({why}): an infrastructure-failure artifact needs --out PATH")
    })?);
    if out.exists() {
        bail!(
            "{} exists: every report publishes a new artifact",
            out.display()
        );
    }
    // The reserved receipt beside a final name that is missing.
    let reserved_path = receipt_path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".receipt.json"))
        .map(|id| receipt_path.with_file_name(format!("{id}.receipt.tmp")));
    let reserved: Option<RunReceipt> = [Some(receipt_path.to_path_buf()), reserved_path]
        .into_iter()
        .flatten()
        .find_map(|p| {
            std::fs::read(&p)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
        });
    if container_state.is_none() && reserved.is_none() && evidence_errors.is_empty() {
        bail!(
            "the receipt cannot be used ({why}), and there is no container state (--container-state) or reserved receipt to report from"
        );
    }
    let mut breaches = Vec::new();
    if container_state.as_ref().and_then(|c| c.oom_killed) == Some(true) {
        breaches.push("Docker reports an OOM kill in the container (State.OOMKilled)".to_string());
    }
    let reason = format!("no usable receipt ({why}): an infrastructure failure, never a verdict");
    let gate = |name: &str, definition: &str| {
        serde_json::json!({
            "gate": name,
            "definition": definition,
            "verdict": "not_evaluated",
            "reasons": [reason],
            "diagnostic_breaches": breaches,
        })
    };
    let run_id = reserved
        .as_ref()
        .map_or_else(|| "unknown".to_string(), |r| r.run_id.clone());
    let (unix, date) = now_utc();
    let role = reserved
        .as_ref()
        .map_or_else(|| Role::of(args), |r| Ok(r.role))?;
    let art = InfraFailure {
        schema: INFRA_SCHEMA,
        generated_unix: unix,
        generated_utc_date: date,
        role,
        complete: false,
        failure: reason.clone(),
        receipt: serde_json::json!({"path": receipt_path.display().to_string(), "error": why}),
        reserved_receipt: reserved,
        container_state,
        host_evidence,
        evidence_errors,
        timing: harness::TIMING,
        gates: serde_json::json!({
            "keystroke_materialization_p95": gate("keystroke_materialization_p95", harness::KEYSTROKE_GATE),
            "whole_process_peak": gate("whole_process_peak", harness::MEMORY_GATE),
        }),
    };
    harness::publish(&out, &run_id, &art)?;
    eprintln!(
        "[report] wrote the infrastructure-failure artifact {}",
        out.display()
    );
    bail!("{reason}")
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
            candidate_source_sha256: None,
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
            build_failures(Ok(r), sha, commit, p, None)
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
            build_failures(Err("missing"), Some(&sha), Some("c0ffee"), "release", None).len(),
            1
        );
        let source = "cd".repeat(32);
        let candidate = BuildReceipt {
            candidate_source_sha256: Some(source.clone()),
            ..dirty
        };
        let check_candidate = |compiled| {
            build_failures(
                Ok(&candidate),
                Some(&sha),
                Some("c0ffee"),
                "release",
                compiled,
            )
        };
        assert!(check_candidate(Some(&source)).is_empty());
        assert!(!check_candidate(Some(&sha)).is_empty());
        assert!(!check_candidate(None).is_empty());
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
        assert!(
            left.is_empty(),
            "the probe files and the out probe are removed"
        );
        // The probe's names are as long as the longest derived name.
        let (pe, le) = probe_exts();
        let longest = DERIVED_EXTS.iter().map(|e| e.len()).max().unwrap();
        assert_eq!((pe.len(), le.len()), (longest, longest));
        assert_eq!(
            derived(&out, "r1", "raw.jsonl"),
            out.parent().unwrap().join("r1.raw.jsonl"),
            "derived from the run ID, not from --out"
        );
        // An existing --out is refused by the probe too.
        std::fs::write(&out, b"x").unwrap();
        assert!(probe_out_dir(&out, "r2").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_receipt_is_reserved_then_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("deve-b6-reserve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (tmp, fin) = (dir.join("r.receipt.tmp"), dir.join("r.receipt.json"));
        let big = serde_json::json!({"phase": "reserved", "x": "a".repeat(1000)});
        reserve_receipt(&tmp, &big).unwrap();
        let reserved = std::fs::metadata(&tmp).unwrap().len();
        assert!(reserved >= (RECEIPT_RESERVE_PAD + 1000) as u64);
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&tmp).unwrap()).unwrap();
        assert_eq!(v["phase"], "reserved", "padding is JSON whitespace");
        assert!(reserve_receipt(&tmp, &big).is_err(), "never over a file");
        let small = serde_json::json!({"phase": "final"});
        finish_receipt(&tmp, &fin, &small).unwrap();
        assert!(!tmp.exists());
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&fin).unwrap()).unwrap();
        assert_eq!(
            v, small,
            "cut to its length, no leftover of the reserved one"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn container_state_and_host_evidence_are_read() {
        let c = ContainerState::parse(
            r#"[{"Id":"c0","State":{"Status":"exited","OOMKilled":false,"ExitCode":0,"FinishedAt":"t"},"HostConfig":{"Memory":768000000,"CpusetCpus":"0,1"}}]"#,
        )
        .unwrap();
        assert_eq!(c.exit_code, Some(0));
        assert_eq!(c.oom_killed, Some(false));
        assert_eq!(c.cpuset_cpus.as_deref(), Some("0,1"));
        assert_eq!(c.finished_at.as_deref(), Some("t"));
        assert!(c.evidence_errors(Some("c0")).is_empty());
        assert_eq!(c.evidence_errors(Some("c1")).len(), 1, "another cidfile");
        // The reviewer's snapshot (fifth check 2): a running container
        // passes the type checks, never the status check.
        let running = ContainerState::parse(
            r#"[{"Id":"c0","State":{"Status":"running","OOMKilled":false,"ExitCode":0}}]"#,
        )
        .unwrap();
        assert_eq!(running.evidence_errors(Some("c0")).len(), 1);
        assert!(ContainerState::parse("[]").is_err());
        assert!(ContainerState::parse("").is_err());
        assert!(
            ContainerState::parse(r#"[{"Id":"c0","State":{"ExitCode":0}}]"#).is_err(),
            "no OOMKilled: not an exited container's state"
        );
    }

    /// `pmset -g custom` as this Mac prints it (abridged).
    fn custom(battery: &str, ac: &str) -> String {
        format!(
            "Battery Power:\n Sleep On Power Button 1\n lowpowermode         {battery}\n standby              1\nAC Power:\n Sleep On Power Button 1\n lowpowermode         {ac}\n sleep                0\n"
        )
    }

    #[test]
    fn pmset_readings_are_explicit_and_per_profile() {
        let r = pmset_low_power(&custom("0", "1"));
        assert_eq!(r.get("Battery Power"), Some(&Some(false)));
        assert_eq!(r.get("AC Power"), Some(&Some(true)));
        // Only an explicit 0 or 1 is read.
        for odd in ["", "2", "off", "0 0"] {
            let r = pmset_low_power(&format!("AC Power:\n lowpowermode {odd}\n"));
            assert_eq!(r.get("AC Power"), Some(&None), "{odd:?}");
        }
        // A plain `pmset -g`: no section.
        let r =
            pmset_low_power("System-wide power settings:\nCurrently in use:\n lowpowermode 0\n");
        assert_eq!(r.get("Currently in use"), Some(&Some(false)));
        // No reading at all (the restricted session's output).
        assert!(pmset_low_power("System-wide power settings:\n SleepDisabled 0\n").is_empty());
    }

    #[test]
    fn host_evidence_covers_both_profiles_at_both_ends() {
        let dir = std::env::temp_dir().join(format!("deve-b6-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let h = HostEvidence::read(&dir).unwrap();
        assert_eq!(h.low_power_mode, None);
        assert_eq!(h.power_failures().len(), 4, "two profiles, two ends");
        let [before, after] = PMSET_CUSTOM_FILES;
        std::fs::write(dir.join(before), custom("0", "0")).unwrap();
        std::fs::write(dir.join(after), custom("0", "0")).unwrap();
        let h = HostEvidence::read(&dir).unwrap();
        assert!(h.power_failures().is_empty(), "{:?}", h.power_failures());
        assert_eq!(h.low_power_mode, Some(false));
        // The reviewer's case (fifth check 3): AC off, battery on. Two
        // plain readings on AC would both say 0; the profiles do not.
        std::fs::write(dir.join(before), custom("1", "0")).unwrap();
        let h = HostEvidence::read(&dir).unwrap();
        let bad = h.power_failures();
        assert!(
            bad.iter()
                .any(|b| b.contains("Battery Power") && b.contains(before)),
            "{bad:?}"
        );
        assert!(h.low_power_changed);
        // An unknown value is a failure, never a pass.
        std::fs::write(dir.join(before), custom("0", "x")).unwrap();
        assert!(
            !HostEvidence::read(&dir)
                .unwrap()
                .power_failures()
                .is_empty()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_power_window_must_cover_the_run_with_zeros() {
        let (start, end) = (1_000, 1_100);
        let samples = |vals: &[(u64, &str)]| {
            vals.iter()
                .map(|(t, v)| format!("{t} {v}\n"))
                .collect::<String>()
        };
        let ok: Vec<(u64, &str)> = (0..13).map(|i| (995 + 10 * i, "0")).collect();
        assert_eq!(*ok.last().unwrap(), (1_115, "0"));
        let f = |t: &str| window_failures(Some(t), start, end);
        assert!(f(&samples(&ok)).is_empty(), "{:?}", f(&samples(&ok)));
        // A single `1` mid-window.
        let mut on = ok.clone();
        on[5].1 = "1";
        assert_eq!(f(&samples(&on)).len(), 1);
        // A gap: 15 s is fine, 16 s is not.
        let mut gap = ok.clone();
        gap[5].0 += 5;
        assert!(
            f(&samples(&gap)).is_empty(),
            "15 s: {:?}",
            f(&samples(&gap))
        );
        gap[5].0 += 1;
        assert_eq!(f(&samples(&gap)).len(), 1, "16 s: {:?}", f(&samples(&gap)));
        // A late start, an early stop.
        assert_eq!(f(&samples(&ok[1..])).len(), 1, "late start");
        assert_eq!(f(&samples(&ok[..ok.len() - 2])).len(), 1, "early stop");
        // Unparseable lines are unknown: no value (an empty `awk` output),
        // another value, a bad time.
        for line in ["1040 ", "1040 2", "1040 0 0", "x 0", "1040 off"] {
            let mut t = samples(&ok);
            t.push_str(line);
            t.push('\n');
            let bad = f(&t);
            assert!(
                bad.iter().any(|b| b.contains("unknown")),
                "{line:?}: {bad:?}"
            );
        }
        // A missing or empty file.
        assert_eq!(window_failures(None, start, end).len(), 1);
        assert_eq!(f("").len(), 1);
    }

    #[test]
    fn the_window_is_checked_against_the_host_bounds() {
        let dir = std::env::temp_dir().join(format!("deve-b6-bounds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let reasons = || HostEvidence::read(&dir).unwrap().window_reasons();
        // Samples every 10 s from 1000 to 1100.
        let window: String = (0..=10)
            .map(|i| format!("{} 0\n", 1_000 + 10 * i))
            .collect();
        std::fs::write(dir.join(PMSET_WINDOW_FILE), &window).unwrap();
        // Missing host bounds: ineligible.
        assert_eq!(reasons().len(), 2, "{:?}", reasons());
        std::fs::write(dir.join(RUN_BOUND_FILES[0]), "1000\n").unwrap();
        assert_eq!(reasons().len(), 1, "{:?}", reasons());
        // Covered by the host bounds: fine (whatever the VM's clock said).
        std::fs::write(dir.join(RUN_BOUND_FILES[1]), "1100\n").unwrap();
        assert!(reasons().is_empty(), "{:?}", reasons());
        // Not covered: the run ended on the host after the last sample.
        std::fs::write(dir.join(RUN_BOUND_FILES[1]), "1101\n").unwrap();
        assert_eq!(reasons().len(), 1, "{:?}", reasons());
        // Bounds that do not parse, or run backwards.
        std::fs::write(dir.join(RUN_BOUND_FILES[1]), "soon\n").unwrap();
        assert_eq!(reasons().len(), 1);
        std::fs::write(dir.join(RUN_BOUND_FILES[1]), "999\n").unwrap();
        assert_eq!(reasons().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_operator_must_confirm_the_operating_condition() {
        let dir = std::env::temp_dir().join(format!("deve-b6-confirm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fails = || HostEvidence::read(&dir).unwrap().confirmation_failures();
        assert_eq!(fails().len(), 1, "missing");
        std::fs::write(
            dir.join(OPERATOR_CONFIRMATION_FILE),
            "on-ac-power-throughout: yes\n",
        )
        .unwrap();
        assert_eq!(fails().len(), 1, "half");
        std::fs::write(
            dir.join(OPERATOR_CONFIRMATION_FILE),
            OPERATOR_CONFIRMATION_LINES.join("\n"),
        )
        .unwrap();
        assert!(fails().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_host_preflight_checks_power_context_and_server() {
        let dir = std::env::temp_dir().join(format!("deve-b6-hostpre-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fails = || HostEvidence::read(&dir).unwrap().preflight_failures();
        assert_eq!(fails().len(), 4, "{:?}", fails());
        std::fs::write(dir.join(PMSET_CUSTOM_FILES[0]), custom("0", "0")).unwrap();
        std::fs::write(
            dir.join("docker-context.json"),
            r#"[{"Name":"desktop-linux","Endpoints":{"docker":{"Host":"unix:///Users/x/.docker/run/docker.sock"}}}]"#,
        )
        .unwrap();
        // The client answered, the daemon did not: no server section.
        std::fs::write(dir.join("docker-version.txt"), "Client:\n Version: 29\n").unwrap();
        assert_eq!(fails().len(), 1, "{:?}", fails());
        std::fs::write(
            dir.join("docker-version.txt"),
            "Client:\n Version: 29\n\nServer: Docker Desktop 4.50.0 (1)\n Engine:\n",
        )
        .unwrap();
        assert!(fails().is_empty(), "{:?}", fails());
        // Another context, or a remote endpoint.
        std::fs::write(
            dir.join("docker-context.json"),
            r#"[{"Name":"colima","Endpoints":{"docker":{"Host":"tcp://10.0.0.2:2375"}}}]"#,
        )
        .unwrap();
        assert_eq!(fails().len(), 2, "{:?}", fails());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
