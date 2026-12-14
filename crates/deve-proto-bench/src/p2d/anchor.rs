use super::fixture::{Stream, digest, ingest, options};
use super::{cgroup_file, distribution, note_uptime, ns, required};
use crate::args::Args;
use crate::spike2::corpus::sha256_bytes;
use anyhow::{Result, ensure};
use deve_ledger::store::Store;
use deve_model::{Frontier, OpId};
use serde_json::{Value, json};
use std::time::Instant;

fn physical() -> Value {
    let read_bytes = std::fs::read_to_string("/proc/self/io")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|l| l.strip_prefix("read_bytes:"))?
                .trim()
                .parse::<u64>()
                .ok()
        });
    json!({"proc_read_bytes":read_bytes,"cgroup_io_stat":cgroup_file("io.stat")})
}

pub(super) fn run(args: &Args) -> Result<Value> {
    let dir = required(args, "work-dir")?;
    std::fs::create_dir(dir)?;
    let base = dir.join("fixture");
    std::fs::create_dir(&base)?;
    let mut stream = Stream::new();
    let g = stream.grant();
    let grant = g.id;
    let mut frames = vec![g];
    let mut heads = Vec::with_capacity(10_000);
    let mut tree = None;
    for _ in 0..10_000 {
        let create = stream.doc(grant, tree);
        tree = Some(create.id);
        let doc = create.id;
        frames.push(create);
        let mut head: Option<OpId> = None;
        for _ in 0..3 {
            let auth = if head.is_none() {
                [doc, grant].into()
            } else {
                [grant].into()
            };
            let text = stream.edit(doc, grant, head.into_iter().collect(), auth);
            head = Some(text.id);
            frames.push(text);
        }
        heads.push(head.unwrap());
    }
    let frontier: Frontier = heads.into_iter().collect();
    let anchor = stream.anchor(grant, frontier.clone());
    let frame_sha = digest(&frames)?;
    let mut store = Store::create(&base, &stream.descriptor, stream.pin, options(0), &|| None)?;
    ingest(&mut store, &frames)?;
    store.close()?;
    drop(frames);
    let mut samples = Vec::new();
    for (mode, name) in ["NotInPast", "literal", "scan", "product"]
        .into_iter()
        .enumerate()
    {
        let path = dir.join(name);
        std::fs::create_dir(&path)?;
        std::fs::copy(base.join("ledger.redb"), path.join("ledger.redb"))?;
        let store = Store::open(&path, stream.pin, options(0), &|| None)?;
        note_uptime(name);
        let io_before = store.storage_io();
        let physical_before = physical();
        let cache_before = store.metrics_cache_reads();
        let start = Instant::now();
        let (ok, work) = store.metrics_anchor(&anchor.op, &frontier, mode as u8)?;
        let elapsed = ns(start.elapsed());
        let cache_after = store.metrics_cache_reads();
        let io_after = store.storage_io();
        let physical_after = physical();
        ensure!(ok);
        match mode {
            0 => ensure!(work.probes == 0 && work.node_rows == 0 && work.primary_states == 10_000),
            1 => ensure!(work.literal_lookups == 99_990_000),
            2 | 3 => ensure!(work.scan == Some(true) && work.scan_entries == 20_000),
            _ => unreachable!(),
        };
        // Positive control after the measured check on this same handle.
        let before = store.metrics_cache_reads();
        let count = store.metrics_snapshot()?.states()?;
        ensure!(count == [40_001, 0, 0, 0]);
        let scanned = store.metrics_cache_reads();
        for _ in 0..32 {
            ensure!(store.kept_signature(&grant)?.is_some());
        }
        let after = store.metrics_cache_reads();
        ensure!(
            scanned[1] > before[1] && after[0] > scanned[0],
            "cache metrics positive control failed"
        );
        store.close()?;
        samples.push(json!({
            "check":name,"elapsed_ns":distribution(&[elapsed]),
            "logical":{"primary_states":work.primary_states,"op_rows":work.op_rows,"node_rows":work.node_rows,
                "probes":work.probes,"shortcuts":if mode == 0 { frontier.len() } else { 0 },
                "literal_lookups":work.literal_lookups,"scan_entries":work.scan_entries,"used_scan":work.scan},
            "cache_before_hits_misses":cache_before,"cache_after_hits_misses":cache_after,
            "positive_control":{"before":before,"full_ops_scan":scanned,"repeated_kept_frame_reads":after},
            "backend":{"reads":io_after.reads-io_before.reads,"bytes":io_after.read_bytes-io_before.read_bytes},
            "physical_before":physical_before,"physical_after":physical_after,
        }));
        eprintln!("[M6] {name} elapsed_ns={elapsed}");
    }
    Ok(
        json!({"label":"verified","cache":"fresh copy and store open for each check; OS page cache retained, backend reads may hit OS cache",
        "history":"P2b repository-wide anchor, 10,000 documents, 40,001 admitted operations",
        "history_frames_sha256":frame_sha,"anchor_frame_sha256":sha256_bytes(&anchor.frame)?, "samples":samples,
        "memory":super::resident()}),
    )
}
