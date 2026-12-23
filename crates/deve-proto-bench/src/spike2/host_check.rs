//! P2d's checks of the host around a container run, for
//! `run-p5-container.sh` and `run-wire-container.sh`.
use crate::spike2::receipt::{ContainerState, HostEvidence};
use anyhow::{Result, ensure};
use std::path::Path;

/// What held the measured processes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// A container with the limit `memory.txt` names, no swap and CPUs 0 and 1.
    Limited,
    /// A container with the limit `memory.txt` names and no swap, whose
    /// processes the run places on CPUs itself.
    #[cfg_attr(not(feature = "wire"), allow(dead_code))]
    Memory,
    /// No container: macOS.
    Native,
}

/// `dir` holds what the script recorded, under P2d's file names, and for a
/// limited container, in `memory.txt`, the limit it was started with, in bytes.
pub(crate) fn check(dir: &Path, held: Held) -> Result<()> {
    let host = HostEvidence::read(dir)?;
    let mut bad = host.power_failures();
    bad.extend(host.window_reasons());
    bad.extend(host.confirmation_failures());
    let state = host.files.get("container-state.json");
    match state.map(|text| ContainerState::parse(text)) {
        _ if held == Held::Native => {}
        Some(Ok(c)) => {
            bad.extend(c.evidence_errors(None));
            let memory = host.files.get("memory.txt");
            let limit = memory.and_then(|text| text.trim().parse::<i64>().ok());
            if limit.is_none_or(|bytes| bytes <= 0) {
                bad.push(format!("no limit in memory.txt: {memory:?}"));
            }
            if (c.exit_code, c.oom_killed) != (Some(0), Some(false)) {
                bad.push(format!("exit {:?}, OOM {:?}", c.exit_code, c.oom_killed));
            }
            if (c.memory, c.memory_swap) != (limit, limit)
                || (held == Held::Limited && c.cpuset_cpus.as_deref() != Some("0,1"))
            {
                bad.push(format!(
                    "not the limits the run was started with ({limit:?}): {c:?}"
                ));
            }
        }
        other => bad.push(format!("no container state: {other:?}")),
    }
    ensure!(bad.is_empty(), "not evidence:\n- {}", bad.join("\n- "));
    Ok(())
}

#[test]
fn a_gap_a_mode_or_a_limit_is_refused() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("p5-host-{}", std::process::id()));
    let _remove = Directory(dir.clone());
    std::fs::create_dir(&dir)?;
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text);
    let custom =
        |ac: u8| format!("Battery Power:\n lowpowermode 0\nAC Power:\n lowpowermode {ac}\n");
    let state = |memory: u64, oom: bool| {
        format!(
            r#"[{{"State":{{"Status":"exited","ExitCode":0,"OOMKilled":{oom}}},
            "HostConfig":{{"Memory":{memory},"MemorySwap":{memory},"CpusetCpus":"0,1"}}}}]"#
        )
    };
    let good = || -> Result<()> {
        write("pmset-custom-before.txt", &custom(0))?;
        write("pmset-custom-after.txt", &custom(0))?;
        write("pmset-window.txt", "100 0\n110 0\n121 0\n")?;
        write("run-start.txt", "100\n")?;
        write("run-end.txt", "120\n")?;
        let yes = "on-ac-power-throughout: yes\nno-power-mode-automation: yes\n";
        write("operator-confirmation.txt", yes)?;
        write("memory.txt", "768000000\n")?;
        Ok(write("container-state.json", &state(768_000_000, false))?)
    };
    good()?;
    let check = |dir: &Path| super::host_check::check(dir, Held::Limited);
    check(&dir)?;
    write("memory.txt", "512000000\n")?;
    write("container-state.json", &state(512_000_000, false))?;
    check(&dir)?;
    // A run that places its processes on CPUs itself keeps the memory limit.
    let placed = state(512_000_000, false).replace(r#""CpusetCpus":"0,1""#, r#""CpusetCpus":"""#);
    write("container-state.json", &placed)?;
    super::host_check::check(&dir, Held::Memory)?;
    ensure!(
        check(&dir).is_err(),
        "a container on any CPU passed as limited"
    );
    write("container-state.json", &state(0, false))?;
    let unlimited = super::host_check::check(&dir, Held::Memory);
    ensure!(unlimited.is_err(), "an unlimited container passed");
    // A run in no container has only the machine's records.
    std::fs::remove_file(dir.join("container-state.json"))?;
    std::fs::remove_file(dir.join("memory.txt"))?;
    super::host_check::check(&dir, Held::Native)?;
    let none = super::host_check::check(&dir, Held::Memory);
    ensure!(none.is_err(), "no container state passed");
    for (name, text, why) in [
        // The host slept: every line that is there says off.
        ("pmset-window.txt", "100 0\n1300 0\n".into(), "a gap"),
        ("pmset-window.txt", "100 0\n".into(), "before the run's end"),
        ("pmset-custom-after.txt", custom(1), "on for AC Power"),
        (
            "operator-confirmation.txt",
            String::new(),
            "does not confirm",
        ),
        ("container-state.json", state(0, false), "limits"),
        // Either side can be the wrong one: no figure is built in.
        ("container-state.json", state(512_000_000, false), "limits"),
        ("memory.txt", "512000000\n".into(), "limits"),
        ("memory.txt", "0\n".into(), "no limit"),
        ("memory.txt", String::new(), "no limit"),
        ("container-state.json", state(768_000_000, true), "OOM"),
    ] {
        good()?;
        write(name, &text)?;
        let error = check(&dir).unwrap_err().to_string();
        assert!(error.contains(why), "{name}: {error}");
    }
    Ok(())
}

#[cfg(test)]
struct Directory(std::path::PathBuf);

#[cfg(test)]
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
