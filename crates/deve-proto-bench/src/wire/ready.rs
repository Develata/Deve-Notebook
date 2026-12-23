//! Run C (`ipc_host_ready_measurement`, H11, D45): a host started on a store
//! whose last commit was cut by `SIGKILL`, and the time to its first answered
//! `hello`. The host publishes its socket once the store is open and repaired.
//!
//! The product never sets redb's `quick_repair`, so both kinds of last commit
//! are made by `wire hold`, the way K6 makes them: an empty-effect commit,
//! then `SIGKILL` with the store open.

use super::{
    artifact::{self, Prepared},
    client,
    process::{Host, Layout},
};
use crate::{args::Args, p2d::redb_header, spike2::ids::Repo, stats::percentiles};
use anyhow::{Context, Result, bail, ensure};
use deve_ledger::store::{Options, Store};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{BufRead, BufReader, Write},
    os::unix::process::ExitStatusExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// Starts of each kind.
const SAMPLES: u32 = 5;
/// How long a start may take: a hang guard, far above a full repair.
const START: Duration = Duration::from_secs(600);
/// How often a start is asked whether it answers.
const POLL: Duration = Duration::from_millis(2);
/// The two kinds of last commit, by `quick_repair`. The product's is the
/// first.
const MODES: [(&str, bool); 2] = [("full", false), ("quick", true)];

/// `wire hold`: commits with `quick_repair` as given and keeps the store open
/// until it is killed.
pub(super) fn hold(args: &Args) -> Result<()> {
    let store = args.get("store").context("missing --store")?;
    let seed = args.num("seed", 182u64)?;
    let quick = args.num("quick", false)?;
    let mut store = Store::open(
        Path::new(store),
        Repo::from_seed(seed).id,
        Options::default(),
        &|| None,
    )?;
    store.metrics_checkpoint(quick)?;
    println!("committed");
    std::io::stdout().flush()?;
    // The parent kills this process with the store and its lock still held.
    std::io::copy(&mut std::io::stdin(), &mut std::io::sink())?;
    bail!("the store was to be cut, and its holder was not killed")
}

pub(super) fn run(args: &Args, corpus: &Path, work: &Path, out: &Path) -> Result<()> {
    let smoke = args.switch("smoke");
    let samples = args.num("samples", SAMPLES)?;
    ensure!(samples > 0, "a run takes at least one start of each kind");
    let prepared = Prepared::new(args, corpus, work)?;
    let as_planned = samples == SAMPLES && artifact::planned_corpus(&prepared.setup);
    let scale = artifact::scale(smoke, as_planned);
    let mut head = prepared.header("ready", scale, corpus)?;
    let mut host_cpus = None;
    let store_bytes = std::fs::metadata(prepared.layout.store.join("ledger.redb"))?.len();
    let mut starts = Vec::new();
    let mut ready: Vec<(&str, Vec<u64>)> = Vec::new();
    let mut failed = None;
    for (mode, quick) in MODES {
        let mut times = Vec::new();
        // A start that fails ends the kind, and keeps what was timed.
        let mut one = |number: u32| -> Result<()> {
            let dir = work.join(format!("{mode}-{number}"));
            let layout = prepared.layout.copy_to(&dir)?;
            cut(&prepared, &layout, quick)?;
            let db = layout.store.join("ledger.redb");
            let header = redb_header::read(&db)?;
            ensure!(
                header.recovery_required && header.two_phase_commit == quick,
                "the cut store does not ask for the {mode} repair"
            );
            // Once a kind, on a copy: the repair redb does take.
            let callbacks = (number == 0)
                .then(|| repairs(&prepared, &layout, &dir.join("witness")))
                .transpose()?;
            if let Some(callbacks) = callbacks {
                ensure!(
                    (callbacks > 0) != quick,
                    "the {mode} repair ran {callbacks} full-repair steps"
                );
            }
            let (ns, cpus) = start(&prepared, &layout, &dir)?;
            host_cpus = cpus;
            times.push(ns);
            starts.push(json!({
                "mode": mode,
                "ready_ns": ns,
                "recovery_required": header.recovery_required,
                "two_phase_commit": header.two_phase_commit,
                "full_repair_callbacks": callbacks,
            }));
            std::fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))
        };
        for number in 0..samples {
            if let Err(e) = one(number) {
                failed = Some(format!("{mode} start {number}: {e:#}"));
                break;
            }
        }
        ready.push((mode, times));
        if failed.is_some() {
            break;
        }
    }
    let ready_time: Value = ready
        .iter()
        .map(|(mode, times)| (mode.to_string(), json!(percentiles(times))))
        .collect::<serde_json::Map<_, _>>()
        .into();
    head["placement"]["host_cpus"] = json!(host_cpus);
    let fields = json!({
        "workload": {
            "starts_each": samples,
            "last_commit": "one empty-effect commit by `wire hold`, then SIGKILL",
            "until": "the first answered hello",
            "os_page_cache": "holds the store: it was read through just before",
        },
        "repair_modes": MODES.map(|(mode, _)| mode),
        "store_bytes": store_bytes,
        "ready_time": ready_time,
        "samples": starts,
        "failed": failed,
        "exit_code": u8::from(failed.is_some()),
    });
    artifact::write(out, head, fields)?;
    ensure!(failed.is_none(), "a start failed: see {}", out.display());
    Ok(())
}

