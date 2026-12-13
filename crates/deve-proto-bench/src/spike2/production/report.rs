use super::{
    clock, directory, options,
    plan::{check_requests, planned},
};
use crate::spike2::corpus::sha256_file;
use crate::spike2::frames::ChunkReader;
use crate::spike2::harness::{LaunchFacts, import_arrivals_ns, import_schedule_check};
use crate::spike2::ids::Repo;
use crate::spike2::store::hex;
use crate::spike2::worker::RawRun;
use crate::stats::percentiles;
use anyhow::{Context, Result, ensure};
use deve_ledger::store::{MetricsSnapshot, Receipt, ReceiptState, Store, codec::RequestKey};
use deve_ledger::{op_id, parse_frame};
use deve_model::{NodeId, OpId, SignerKey, Target};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

#[derive(Clone, Copy, Default, Serialize)]
pub(super) struct Cost {
    pub(super) ops: u64,
    new_leaves: u64,
    new_branches: u64,
    d44_bytes: u64,
    logical_bytes: u64,
}

impl Cost {
    fn push(&mut self, [l, b, logical]: [u64; 3]) {
        self.ops += 1;
        self.new_leaves += l;
        self.new_branches += b;
        self.d44_bytes += 64 + 24 * l + 36 * b;
        self.logical_bytes += logical;
    }

    fn maximum(&mut self, [l, b, logical]: [u64; 3]) {
        self.ops = 1;
        self.new_leaves = self.new_leaves.max(l);
        self.new_branches = self.new_branches.max(b);
        self.d44_bytes = self.d44_bytes.max(64 + 24 * l + 36 * b);
        self.logical_bytes = self.logical_bytes.max(logical);
    }
}

#[derive(Default)]
pub(super) struct Totals {
    seen: BTreeSet<OpId>,
    pub(super) all: Cost,
    maximum: Cost,
    pub(super) segments: BTreeMap<String, Cost>,
    docs: BTreeMap<String, Cost>,
}

impl Totals {
    pub(super) fn add_receipt(
        &mut self,
        cut: &mut MetricsSnapshot,
        receipt: Option<&Receipt>,
        segment: &str,
    ) -> Result<()> {
        if let Some(receipt) = receipt.filter(|r| r.state == ReceiptState::Committed) {
            for op in receipt.inline_ops.iter().filter(|op| op.new) {
                self.add(cut, op.id, segment)?;
            }
        }
        Ok(())
    }

    pub(super) fn add(&mut self, cut: &mut MetricsSnapshot, id: OpId, segment: &str) -> Result<()> {
        ensure!(self.seen.insert(id), "duplicate admitted ID {id:?}");
        let (target, [l, r]) = cut
            .index_op(id)
            .with_context(|| format!("D44 {segment} op {id:?}"))?;
        let cost = std::array::from_fn(|i| l[i] + r[i]);
        self.all.push(cost);
        self.maximum.maximum(cost);
        self.segments
            .get_mut(segment)
            .expect("declared segment")
            .push(cost);
        let doc = match target {
            Target::Doc(doc) => Some(doc),
            Target::Tree if cut.is_created_doc(id)? => Some(NodeId(id.0)),
            _ => None,
        };
        if let Some(doc) = doc {
            self.docs.entry(hex(&doc.0)).or_default().push(cost);
        }
        Ok(())
    }
}

struct Frames {
    input: ChunkReader,
    buffer: VecDeque<Vec<u8>>,
    count: u64,
}

impl Frames {
    fn open(file: &Path, offset: u64, len: u64) -> Result<Self> {
        Ok(Self {
            input: ChunkReader::open(file, offset, len, 256)?,
            buffer: VecDeque::new(),
            count: 0,
        })
    }

    fn next(&mut self) -> Result<Option<OpId>> {
        if self.buffer.is_empty() {
            self.buffer = self.input.next_chunk()?.unwrap_or_default().into();
        }
        let Some(frame) = self.buffer.pop_front() else {
            return Ok(None);
        };
        self.count += 1;
        Ok(Some(op_id(parse_frame(&frame)?.body)))
    }
}

