//! H12: one owner unlock at the end of the checked load, before stress.
//! Neither child belongs to the other. In the Linux runner the owner is
//! beside the driver, outside the server's memory cgroup (D104).

use super::{
    artifact,
    load::Peak,
    process::{Host, Memory},
};
use crate::{args::Args, spike2::corpus::sha256_file};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const PAUSE: Duration = Duration::from_millis(2);

/// Both RSS readings are taken within one interval of the same clock. Each
/// high-water mark, where available, includes time before that interval.
#[derive(Default, Serialize)]
struct Sample {
    begin_ns: u64,
    end_ns: u64,
    host_rss: u64,
    unlock_rss: u64,
    host_hwm: Option<u64>,
    unlock_hwm: Option<u64>,
}

fn peaks(readings: &[Sample]) -> Result<(u64, u64, u64)> {
    ensure!(
        readings.len() >= 2,
        "too few paired RSS samples during open17"
    );
    let (mut host, mut owner, mut joint) = (0, 0, 0);
    for s in readings {
        ensure!(s.host_rss > 0 && s.unlock_rss > 0, "missing RSS");
        host = host.max(s.host_rss);
        owner = owner.max(s.unlock_rss);
        joint = joint.max(
            s.host_rss
                .checked_add(s.unlock_rss)
                .context("RSS overflow")?,
        );
    }
    Ok((host, owner, joint))
}

// Linux drops the address space before notifying the parent. In that
// interval status lacks VmRSS, statm has seven zeros and try_wait can still
// say the child is running. No other missing or malformed reading qualifies.
#[cfg(any(target_os = "linux", test))]
fn released(statm: &str) -> bool {
    statm.split_ascii_whitespace().eq(["0"; 7])
}

#[cfg(target_os = "linux")]
fn read(host: &Host, owner: u32, peak: &mut Peak) -> Result<Option<Sample>> {
    let server = host.memory();
    // Before the pairing: the reading counts also when the owner has gone, or
    // the pair is dropped because the owner's process ended beside it (D104).
    peak.note(server);
    let server = server.context("missing host memory")?;
    let Some(unlock) = Host::Attached(owner).memory() else {
        let statm = std::fs::read_to_string(format!("/proc/{owner}/statm"))
            .context("missing owner memory")?;
        ensure!(released(&statm), "missing owner memory while still mapped");
        return Ok(None);
    };
    Ok(Some(Sample {
        host_rss: server.resident,
        unlock_rss: unlock.resident,
        host_hwm: server.high_water,
        unlock_hwm: unlock.high_water,
        ..Sample::default()
    }))
}

#[cfg(not(target_os = "linux"))]
fn read(host: &Host, owner: u32, peak: &mut Peak) -> Result<Option<Sample>> {
    // A single ps for both processes. Never rely on its output order.
    let ids = format!("{},{}", host.pid(), owner);
    let out = Command::new("ps")
        .args(["-o", "pid=,rss=,state=,vsz=", "-p", &ids])
        .output()?;
    ensure!(out.status.success(), "ps did not report {ids}");
    let (server, pair) = ps_pair(std::str::from_utf8(&out.stdout)?, host.pid(), owner)?;
    // The host's reading counts also when the owner has gone.
    peak.note(Some(Memory {
        resident: server,
        high_water: None,
    }));
    Ok(pair)
}

/// The host's resident bytes, and the pair while the owner has any.
#[cfg(any(not(target_os = "linux"), test))]
fn ps_pair(rows: &str, server: u32, owner: u32) -> Result<(u64, Option<Sample>)> {
    ensure!(rows.lines().count() == 2, "expected two rows in ps");
    let rss = |pid| -> Result<Option<u64>> {
        let mut fields = rows
            .lines()
            .map(str::split_ascii_whitespace)
            .find(|line| line.clone().next().and_then(|s| s.parse::<u32>().ok()) == Some(pid))
            .context("missing pid in ps")?;
        let kb = fields.nth(1).context("missing RSS in ps")?.parse::<u64>()?;
        let state = fields.next().context("missing state in ps")?;
        let vsz = fields.next().context("missing VSZ in ps")?.parse::<u64>()?;
        ensure!(fields.next().is_none(), "extra field in ps");
        // Darwin can show an exiting child (P_WEXIT) with no address
        // space just before try_wait sees the exit. Never count that as
        // zero, or accept a gap followed by another live reading.
        if pid == owner && kb == 0 && vsz == 0 && matches!(state, "?E" | "?E+") {
            return Ok(None);
        }
        ensure!(kb > 0 && vsz > 0, "missing memory in ps for {pid}");
        Ok(Some(kb.checked_mul(1024).context("RSS overflow")?))
    };
    let host_rss = rss(server)?.context("missing host memory")?;
    let Some(unlock_rss) = rss(owner)? else {
        return Ok((host_rss, None));
    };
    let pair = Sample {
        host_rss,
        unlock_rss,
        ..Sample::default()
    };
    Ok((host_rss, Some(pair)))
}

