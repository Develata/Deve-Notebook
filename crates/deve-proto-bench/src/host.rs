//! Facts about the machine and the build, recorded in every artifact. Every
//! lookup tolerates failure and yields `None`.

use serde::{Deserialize, Serialize};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// The machine a run happened on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostInfo {
    /// `hostname`.
    pub hostname: Option<String>,
    /// `std::env::consts::OS`.
    pub os: String,
    /// `uname -sr`.
    pub os_version: Option<String>,
    /// `std::env::consts::ARCH`.
    pub arch: String,
    /// CPU model: `sysctl -n machdep.cpu.brand_string` on macOS, the first
    /// `model name` of `/proc/cpuinfo` on Linux.
    pub cpu_model: Option<String>,
}

/// The source tree a run was built from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildInfo {
    /// `git rev-parse HEAD` in the current directory.
    pub git_commit: Option<String>,
    /// Whether tracked files under `crates/`, `Cargo.toml`, `Cargo.lock` or
    /// `rust-toolchain.toml` differed from `HEAD` (untracked files such as
    /// the artifacts themselves are ignored).
    pub git_source_dirty: Option<bool>,
    /// `rustc -V`.
    pub rustc: Option<String>,
    /// `release` unless `debug_assertions` were on in this build.
    pub profile: String,
    /// The commit the operator compiled in at build time
    /// (`DEVE_BUILD_COMMIT`); `None` if it was not set. B6's official run
    /// requires it to equal `git_commit`.
    #[serde(default)]
    pub build_commit: Option<String>,
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn cpu_model() -> Option<String> {
    if cfg!(target_os = "macos") {
        run("sysctl", &["-n", "machdep.cpu.brand_string"])
    } else if cfg!(target_os = "linux") {
        let text = std::fs::read_to_string("/proc/cpuinfo").ok()?;
        text.lines()
            .find(|l| l.starts_with("model name"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_string())
    } else {
        None
    }
}

/// Collects [`HostInfo`].
pub fn host_info() -> HostInfo {
    HostInfo {
        hostname: run("hostname", &[]),
        os: std::env::consts::OS.to_string(),
        os_version: run("uname", &["-sr"]),
        arch: std::env::consts::ARCH.to_string(),
        cpu_model: cpu_model(),
    }
}

/// Collects [`BuildInfo`].
pub fn build_info() -> BuildInfo {
    let dirty = Command::new("git")
        .args([
            "status",
            "--porcelain",
            "--untracked-files=no",
            "--",
            "crates",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| !o.stdout.is_empty());
    BuildInfo {
        git_commit: run("git", &["rev-parse", "HEAD"]),
        git_source_dirty: dirty,
        rustc: run("rustc", &["-V"]),
        profile: if cfg!(debug_assertions) {
            "debug".to_string()
        } else {
            "release".to_string()
        },
        build_commit: option_env!("DEVE_BUILD_COMMIT").map(str::to_string),
    }
}

/// Current UTC time as `(unix seconds, "YYYY-MM-DD")`.
pub fn now_utc() -> (u64, String) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    (secs, civil_date(secs))
}

/// `YYYY-MM-DD` of a Unix timestamp (proleptic Gregorian, UTC; Hinnant's
/// `civil_from_days`).
pub fn civil_date(secs: u64) -> String {
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}