pub(in crate::spike2) fn collect(raw: &RawRun, launch: &LaunchFacts) -> (Value, Vec<String>) {
    let rc = &launch.receipt;
    let Some(plan) = &rc.request_plan else {
        return (Value::Null, Vec::new());
    };
    let mut failures = launch.identity_failures.clone();
    failures.extend(launch.raw_errors.iter().cloned());
    failures.extend(launch.evidence_errors.iter().cloned());
    let schedule = import_schedule_check(
        &import_arrivals_ns(&rc.params, raw.warm_end_ns),
        raw.end_ns,
        &raw.stream,
    );
    failures.extend(
        schedule
            .blocked
            .iter()
            .map(|k| format!("import {k} blocked at scheduled arrival")),
    );
    failures.extend(schedule.unknown);
    let Some(evidence) = &raw.writer.production else {
        failures.push("production writer evidence missing".into());
        return (
            json!({"setup": rc.setup_audit, "request_plan": plan}),
            failures,
        );
    };
    if let Some(c) = &launch.container_state {
        failures.extend(c.disagreements(rc));
    }
    if let Some(oom) = rc.cgroup_end.oom_kill
        && rc
            .launch_cgroup
            .at_launch
            .oom_kill
            .is_some_and(|start| oom != start)
    {
        failures.push("cgroup recorded an OOM kill".into());
    }
    if rc.linux
        && crate::spike2::harness::swap_evidence(&rc.launch_cgroup.at_launch, &rc.cgroup_end)
            != Some(0)
    {
        failures.push("zero swap not established".into());
    }
    if rc.linux
        && (launch.seal.as_ref().and_then(|s| s.vm_hwm_bytes).is_none()
            || rc.exit_reading.is_none_or(|r| r.vm_hwm_bytes.is_none()))
    {
        failures.push("Linux VmHWM evidence missing".into());
    }
    if evidence
        .cache_control
        .is_none_or(|[hits, misses]| hits == 0 || misses == 0)
    {
        failures.push("redb hit/miss positive control missing".into());
    }
    let sampled = raw.writer.groups.get("import_op").map_or(0, Vec::len) as u64;
    let admitted = raw.writer.imports.iter().map(|i| i.admitted).sum::<u64>();
    if sampled != admitted || sampled != rc.meta.imports.iter().map(|i| i.frames).sum::<u64>() {
        failures.push(format!("import-op sample count {sampled} differs from {admitted} admissions or the planned corpus"));
    }
    let checks = check_requests(&rc.meta, &rc.params, &evidence.requests, plan);
    match checks {
        Ok(errors) => failures.extend(errors),
        Err(e) => failures.push(format!("request plan: {e:#}")),
    }
    let mut key_records: BTreeMap<_, _> = raw
        .writer
        .keystrokes
        .iter()
        .map(|k| ((k.client, k.seq), k))
        .collect();
    for r in evidence
        .requests
        .iter()
        .filter(|r| r.class == crate::spike2::shared::Class::Keystroke)
    {
        if !key_records.remove(&(r.client, r.seq)).is_some_and(|k| {
            k.scheduled_ns == r.scheduled_ns
                && r.viewer_ns.checked_sub(r.scheduled_ns) == Some(k.latency_ns)
        }) {
            failures.push(format!(
                "keystroke sample differs from viewer completion {}:{}",
                r.client, r.seq
            ));
        }
    }
    if !key_records.is_empty() {
        failures.push("extra keystroke samples outside the reconciled requests".into());
    }
    let d44 = match committed_cut(raw, launch) {
        Ok(report) => report,
        Err(e) => {
            failures.push(format!("committed-cut reconciliation: {e:#}"));
            Value::Null
        }
    };
    let window_keys: Vec<_> = evidence
        .requests
        .iter()
        .filter(|r| {
            r.class == crate::spike2::shared::Class::Keystroke
                && r.scheduled_ns >= raw.warm_end_ns
                && r.scheduled_ns < raw.end_ns
        })
        .collect();
    let scan: Vec<_> = window_keys.iter().map(|r| r.pending_scan_ns).collect();
    let returned: Vec<_> = window_keys
        .iter()
        .map(|r| r.returned_ns.saturating_sub(r.scheduled_ns))
        .collect();
    let viewer: u64 = window_keys
        .iter()
        .map(|r| r.viewer_ns.saturating_sub(r.scheduled_ns))
        .sum();
    let [reads, read_bytes, writes, written_bytes, syncs, resizes] = evidence.storage_io;
    (
        json!({
            "setup": rc.setup_audit, "request_plan": {"sha256": plan.0, "requests": plan.1},
            "requests_with_commit_receipt_and_viewer": evidence.requests.len(),
            "commit_return": percentiles(&returned),
            "observation_pending_scan": {
                "inside_interval": true,
                "window_keystrokes": percentiles(&scan),
                "share_of_total_window_keystroke_time": (viewer != 0)
                    .then(|| scan.iter().sum::<u64>() as f64 / viewer as f64),
            },
            "store": {
                "replica_budget_bytes": rc.params.replica_budget,
                "replica_budget_unit": "bytes of estimated judging replica charge",
                "replica_charge_coefficients": rc.replica_charge_coefficients,
                "text_budget_bytes": super::TEXT_BUDGET,
                "redb_cache_bytes": 64 << 20, "clone_budget_bytes": 0,
                "redb_cache_positive_control_hit_and_miss_deltas": evidence.cache_control,
                "backend_whole_file": { "reads": reads, "read_bytes": read_bytes, "writes": writes,
                    "written_bytes": written_bytes, "syncs": syncs, "resizes": resizes },
            },
            "page_cache_condition": "OS page cache left in place after setup and input verification",
            "m4": super::throughput::summarize(raw, &rc.meta, &planned(&rc.meta, &rc.params), evidence),
            "d44_measurements": d44,
            "failures": failures,
        }),
        failures,
    )
}