/// Retain only readings completed while the same child was alive. If the
/// exit races a read, even a failed read is discarded. None is allowed only
/// in the final interval without an address space. Always reap the child.
fn observe<T>(
    command: &mut Command,
    mut sample: impl FnMut(u32) -> Result<Option<T>>,
) -> Result<(u32, Vec<T>)> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).spawn()?;
    let pid = child.id();
    let deadline = Instant::now() + Duration::from_secs(60);
    let result = (|| {
        let mut readings = Vec::new();
        let mut ended = false;
        loop {
            thread::sleep(PAUSE);
            let reading = sample(pid);
            if let Some(status) = child.try_wait()? {
                ensure!(status.success(), "owner command failed: {status}");
                return Ok((pid, readings));
            }
            ensure!(Instant::now() < deadline, "owner command timed out");
            match reading? {
                None => ended = true,
                Some(value) => {
                    ensure!(!ended, "owner memory returned after release");
                    readings.push(value);
                }
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

pub(super) struct Joint {
    helper: PathBuf,
    fixture: PathBuf,
    out: PathBuf,
}

impl Joint {
    pub fn options(args: &Args, work: &Path, load: &Path) -> Result<Option<Self>> {
        if args.get("joint-out").is_none() && args.get("key-evidence").is_none() {
            return Ok(None);
        }
        let out = PathBuf::from(args.get("joint-out").context("missing --joint-out")?);
        let helper = args.get("key-evidence").context("missing --key-evidence")?;
        ensure!(
            out != load
                && out.with_extension("writing") != load
                && load.with_extension("writing") != out,
            "--joint-out and --out must be distinct"
        );
        for file in [load, &out] {
            ensure!(!file.try_exists()?, "{} already exists", file.display());
        }
        Ok(Some(Self {
            helper: Path::new(helper)
                .canonicalize()
                .context("finding --key-evidence")?,
            fixture: work.join("owner-fixture.age"),
            out,
        }))
    }

    /// Only the public P4 example's freshly sealed fixture is ever opened.
    /// Seal before the host's workload, well outside the observation.
    pub fn seal(&self, head: &mut Value) -> Result<()> {
        ensure!(!self.fixture.try_exists()?, "owner fixture already exists");
        let mut command = Command::new(&self.helper);
        command.arg("seal17").arg(&self.fixture);
        observe(&mut command, |_| Ok(Some(()))).context("seal17")?;
        head["inputs_sha256"]["owner_binary"] = json!(sha256_file(&self.helper)?);
        head["inputs_sha256"]["owner_fixture"] = json!(sha256_file(&self.fixture)?);
        Ok(())
    }

    pub fn measure(&self, head: &Value, host: &mut Host, peak: &mut Peak) -> Result<Value> {
        ensure!(
            head["inputs_sha256"]["owner_binary"] == sha256_file(&self.helper)?
                && head["inputs_sha256"]["owner_fixture"] == sha256_file(&self.fixture)?,
            "owner binary or sealed fixture changed"
        );
        let mut command = Command::new(&self.helper);
        command.arg("open17").arg(&self.fixture);
        let start = Instant::now();
        let (pid, samples) = observe(&mut command, |pid| {
            let begin_ns = start.elapsed().as_nanos() as u64;
            let Some(mut pair) = read(host, pid, peak)? else {
                return Ok(None);
            };
            pair.begin_ns = begin_ns;
            pair.end_ns = start.elapsed().as_nanos() as u64;
            Ok(Some(pair))
        })
        .context("open17")?;
        host.running()?;
        let (host_peak, unlock_peak, joint_peak) = peaks(&samples)?;
        for pair in &samples {
            peak.record(Memory {
                resident: pair.host_rss,
                high_water: pair.host_hwm,
            });
        }
        Ok(json!({
            "host_pid": host.pid(), "unlock_pid": pid,
            "host_peak": host_peak, "unlock_peak": unlock_peak, "joint_peak": joint_peak,
            "samples": samples,
        }))
    }

    /// Finish after the load has its final status and digest. An interrupted
    /// or failed load cannot leave a successful companion observation.
    pub fn finish(
        self,
        mut head: Value,
        load: &Path,
        ok: bool,
        measured: Result<Value>,
    ) -> Result<()> {
        head["scenario"] = json!("joint_unlock");
        head["workload"]["log_n"] = json!(17);
        head["workload"]["unlock"] = json!("before releasing the workload connections");
        head["workload"]["sampling_pause_ms"] = json!(PAUSE.as_millis());
        head["inputs_sha256"]["load"] = json!(sha256_file(load)?);
        let passed = ok && measured.is_ok();
        let mut fields = match measured {
            Ok(fields) => fields,
            Err(e) => json!({"error": format!("{e:#}"), "samples": []}),
        };
        fields["load_ok"] = json!(ok);
        fields["exit_code"] = json!(u8::from(!passed));
        // Two initially absent paths may have named the same destination
        // through different parent aliases. Do not replace the load record.
        ensure!(
            !self.out.try_exists()?,
            "{} already exists",
            self.out.display()
        );
        artifact::write(&self.out, head, fields)?;
        ensure!(passed, "joint unlock failed: see {}", self.out.display());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(host_rss: u64, unlock_rss: u64) -> Sample {
        Sample {
            host_rss,
            unlock_rss,
            ..Sample::default()
        }
    }

    #[test]
    fn separate_highs_do_not_coincide() {
        let readings = [pair(100, 5), pair(51, 92), pair(72, 80)];
        // The joint maximum is at neither process's own maximum.
        assert_eq!(peaks(&readings).unwrap(), (100, 92, 152));
    }

    /// The reading is noted apart from its pair, which may be dropped. This
    /// runs the system's own `read`: on Linux the other one has no test here.
    #[test]
    fn a_host_reading_is_noted_before_its_pair_counts() {
        let mut owner = Command::new("sleep").arg("60").spawn().unwrap();
        let mut peak = Peak::new(false);
        let host = Host::Attached(std::process::id());
        let pair = read(&host, owner.id(), &mut peak);
        owner.kill().unwrap();
        owner.wait().unwrap();
        assert!(pair.unwrap().is_some());
        assert!(peak.resident() > 0);
        assert_eq!(peak.samples(), 0);
    }

    #[test]
    fn a_missing_pair_zero_and_overflow_are_not_evidence() {
        assert!(peaks(&[]).is_err());
        assert!(peaks(&[pair(4, 5)]).is_err());
        for bad in [pair(0, 5), pair(4, 0), pair(u64::MAX, 1)] {
            assert!(peaks(&[pair(4, 5), bad]).is_err());
        }
    }

    #[test]
    fn macos_can_report_an_exiting_child_before_wait() {
        for state in ["?E", "?E+"] {
            let rows = format!("62608 17776 S 488807696\n63433 0 {state} 0\n");
            let (host, pair) = ps_pair(&rows, 62608, 63433).unwrap();
            assert!(host == 17776 * 1024 && pair.is_none());
            let live = format!("62608 17776 S 488807696\n63433 23 {state} 2596\n");
            let reading = ps_pair(&live, 62608, 63433).unwrap().1.unwrap();
            assert_eq!(reading.unlock_rss, 23 * 1024);
        }
        let live = " 63433 7 S 9999\n 62608 23 R+ 23456\n";
        let sample = ps_pair(live, 62608, 63433).unwrap().1.unwrap();
        assert_eq!((sample.host_rss, sample.unlock_rss), (23 * 1024, 7 * 1024));
    }

    #[test]
    fn missing_mac_memory_in_any_other_state_fails() {
        for row in [
            "63433 0 S 0",
            "63433 0 ?E 100",
            "63433 0 ?E+ 100",
            "63433 23 ?E+ 0",
            "63433 0 ?E++ 0",
            "63433 0 ?E",
            "63433 0 ?E ?",
            "63433 0 ?E 0 trailing",
            "63433 0 unknown 0",
            "63433 1 R 1\n63433 0 ?E 0",
            "63433 0 ? 0",
            "63433 0 R 2",
            "63433 1 S 1\n8 0 ?E 0",
            "",
        ] {
            let rows = format!("62608 17776 S 488807696\n{row}");
            assert!(ps_pair(&rows, 62608, 63433).is_err(), "{row}");
        }
        let rows = "62608 0 ?E 0\n63433 32 R 32\n";
        assert!(ps_pair(rows, 62608, 63433).is_err());
    }

    #[test]
    fn only_an_empty_address_space_can_end_the_linux_readings() {
        assert!(released("0 0 0 0 0 0 0\n"));
        for data in [
            "",
            "0 0 0 0 0 0",
            "0 0 0 0 0 0 0 0",
            "1 0 0 0 0 0 0",
            "0 0 0 0 ? 0 0",
        ] {
            assert!(!released(data));
        }
    }

    #[test]
    fn an_unreadable_live_process_still_fails() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 0.1"]);
        let result = observe::<()>(&mut command, |_| anyhow::bail!("unreadable"));
        assert_eq!(result.unwrap_err().to_string(), "unreadable");
    }

    #[test]
    fn no_sample_after_the_child_releases_its_address_space() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 0.1"]);
        let mut calls = 0;
        let (_, readings) = observe(&mut command, |_| {
            calls += 1;
            Ok((calls <= 2).then_some(calls))
        })
        .unwrap();
        assert!(calls > 3);
        assert_eq!(readings.len(), 2);
    }

    #[test]
    fn a_gap_in_live_samples_is_an_error() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 0.1"]);
        let mut calls = 0;
        let result = observe(&mut command, |_| {
            calls += 1;
            Ok((calls != 3).then_some(calls))
        });
        assert!(result.is_err());
    }

    #[test]
    fn a_failed_owner_command_is_reported_even_after_good_samples() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 0.1; exit 7"]);
        let mut calls = 0;
        let failed = observe(&mut command, |_| {
            calls += 1;
            Ok(Some(()))
        })
        .unwrap_err();
        assert!(calls > 1);
        assert!(failed.to_string().contains("7"), "{failed}");
    }
}
