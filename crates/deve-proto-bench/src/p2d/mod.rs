//! Standalone P2d-3 measurements.

mod anchor;
mod fixture;
mod records;
mod redb_header;
mod redb_pages;
#[cfg(feature = "measurement-fixtures")]
mod replicas;
mod s3;
mod store_cut;
mod writes;

use crate::args::Args;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

fn required<'a>(args: &'a Args, option: &str) -> Result<&'a Path> {
    Ok(Path::new(
        args.get(option)
            .with_context(|| format!("--{option} required"))?,
    ))
}

fn machine_command(command: &str, args: &[&str]) -> Option<String> {
    let result = Command::new(command).args(args).output().ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).trim().into())
}

fn machine() -> Result<Value> {
    option_env!("DEVE_BUILD_COMMIT")
        .context("build P2d measurements with DEVE_BUILD_COMMIT (see README)")?;
    Ok(json!({
        "os": machine_command("uname", &["-a"]),
        "hardware": machine_command("sysctl", &["-n", "machdep.cpu.brand_string"])
            .or_else(|| machine_command("uname", &["-m"])),
        "uptime_before": machine_command("uptime", &[]),
        "toolchain": env!("DEVE_P2D_RUSTC"),
        "profile": env!("DEVE_P2D_PROFILE"),
        "source":source_identity(),
        "role": if cfg!(target_os = "macos") { "shared Mac diagnostic" } else { "standalone container measurement" },
    }))
}

pub(crate) fn source_identity() -> Value {
    json!({
        "commit":option_env!("DEVE_BUILD_COMMIT"),
        "working_tree_diff_sha256":option_env!("DEVE_DIAGNOSTIC_SOURCE"),
    })
}

fn ns(value: Duration) -> u64 {
    value.as_nanos() as u64
}

fn distribution(samples: &[u64]) -> Value {
    let Some(s) = crate::stats::percentiles(samples) else {
        return Value::Null;
    };
    json!({"count": s.count, "p50": s.p50_ns, "p95": s.p95_ns, "p99": s.p99_ns, "max": s.max_ns,
        "sum": s.sum_ns, "mean": s.sum_ns as f64 / s.count as f64})
}

/// Runs one measurement and prints its evidence as JSON.
pub fn cmd(name: &str, raw: &[String]) -> Result<()> {
    let args = Args::parse(raw, &[])?;
    if name == "p2d-k6-hold" {
        return store_cut::hold(&args);
    }
    let machine = machine()?;
    let validity = match args.get("run-validity") {
        Some(verdict @ ("valid" | "invalid")) => Some(verdict),
        None => None,
        Some(_) => bail!("--run-validity must be valid or invalid"),
    };
    let mut result = match name {
        "p2d-m1" => records::m1(&args)?,
        "p2d-m1-shape" => records::m1_shape(&args)?,
        "p2d-m3" => records::m3(&args)?,
        "p2d-m5-cold" => store_cut::m5(&args)?,
        "p2d-m6" => anchor::run(&args)?,
        "p2d-m7" => writes::run(&args)?,
        #[cfg(feature = "measurement-fixtures")]
        "p2d-m2" => replicas::m2(&args)?,
        #[cfg(feature = "measurement-fixtures")]
        "p2d-h4" => replicas::h4(&args)?,
        #[cfg(feature = "measurement-fixtures")]
        "p2d-a1" => replicas::a1(&args)?,
        "p2d-m8" => store_cut::m8(&args)?,
        "p2d-k6" => store_cut::k6(&args)?,
        "p2d-s3" => s3::run(&args)?,
        _ => bail!("unknown measurement {name}"),
    };
    if validity == Some("invalid") {
        result["measurement_label"] = result["label"].clone();
        result["label"] = json!("diagnostic_of_invalid_run");
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "measurement": name, "machine": machine, "run_validity": validity, "result": result,
        }))?
    );
    Ok(())
}

pub(crate) fn note_uptime(case: &str) {
    if let Some(uptime) = machine_command("uptime", &[]) {
        eprintln!("[uptime] {case}: {uptime}");
    }
}

fn cgroup_file(file: &str) -> Option<String> {
    std::fs::read_to_string(Path::new("/sys/fs/cgroup").join(file)).ok()
}

fn cgroup_value(file: &str) -> Option<u64> {
    cgroup_file(file)?.trim().parse().ok()
}

fn resident() -> Value {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = |key: &str| -> Option<u64> {
        let mut fields = status
            .lines()
            .find_map(|line| line.strip_prefix(key))?
            .split_whitespace();
        Some(fields.next()?.parse::<u64>().ok()? * 1024)
    };
    let mac_rss = || {
        let pid = std::process::id().to_string();
        machine_command("ps", &["-o", "rss=", "-p", &pid])?
            .parse::<u64>()
            .ok()
            .map(|n| n * 1024)
    };
    json!({
        "resident_peak_bytes":kb("VmHWM:"),
        "resident_bytes":kb("VmRSS:").or_else(mac_rss),
        "cgroup_peak_bytes":cgroup_value("memory.peak"), "cgroup_current_bytes":cgroup_value("memory.current"),
    })
}
