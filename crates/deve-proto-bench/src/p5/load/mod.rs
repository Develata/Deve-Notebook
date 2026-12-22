//! Spike 2 through Engine. Both observations run the same clients.
mod commands;
pub(super) mod corpus;
mod dispatch;
mod offer;
pub(super) mod record;
mod viewer;
use super::run::{Case, Report};
use crate::spike2::{
    corpus::{SetupMeta, client, parse_hex32},
    ids::Repo,
    load::Ctx,
    production::{self, clock},
    shared::{Clock, OpMeta},
    worker::{self, ColdSource},
};
use anyhow::{Result, ensure};
use commands::{Client, Host};
use deve_core::Engine;
use deve_ledger::store::Store;
use deve_model::{NodeId, OpId};
pub(super) use dispatch::Outcomes;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

pub(super) const D_MAX: u32 = 10_000;
pub(super) const W_MAX: u64 = 100_000_000;

pub(super) struct Completion {
    pub scheduled_ns: u64,
    pub meta: OpMeta,
    pub hot: usize,
    pub start: Instant,
    pub called: Instant,
    pub returned: Instant,
    pub finish: Option<Instant>,
    pub refusal: Option<String>,
    /// A refusal that fails the run (D90).
    pub finding: bool,
    pub whole: bool,
    pub build_ns: u64,
    pub rebased: bool,
    pub guessed: bool,
    pub report: Report,
    pub stale: bool,
}

pub(super) trait Recorder {
    fn command(&mut self, done: Completion) -> Result<()>;
    fn import(&mut self, latency: u64);
    fn finish(self, meta: &SetupMeta, clock: Clock, out: &Outcomes) -> Result<Value>;
}

pub(super) fn run(case: Case<'_>, dir: &Path, nv1: bool) -> Result<Value> {
    let v = drive(case, dir, |meta, p| {
        record::Records::new(meta, p, nv1, case.mutant == Some("extra-answer"))
    })?;
    if case.smoke {
        for key in ["undo", "redo", "agent_block", "import_op_whole_run"] {
            ensure!(
                v["latency"][key]["count"].as_u64().unwrap_or(0) > 0,
                "missing smoke group {key}"
            );
        }
        for key in ["agent_block_whole", "agent_block_splices"] {
            ensure!(
                v["counts"]["window"][key]["stale"].as_u64().unwrap_or(0) > 0,
                "missing stale {key}"
            );
        }
        ensure!(
            v["counts"]["window"]["agent_long_branch"]["stale"]
                .as_u64()
                .unwrap_or(0)
                > 0,
            "missing stale long branch"
        );
    }
    Ok(v)
}

/// The memory cgroup of this process, launcher included, if it has one.
fn cgroup() -> Value {
    let read = |file: &str| std::fs::read_to_string(format!("/sys/fs/cgroup/{file}")).ok();
    let table = |file: &str| {
        let mut fields = json!({});
        for line in read(file)?.lines() {
            let (key, value) = line.split_once(' ')?;
            fields[key] = json!(value.parse::<u64>().ok()?);
        }
        Some(fields)
    };
    let one = |file: &str| read(file)?.trim().parse::<u64>().ok();
    let Some(events) = table("memory.events") else {
        return Value::Null;
    };
    json!({"memory_current":one("memory.current"), "memory_events":events,
        "memory_stat":table("memory.stat"), "cpu_stat":table("cpu.stat"), "io_stat":read("io.stat")})
}

fn cold_cache(loads: &[worker::ColdRec], documents: usize) -> u64 {
    let mut charges: Vec<u64> = loads
        .iter()
        .map(|r| 600 * u64::from(r.ops) + 8 * r.chars + 4096)
        .collect();
    charges.sort_unstable_by(|a, b| b.cmp(a));
    let largest: u64 = charges.iter().take(documents).sum();
    largest.min(worker::text_budget())
}

