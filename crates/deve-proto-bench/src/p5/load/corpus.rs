//! The launcher owns a disposable copy. Setup runs outside the measured process.
use super::super::fixture::Directory;
use crate::spike2::{
    corpus::{self, SetupParams},
    harness::{RunParams, default_import_at, input_checks},
    production,
};
use crate::{args::Args, b3::sha256};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{Instant, SystemTime},
};

const FILES: [&str; 4] = [
    "ledger.redb",
    "ledger-setup.json",
    "ledger-setup.frames",
    "imports.frames",
];

/// A rehearsal is P2d's diagnostic load: 60 s of warm-up and 3 minutes.
pub(super) fn params(smoke: bool, rehearse: bool, judge: u64) -> RunParams {
    let mut p = RunParams::plan(5);
    p.replica_budget = judge;
    if rehearse {
        p.warmup_secs = 60.;
        p.minutes = 3.;
        p.import_at_s = default_import_at(180., 5);
    }
    if smoke {
        p.warmup_secs = 2.;
        p.minutes = 0.4;
        p.import_at_s = vec![8.];
        p.burst_keys = (12, 20);
        p.undo_p = 1.;
        p.redo_p = 1.;
        p.long_branch_every_s = 8.;
    }
    p
}

fn scale(smoke: bool) -> SetupParams {
    if !smoke {
        return SetupParams::default();
    }
    SetupParams {
        cold_docs: 24,
        cold_min_bytes: 512,
        cold_max_bytes: 2048,
        hot_traces: vec!["sample".into(), "history".into()],
        imports: vec!["peer".into()],
        max_person_edits: 4,
        max_blocks: 2,
        ..Default::default()
    }
}

// The small run needs no trace download.
pub(in crate::p5) fn prepare(dir: &Path) -> Result<()> {
    fs::create_dir(dir)?;
    let mut pins = String::new();
    for (name, n, width) in [("sample", 128, 8), ("history", 256, 96), ("peer", 320, 8)] {
        let text = "abcdefgh".repeat(width / 8);
        let txns: Vec<_> = (0..n)
            .map(|i| json!({"patches":[[i*width,0,text]]}))
            .collect();
        let data = serde_json::to_vec(&json!({"endContent":text.repeat(n),"txns":txns}))?;
        pins.push_str(&format!("{}  traces/{name}.json\n", sha256::hex(&data)));
        fs::write(dir.join(format!("{name}.json")), data)?;
    }
    let sha = dir.join("traces.sha256");
    fs::write(&sha, pins)?;
    corpus::setup_with(
        &scale(true),
        &dir.join(FILES[0]),
        &dir.join(FILES[3]),
        dir,
        &sha,
        true,
    )?;
    Ok(())
}

fn stage(exe: &Path, args: &Args) -> Result<(Directory, Value)> {
    let path = std::env::temp_dir().join(format!(
        "p5-load-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos()
    ));
    fs::create_dir(&path)?;
    let tmp = Directory(path);
    let dir = tmp.0.join("store");
    let smoke = args.switch("smoke");
    let mut info = json!({});
    if smoke {
        let start = Instant::now();
        let child = std::process::Command::new(exe)
            .args([
                "keystroke",
                "--smoke",
                "--seed",
                "182",
                "--child",
                "--case",
                "setup",
                "--corpus",
            ])
            .arg(&dir)
            .output()?;
        ensure!(
            child.status.success(),
            "setup {}: {}",
            child.status,
            String::from_utf8_lossy(&child.stderr)
        );
        info["setup_ns"] = json!(start.elapsed().as_nanos() as u64);
    } else {
        let source = Path::new(args.get("corpus").context("missing --corpus")?);
        fs::create_dir(&dir)?;
        for name in FILES {
            fs::copy(source.join(name), dir.join(name)).with_context(|| format!("copy {name}"))?;
        }
    }
    let db = dir.join(FILES[0]);
    let setup = production::read_setup(&db)?;
    production::check_inputs(&db, &setup)?;
    let meta = &setup.meta;
    let expected = scale(smoke);
    ensure!(
        meta.params == expected
            && meta.schema == corpus::SETUP_SCHEMA
            && meta.people.len() == expected.people
            && meta.agents.len() == expected.agents
            && meta.hot.len() == expected.hot_short + expected.hot_traces.len()
            && setup.cold.len() == expected.cold_docs
            && meta.imports.len() == expected.imports.len(),
        "wrong spike 2 corpus"
    );
    let (digest, requests) = production::plan::plan_digest(meta, &params(smoke, false, 0))?;
    info["request_plan"] = json!({"sha256":digest,"requests":requests});
    if args.switch("rehearse") {
        // The full plan is checked below all the same.
        let (digest, requests) = production::plan::plan_digest(meta, &params(false, true, 0))?;
        info["request_plan"] = json!({"sha256":digest,"requests":requests});
    }
    let mut total = 0;
    for name in FILES {
        let path = dir.join(name);
        let bytes = path.metadata()?.len();
        total += bytes;
        info["file_bytes"][name] = json!(bytes);
        info["inputs_sha256"][name] = json!(corpus::sha256_file(&path)?);
    }
    ensure!(
        info["inputs_sha256"][FILES[3]] == meta.frames_sha256,
        "import file digest"
    );
    // P2d's official signed frames are stable across physical redb layouts.
    if !smoke {
        let issues = input_checks(meta, &setup.cold, info["inputs_sha256"][FILES[3]].as_str());
        ensure!(issues.is_empty(), "P2d corpus mismatch: {issues:?}");
        ensure!(
            requests == 29941
                && digest == "2cf424035ae9db437b1c684bb140b85b16522e0814aa61d4976fd6af525c5bed",
            "P2d request plan mismatch"
        );
        ensure!(
            meta.frames_sha256
                == "49e024512e9da019167a7b22c03dcaafa2bade21d3f6053c175887104fb312d7"
                && info["inputs_sha256"][FILES[2]]
                    == "21e3ca80cd7f5c572b77dc8b5dd26c525002a1b5e14aa8c7475c064b969342a9",
            "P2d frame digest mismatch"
        );
    }
    info["bytes"] = json!(total);
    Ok((tmp, info))
}

