//! P2d's checks of the host around a container run, for `run-p5-container.sh`.
use crate::spike2::{
    harness::CGROUP_MAX,
    receipt::{ContainerState, HostEvidence},
};
use anyhow::{Result, ensure};
use std::path::Path;

/// `dir` holds what the script recorded, under P2d's file names.
pub(super) fn check(dir: &Path) -> Result<()> {
    let host = HostEvidence::read(dir)?;
    let mut bad = host.power_failures();
    bad.extend(host.window_reasons());
    bad.extend(host.confirmation_failures());
    let state = host.files.get("container-state.json");
    match state.map(|text| ContainerState::parse(text)) {
        Some(Ok(c)) => {
            bad.extend(c.evidence_errors(None));
            let limit = Some(CGROUP_MAX as i64);
            if (c.exit_code, c.oom_killed) != (Some(0), Some(false)) {
                bad.push(format!("exit {:?}, OOM {:?}", c.exit_code, c.oom_killed));
            }
            if (c.memory, c.memory_swap) != (limit, limit)
                || c.cpuset_cpus.as_deref() != Some("0,1")
            {
                bad.push(format!("not the run's limits: {c:?}"));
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
    let _remove = super::fixture::Directory(dir.clone());
    std::fs::create_dir(&dir)?;
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text);
    let custom =
        |ac: u8| format!("Battery Power:\n lowpowermode 0\nAC Power:\n lowpowermode {ac}\n");
    let state = |memory: u64, oom: bool| {
        format!(
            r#"[{{"State":{{"Status":"exited","ExitCode":0,"OOMKilled":{oom}}},
            "HostConfig":{{"Memory":{memory},"MemorySwap":768000000,"CpusetCpus":"0,1"}}}}]"#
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
        Ok(write("container-state.json", &state(768_000_000, false))?)
    };
    good()?;
    check(&dir)?;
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
        ("container-state.json", state(768_000_000, true), "OOM"),
    ] {
        good()?;
        write(name, &text)?;
        let error = check(&dir).unwrap_err().to_string();
        assert!(error.contains(why), "{name}: {error}");
    }
    Ok(())
}