/// Leaves the store of `layout` as a killed process does.
fn cut(prepared: &Prepared, layout: &Layout, quick: bool) -> Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg("hold")
        .arg("--store")
        .arg(&layout.store)
        .args(["--seed", &prepared.seed.to_string()])
        .args(["--quick", &quick.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut line = String::new();
    let output = child.stdout.take().context("the holder's output")?;
    let read = BufReader::new(output).read_line(&mut line);
    child.kill()?;
    let status = child.wait()?;
    read?;
    ensure!(
        line.trim() == "committed" && status.signal() == Some(9),
        "the holder did not commit and die: {line:?} {status}"
    );
    Ok(())
}

/// The full-repair steps redb takes on a copy of the cut store.
fn repairs(prepared: &Prepared, layout: &Layout, dir: &Path) -> Result<u64> {
    let copy = layout.copy_to(dir)?;
    let (store, profile) =
        Store::metrics_open(&copy.store, prepared.repo, Options::default(), &|| None)?;
    store.close()?;
    std::fs::remove_dir_all(dir)?;
    Ok(profile.repair_callbacks)
}

/// The time from starting the host to its first answered `hello`.
fn start(prepared: &Prepared, layout: &Layout, dir: &Path) -> Result<(u64, Option<String>)> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let log = dir.join("host.log");
    // Read through, so that the OS holds it on every system: a copy need not
    // leave it there.
    let store = layout.store.join("ledger.redb");
    let mut bytes = File::open(&store).with_context(|| format!("opening {}", store.display()))?;
    std::io::copy(&mut bytes, &mut std::io::sink())?;
    let begun = Instant::now();
    let cpus = prepared.host_cpus.as_deref();
    let mut host = Host::spawn(&prepared.binary, cpus, layout, prepared.repo, &log)?;
    let mut last = None;
    let ns = loop {
        host.running()?;
        if let Some(socket) = layout.socket() {
            let mut target = prepared.target(socket)?;
            target.instance = layout.instance()?;
            let left = START.saturating_sub(begun.elapsed());
            let hello = async { tokio::time::timeout(left, client::hello(&target)).await };
            match runtime.block_on(hello) {
                Ok(Ok(_)) => break u64::try_from(begun.elapsed().as_nanos())?,
                Ok(Err(e)) => last = Some(e),
                Err(_) => bail!("the host took the connection and did not answer"),
            }
        }
        ensure!(begun.elapsed() < START, "the host did not answer: {last:?}");
        thread::sleep(POLL);
    };
    let cpus = artifact::allowed_cpus(&host.pid().to_string());
    host.stop()?;
    Ok((ns, cpus))
}