fn drive<R: Recorder>(
    case: Case<'_>,
    dir: &Path,
    init: impl FnOnce(&SetupMeta, &crate::spike2::harness::RunParams) -> Result<R>,
) -> Result<Value> {
    let (meta, cold) = production::read_worker_setup(&dir.join("ledger.redb"))?;
    let p = corpus::params(case.smoke, case.rehearse, case.judge);
    let repo = Repo::from_seed(182);
    let mut store = Store::open(dir, repo.id, production::options(case.judge), &clock)?;
    // The test kit's old walk would run inside every trial. The first
    // command checks that it did not.
    store.set_shadow_oracle(case.mutant == Some("shadow-oracle"));
    for import in &meta.imports {
        ensure!(
            store.state(&OpId(parse_hex32(&import.doc)?))?.is_none(),
            "import already present"
        );
    }
    let reader = ColdSource::Ledger(store.metrics_reader());
    let hot = meta
        .hot
        .iter()
        .map(|h| parse_hex32(&h.doc).map(NodeId))
        .collect::<Result<Vec<_>>>()?;
    let writers = meta
        .people
        .iter()
        .chain(&meta.agents)
        .map(|c| Ok(client(182, &c.label, OpId(parse_hex32(&c.grant)?))))
        .collect::<Result<Vec<_>>>()?;
    let mut e = Engine::with_diff_limits(
        store,
        dir,
        case.view,
        Box::new(writers[0].device.clone()),
        Box::new(clock),
        deve_core::diff::DiffLimits::for_tests(D_MAX, W_MAX),
    )?;
    let mut clients = writers
        .into_iter()
        .map(|w| Client::open(&mut e, w))
        .collect::<Result<Vec<_>>>()?;
    let mut viewers = viewer::Viewers::open(&mut e, &hot)?;
    let initial = hot
        .iter()
        .enumerate()
        .map(|(i, &doc)| {
            let len = viewers.len(i)?;
            ensure!(u64::from(len) == meta.hot[i].chars, "wrong initial length");
            Ok((viewer::heads(&e, doc)?, len))
        })
        .collect::<Result<_>>()?;
    let mut rec = init(&meta, &p)?;
    let halves = offer::split(&production::plan::planned(&meta, &p), clients.len());
    let sh = worker::start(&p, initial, clients.len());
    viewers.seed(&sh);
    if case.mutant == Some("lose-history") {
        for hot in &sh.hot {
            hot.lock().unwrap().history[0].at = sh.clock.end;
        }
    }
    let slow = case.mutant == Some("slow-writer");
    let ctx = Ctx {
        shared: sh.clone(),
        repo: repo.clone(),
        hot: hot.clone(),
        seed: 182,
        undo_p: p.undo_p,
        redo_p: p.redo_p,
        burst_keys: p.burst_keys,
        long_branch_every: Duration::from_secs_f64(p.long_branch_every_s),
    };
    let mut host = Host {
        engine: &mut e,
        viewers: &mut viewers,
        clients: &mut clients,
        sh: &sh,
        repo: repo.id,
        hot: &hot,
        skip: case.mutant == Some("drop-viewer"),
        lose: case.mutant == Some("unknown-base"),
        slow: slow.then_some(Duration::from_millis(60)),
        busy: Default::default(),
    };
    let sources = dispatch::Sources {
        ctx,
        halves,
        replace: case.mutant == Some("replace-block"),
        params: &p,
        meta: &meta,
        path: dir,
        cold: cold.into_iter().map(NodeId).collect(),
        reader,
        small: slow,
        panic: case.mutant == Some("panic-generator"),
    };
    let before = cgroup();
    let out = dispatch::drive(&mut host, sources, &mut rec)?;
    let after = cgroup();
    let busy = host.busy;
    viewers.check(&mut e)?;
    e.close()?;
    let mut bases = json!({});
    for (i, g) in out.generators.iter().enumerate() {
        ensure!(
            g.incomplete.is_none()
                && g.snapshot_gaps == 0
                && g.cover_timeouts == 0
                && g.sent == sh.resolved[i].load(Ordering::SeqCst),
            "incomplete generator {}: {}",
            g.label,
            g.incomplete
                .as_deref()
                .unwrap_or("sent and resolved differ")
        );
        bases[&g.label] = json!({"bases":clients[i].bases,"sent":g.sent,"syncs":g.syncs,
            "deferred":g.syncs_deferred,"control_cover_waits":g.cover_waits,"switches":g.switches,
            "undo":g.undos,"redo":g.redos,"blocks":g.blocks,"long_branch":g.long_branch,
            "max_send_delay_ns":g.max_send_delay_ns});
    }
    let mut value = rec.finish(&meta, sh.clock, &out)?;
    value["generators"] = bases;
    value["cgroup"] = json!({"load_start":before, "load_end":after,
        "note":"The container's own counters. The copy of the corpus came before the start, so what grows between the two is the load's. Null outside a container."});
    value["parameters"] = json!(p);
    value["merge"] = json!(false);
    value["snapshots"] = json!({"snapshot_bytes":size_of::<crate::spike2::shared::Snapshot>(),
        "rope_handle_bytes":size_of::<ropey::Rope>(), "history_seconds":crate::spike2::shared::HISTORY.as_secs(),
        "final_history_entries":sh.hot.iter().map(|h|h.lock().unwrap().history.len()).sum::<usize>()});
    let lag = out.lag.value(&busy)?;
    for key in ["queues_high_water", "depth_at_schedule_end", "writer"] {
        value[key] = lag[key].clone();
    }
    value["harness_memory"] = json!({
        "viewer_ropes":{"build_alloc_delta_bytes":viewers.build_bytes,
            "chars_at_end":meta.hot.iter().enumerate().map(|(i,h)|Ok(json!([h.label,viewers.len(i)?]))).collect::<Result<Vec<_>>>()?,
            "note":"Live heap bytes added by building the ropes at load. Later growth is in chars_at_end."},
        "cold_reader_cache":{"documents":p.lru,"at_most_bytes":cold_cache(&out.cold,p.lru),
            "note":"The charges, 600 per op, 8 per character and 4096, of as many of the largest loads as the cache holds, capped by its own budget."},
        "queued_whole_drafts_high_water_bytes":out.lag.drafts,
        "snapshots":"See snapshots.","recorder":"See recorder.",
        "scope":"The process peak covers the whole process, these included. They are estimates and are not subtracted. Corpus setup ran in another process."});
    value["imports"] = json!(out.stream);
    value["viewers_checked"] = json!(hot.len());
    Ok(value)
}