fn committed_cut(raw: &RawRun, launch: &LaunchFacts) -> Result<Value> {
    let rc = &launch.receipt;
    let db = Path::new(&rc.db);
    let dir = directory(db)?;
    let repo = Repo::from_seed(rc.meta.params.seed);
    let store = Store::open(dir, repo.id, options(0), &clock)?;
    let mut cut = store.metrics_snapshot()?;
    let evidence = raw.writer.production.as_ref().context("writer evidence")?;
    let states = cut.states()?;
    ensure!(
        states == [rc.meta.db_ops + raw.counts.admitted, 0, 0, 0],
        "store states {states:?} disagree with setup and observed admissions"
    );
    ensure!(
        cut.request_count()? == evidence.requests.len() as u64,
        "durable request key count differs"
    );
    let mut totals = Totals::default();
    let labels: Vec<_> = rc
        .meta
        .imports
        .iter()
        .map(|i| format!("import:{}", i.name))
        .collect();
    for name in ["setup", "warmup", "window"]
        .into_iter()
        .chain(labels.iter().map(String::as_str))
    {
        totals.segments.insert(name.to_string(), Cost::default());
    }
    let file = dir.join("ledger-setup.frames");
    let expected_sha = rc
        .setup_audit
        .as_ref()
        .and_then(|s| s["setup"]["frames_sha256"].as_str());
    ensure!(
        Some(sha256_file(&file)?.as_str()) == expected_sha,
        "setup frame journal digest"
    );
    let mut setup = Frames::open(&file, 0, std::fs::metadata(&file)?.len())?;
    while let Some(id) = setup.next()? {
        totals.add(&mut cut, id, "setup")?;
    }
    ensure!(setup.count == rc.meta.db_ops, "setup admissions differ");
    let file = Path::new(&rc.frames);
    ensure!(
        Some(sha256_file(file)?.as_str()) == rc.frames_sha256.as_deref(),
        "import frame digest"
    );
    let mut imports = rc
        .meta
        .imports
        .iter()
        .map(|i| Frames::open(file, i.offset, i.len))
        .collect::<Result<Vec<_>>>()?;
    let mut requests = evidence.requests.iter();
    for (i, batch) in raw.writer.batches.iter().enumerate() {
        if let Some(k) = batch.import {
            ensure!(batch.bulk, "import is tagged interactive");
            let frames = imports
                .get_mut(k)
                .context("slice refers to unknown import")?;
            for _ in 0..batch.ops {
                let id = frames.next()?.context("import slice exceeds input")?;
                totals.add(&mut cut, id, &labels[k])?;
            }
            continue;
        }
        let req = requests
            .next()
            .context("missing request for interactive batch")?;
        ensure!(
            !batch.bulk && req.batch == i && batch.ops as usize == req.ops.len(),
            "request-to-transaction association"
        );
        let key = RequestKey {
            creating_key: SignerKey(req.signer),
            request_id: req.key,
        };
        let rec = cut
            .signed_receipt(key)?
            .context("no durable signed receipt")?;
        ensure!(
            rec.digest == req.digest
                && rec.fingerprint == req.fingerprint
                && rec.state == ReceiptState::Committed
                && rec.inline_ops.iter().all(|op| op.new)
                && rec
                    .inline_ops
                    .iter()
                    .map(|op| op.id.0)
                    .eq(req.ops.iter().copied()),
            "durable receipt differs for {}:{}",
            req.client,
            req.seq
        );
        let segment = if req.scheduled_ns < raw.warm_end_ns {
            "warmup"
        } else {
            "window"
        };
        totals.add_receipt(&mut cut, Some(&rec), segment)?;
    }
    ensure!(
        requests.next().is_none(),
        "request without a recorded transaction"
    );
    for (frames, sec) in imports.iter_mut().zip(&rc.meta.imports) {
        ensure!(
            frames.count == sec.frames && frames.next()?.is_none(),
            "incomplete import {}",
            sec.name
        );
    }
    ensure!(
        totals.all.ops == states[0],
        "admission accounting disagrees with committed rows"
    );
    let mut tables = BTreeMap::new();
    let (mut logical, mut physical) = (0, 0);
    for (table, [n, l, s, m, f]) in cut.index_tables()? {
        logical += l;
        physical += s + m + f;
        tables.insert(table, json!({"rows": n, "logical_bytes": l, "stored_bytes": s, "metadata_bytes": m, "fragmented_bytes": f}));
    }
    ensure!(
        logical == totals.all.logical_bytes,
        "full logical bytes disagree with the sum of final table rows"
    );
    let n = totals.all.ops;
    let bytes = totals.all.d44_bytes;
    Ok(json!({
        "whole_stream": totals.all, "per_op_maximum": totals.maximum,
        "per_document": totals.docs, "segments": totals.segments, "tables": tables,
        "new_leaves_per_op": totals.all.new_leaves as f64 / n as f64,
        "bytes_per_op": bytes as f64 / n as f64,
        "redb_bytes": physical, "redb_to_d44_ratio": physical as f64 / bytes as f64,
        "exceeds_4x": physical > 4 * bytes,
        "within_d44_bounds": totals.all.new_leaves <= 4 * n && bytes <= 256 * n,
        "store_states": {"admitted": states[0], "parked": states[1], "rejected": states[2], "held": states[3]},
    }))
}
