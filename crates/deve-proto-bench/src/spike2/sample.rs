//! Memory sampling for `spike2-run` (`docs/work/1b-b6.md`, "Whole-process
//! peak"): the process's own cgroup v2 files on Linux, `VmRSS` and `VmHWM`,
//! and the counting allocator. Off Linux every cgroup and `/proc` value is
//! `null`.

use crate::measure::heap_sample;
use serde::Serialize;
use std::path::PathBuf;

/// The process's cgroup v2 path as `/proc/self/cgroup` shows it (the
/// `0::<path>` line). In a container with its own cgroup namespace (Docker)
/// it is `/`; in a systemd scope it is the scope's path. `None` off Linux or
/// without cgroup v2.
pub fn cgroup_path() -> Option<String> {
    cgroup_path_in("/proc/self/cgroup")
}

/// Another process's cgroup v2 path, from `/proc/<pid>/cgroup`, as the
/// launcher reads the worker's from outside (Linux; `None` elsewhere).
pub fn cgroup_path_of(pid: u32) -> Option<String> {
    cgroup_path_in(&format!("/proc/{pid}/cgroup"))
}

fn cgroup_path_in(file: &str) -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let text = std::fs::read_to_string(file).ok()?;
    let path = text.lines().find_map(|l| l.strip_prefix("0::"))?;
    Some(path.trim().to_string())
}

/// The process's cgroup v2 directory: [`cgroup_path`] under
/// `/sys/fs/cgroup`, which in a cgroup namespace is the namespace's root.
pub fn cgroup_dir() -> Option<PathBuf> {
    let path = cgroup_path()?;
    let dir = PathBuf::from("/sys/fs/cgroup").join(path.trim_start_matches('/'));
    dir.join("memory.current").exists().then_some(dir)
}

/// A process's `VmHWM` and `VmRSS`, bytes, from `/proc/<pid>/status`
/// (Linux; `(None, None)` elsewhere).
pub fn proc_memory(pid: u32) -> (Option<u64>, Option<u64>) {
    if !cfg!(target_os = "linux") {
        return (None, None);
    }
    let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
        return (None, None);
    };
    parse_proc_memory(&text)
}

/// Parse Linux resident peak and current bytes from a proc status snapshot.
pub fn parse_proc_memory(text: &str) -> (Option<u64>, Option<u64>) {
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|r| r.trim().strip_suffix("kB"))
            .and_then(|v| v.trim().parse::<u64>().ok())
            .and_then(|k| k.checked_mul(1024))
    };
    (field("VmHWM:"), field("VmRSS:"))
}

fn read(dir: &Option<PathBuf>, file: &str) -> Option<String> {
    std::fs::read_to_string(dir.as_ref()?.join(file)).ok()
}

/// A single-number cgroup file; `max` reads as `u64::MAX`.
fn number(dir: &Option<PathBuf>, file: &str) -> Option<u64> {
    let s = read(dir, file)?;
    let s = s.trim();
    if s == "max" {
        Some(u64::MAX)
    } else {
        s.parse().ok()
    }
}

/// A `key value` cgroup file (`memory.events`, `memory.stat`).
fn keyed(dir: &Option<PathBuf>, file: &str, key: &str) -> Option<u64> {
    read(dir, file)?.lines().find_map(|l| {
        let (k, v) = l.split_once(' ')?;
        (k == key).then(|| v.trim().parse().ok()).flatten()
    })
}

/// One sample, taken once a second.
#[derive(Clone, Debug, Serialize, serde::Deserialize)]
pub struct Sample {
    /// Seconds since the run's start.
    pub t_s: f64,
    /// `VmRSS`, bytes.
    pub vm_rss_bytes: Option<u64>,
    /// The counting allocator's live bytes.
    pub heap_live_bytes: u64,
    /// The cgroup's `memory.current`.
    pub cgroup_current_bytes: Option<u64>,
    /// The cgroup's `memory.swap.current`.
    pub cgroup_swap_bytes: Option<u64>,
}