pub(in crate::p5) fn budgets(args: &Args) -> Result<(u64, u64)> {
    if args.switch("smoke") {
        ensure!(
            args.get("judging-budget").is_none() && args.get("view-budget").is_none(),
            "smoke budgets are fixed"
        );
        return Ok((96 << 20, 96 << 20));
    }
    Ok((
        args.num("judging-budget", 184 << 20)?,
        args.num("view-budget", 184 << 20)?,
    ))
}
#[test]
fn run_budgets() -> Result<()> {
    let flags = |args: &[&str]| {
        Args::parse(
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &["smoke"],
        )
    };
    assert_eq!(budgets(&flags(&[])?)?, (192_937_984, 192_937_984));
    assert_eq!(budgets(&flags(&["--view-budget", "1"])?)?, (192_937_984, 1));
    assert_eq!(
        budgets(&flags(&["--judging-budget", "0"])?)?,
        (0, 192_937_984)
    );
    assert_eq!(budgets(&flags(&["--smoke"])?)?, (96 << 20, 96 << 20));
    Ok(())
}

pub(in crate::p5) fn validate(scenario: &str, args: &Args) -> Result<()> {
    let smoke = args.switch("smoke");
    let child_mode = args.switch("child");
    if matches!(scenario, "keystroke" | "nv1") {
        budgets(args)?;
        if !smoke || child_mode {
            ensure!(args.get("corpus").is_some(), "missing --corpus");
        } else {
            ensure!(
                args.get("corpus").is_none(),
                "smoke prepares its own corpus"
            );
        }
    } else {
        for key in ["judging-budget", "view-budget", "corpus"] {
            ensure!(args.get(key).is_none(), "--{key} is for spike 2");
        }
    }

    Ok(())
}

pub(in crate::p5) fn with_copy(
    exe: &Path,
    args: &Args,
    raw: &[String],
    launch: impl FnOnce(&[String]) -> Result<(Value, i32)>,
) -> Result<(Value, i32)> {
    let (tmp, mut info) = stage(exe, args)?;
    let mut worker = raw.to_vec();
    let path = tmp
        .0
        .join("store")
        .into_os_string()
        .into_string()
        .map_err(|_| anyhow::anyhow!("invalid corpus path"))?;
    // Replace every occurrence. A repeated flag must never direct the
    // writer to the original store.
    if args.switch("smoke") {
        worker.extend(["--corpus".to_owned(), path]);
    } else {
        for i in 1..worker.len() {
            if worker[i - 1] == "--corpus" {
                worker[i] = path.clone();
            }
        }
    }
    let (mut case, status) = launch(&worker)?;
    case["inputs_sha256"] = info
        .as_object_mut()
        .unwrap()
        .remove("inputs_sha256")
        .unwrap();
    case["corpus"] = info;
    Ok((case, status))
}