/// Takes a [`Sample`].
pub fn sample(dir: &Option<PathBuf>, t_s: f64) -> Sample {
    let h = heap_sample();
    Sample {
        t_s,
        vm_rss_bytes: h.vm_rss_kb.map(|k| k * 1024),
        heap_live_bytes: h.live_bytes,
        cgroup_current_bytes: number(dir, "memory.current"),
        cgroup_swap_bytes: number(dir, "memory.swap.current"),
    }
}

/// The cgroup and process memory at the end of the run.
#[derive(Clone, Debug, Serialize, serde::Deserialize)]
pub struct Final {
    /// The cgroup directory, if any.
    pub cgroup: Option<String>,
    /// `memory.max` (`u64::MAX` for `max`).
    pub memory_max: Option<u64>,
    /// `memory.swap.max`.
    pub memory_swap_max: Option<u64>,
    /// `memory.peak`: includes the page cache of redb's reads (not gating).
    pub memory_peak: Option<u64>,
    /// `memory.current`.
    pub memory_current: Option<u64>,
    /// `memory.swap.current`.
    pub memory_swap_current: Option<u64>,
    /// `memory.swap.peak`, where the kernel has it.
    pub memory_swap_peak: Option<u64>,
    /// `memory.events`: `oom_kill`.
    pub oom_kill: Option<u64>,
    /// `memory.events`: `oom`.
    pub oom: Option<u64>,
    /// `memory.events`: `max`.
    pub max_events: Option<u64>,
    /// `memory.stat`: `anon`.
    pub stat_anon: Option<u64>,
    /// `memory.stat`: `file`.
    pub stat_file: Option<u64>,
    /// `VmHWM`, bytes: the process's resident peak.
    pub vm_hwm_bytes: Option<u64>,
    /// `VmRSS`, bytes.
    pub vm_rss_bytes: Option<u64>,
}

/// Reads [`Final`].
pub fn final_sample(dir: &Option<PathBuf>) -> Final {
    let h = heap_sample();
    Final {
        cgroup: dir.as_ref().map(|d| d.display().to_string()),
        memory_max: number(dir, "memory.max"),
        memory_swap_max: number(dir, "memory.swap.max"),
        memory_peak: number(dir, "memory.peak"),
        memory_current: number(dir, "memory.current"),
        memory_swap_current: number(dir, "memory.swap.current"),
        memory_swap_peak: number(dir, "memory.swap.peak"),
        oom_kill: keyed(dir, "memory.events", "oom_kill"),
        oom: keyed(dir, "memory.events", "oom"),
        max_events: keyed(dir, "memory.events", "max"),
        stat_anon: keyed(dir, "memory.stat", "anon"),
        stat_file: keyed(dir, "memory.stat", "file"),
        vm_hwm_bytes: h.vm_hwm_kb.map(|k| k * 1024),
        vm_rss_bytes: h.vm_rss_kb.map(|k| k * 1024),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cgroup_files_parse() {
        let dir = std::env::temp_dir().join(format!("deve-b6-cgroup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("memory.max"), "max\n").unwrap();
        std::fs::write(dir.join("memory.current"), "123456\n").unwrap();
        std::fs::write(dir.join("memory.swap.max"), "0\n").unwrap();
        std::fs::write(
            dir.join("memory.events"),
            "low 0\nhigh 0\nmax 2\noom 1\noom_kill 0\noom_group_kill 0\n",
        )
        .unwrap();
        std::fs::write(dir.join("memory.stat"), "anon 4096\nfile 8192\nkernel 1\n").unwrap();
        let d = Some(dir.clone());
        assert_eq!(number(&d, "memory.max"), Some(u64::MAX));
        assert_eq!(number(&d, "memory.current"), Some(123_456));
        assert_eq!(number(&d, "memory.swap.max"), Some(0));
        assert_eq!(
            number(&d, "memory.peak"),
            None,
            "a missing file reads as None"
        );
        assert_eq!(keyed(&d, "memory.events", "oom_kill"), Some(0));
        assert_eq!(keyed(&d, "memory.events", "oom"), Some(1));
        assert_eq!(keyed(&d, "memory.events", "max"), Some(2));
        assert_eq!(keyed(&d, "memory.stat", "file"), Some(8192));
        assert_eq!(keyed(&d, "memory.stat", "anon"), Some(4096));
        assert_eq!(number(&None, "memory.max"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
