use super::{clock, plan::request_id, setup::SetupFiles};
use crate::alloc_count;
use crate::spike2::load::Submit;
use crate::spike2::shared::{Class, Item, Snapshot};
use crate::spike2::viewer;
use crate::spike2::writer::{
    self, Anomaly, BULK_BYTES, BULK_SLICE, BatchRec, ImportRec, WriterCtx, WriterGuard,
    WriterReport,
};
use anyhow::{Context, Result, bail, ensure};
use deve_ledger::store::{ReceiptState, Settlement, Slice, StorageIo, Store, codec::RequestKey};
use deve_ledger::{Response, State};
use deve_model::{BranchId, OpId, RepoId, Target, request::RequestV1};
use ropey::Rope;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Instant;

#[derive(Debug, Default, Serialize, Deserialize)]
pub(in crate::spike2) struct RunEvidence {
    pub(super) requests: Vec<RequestEvidence>,
    pub storage_io: [u64; 6],
    pub cache_control: Option<[u64; 2]>,
    pub counts: crate::spike2::validate::Counts,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct RequestEvidence {
    pub client: u16,
    pub seq: u32,
    pub class: Class,
    pub scheduled_ns: u64,
    pub key: [u8; 16],
    pub signer: [u8; 32],
    pub digest: [u8; 32],
    pub fingerprint: [u8; 32],
    pub batch: usize,
    pub returned_ns: u64,
    pub viewer_ns: u64,
    pub pending_scan_ns: u64,
    pub ops: Vec<[u8; 32]>,
}

pub(in crate::spike2) fn run_writer(
    cx: WriterCtx,
    mut store: Store,
    mut ropes: Vec<Rope>,
    setup: &SetupFiles,
    cache_control: [u64; 2],
) -> (Store, WriterReport, Vec<Rope>, Result<()>) {
    let mut guard = WriterGuard::new(cx.shared.clone(), cx.queues.clone());
    let mut rep = WriterReport::default();
    let mut evidence = RunEvidence {
        cache_control: Some(cache_control),
        ..RunEvidence::default()
    };
    let mut imports = vec![ImportRec::default(); cx.imports.len()];
    let result = write_load(
        &cx,
        &mut store,
        &mut ropes,
        setup,
        &mut rep,
        &mut evidence,
        &mut imports,
        #[cfg(test)]
        None,
    );
    if let Err(e) = &result {
        cx.shared.fail(format!("writer: {e:#}"));
        cx.queues.wake_all();
    }
    // Retain partial counts, including the slice that first refused a frame.
    rep.imports = imports;
    let StorageIo {
        reads,
        read_bytes,
        writes,
        written_bytes,
        syncs,
        resizes,
    } = store.storage_io();
    evidence.storage_io = [reads, read_bytes, writes, written_bytes, syncs, resizes];
    rep.production = Some(evidence);
    guard.returned = true;
    (store, rep, ropes, result)
}

#[allow(
    clippy::large_enum_variant,
    reason = "One stack value per turn, with no allocation per request"
)]
enum Work {
    Entry(Submit),
    MorePeer,
    ImportEnd(usize),
    Idle,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn write_load(
    cx: &WriterCtx,
    store: &mut Store,
    ropes: &mut [Rope],
    setup: &SetupFiles,
    rep: &mut WriterReport,
    evidence: &mut RunEvidence,
    imports: &mut [ImportRec],
    #[cfg(test)] drop_request: Option<[u8; 16]>,
) -> Result<()> {
    let sh = &cx.shared;
    let mut pending = VecDeque::new();
    let mut observed: Vec<_> = cx.hot.keys().copied().collect();
    observed.sort_unstable();
    while !sh.is_failed() {
        if pending.is_empty() && !cx.queues.wait() {
            break;
        }
        let work = cx.queues.with(|q| {
            if let Some(item) = q.interactive.pop_front() {
                let Item::Entry(submit) = item else {
                    unreachable!("production interactive queue")
                };
                return Work::Entry(submit);
            }
            if pending.is_empty() {
                if let Some(Item::ImportEnd(k)) = q.bulk.front() {
                    let k = *k;
                    q.bulk.pop_front();
                    return Work::ImportEnd(k);
                }
                let mut bytes = 0;
                while let Some(Item::Peer(frame, _)) = q.bulk.front() {
                    if pending.len() == writer::MAX_OPS
                        || (!pending.is_empty() && bytes + frame.len() > BULK_BYTES)
                    {
                        break;
                    }
                    bytes += frame.len();
                    let Some(Item::Peer(frame, meta)) = q.bulk.pop_front() else {
                        unreachable!()
                    };
                    pending.push_back((frame, meta));
                }
            }
            if pending.is_empty() {
                Work::Idle
            } else {
                Work::MorePeer
            }
        });
        match work {
            Work::Idle => {}
            Work::Entry(entry) => {
                #[cfg(test)]
                if drop_request
                    == Some(request_id(
                        setup.meta.params.seed,
                        entry.meta.client,
                        entry.meta.seq,
                    ))
                {
                    continue;
                }
                if let Err(e) = interactive(
                    cx,
                    store,
                    ropes,
                    setup.meta.params.seed,
                    &observed,
                    rep,
                    evidence,
                    &entry,
                ) {
                    if entry.meta.class == Class::Keystroke {
                        rep.keystrokes_unmaterialized
                            .push((entry.meta.client, entry.meta.seq));
                    }
                    return Err(e);
                }
            }
            Work::MorePeer => {
                let start = Instant::now();
                let Class::Import(k) = pending.front().expect("peer frames").1.class else {
                    unreachable!()
                };
                let frames: Vec<_> = pending.iter().map(|(f, _)| f.as_slice()).collect();
                let (responses, consumed) = store.deliver_slice(
                    &frames,
                    Slice {
                        bytes: BULK_BYTES,
                        time: BULK_SLICE,
                    },
                    &clock,
                )?;
                let elapsed = start.elapsed().as_nanos() as u64;
                let bytes = frames.iter().take(consumed).map(|b| b.len()).sum::<usize>();
                drop(frames);
                let ir = &mut imports[k];
                ir.k = k;
                ir.batches += 1;
                ir.writer_ns += elapsed;
                rep.batches.push(BatchRec {
                    bulk: true,
                    start_ns: sh.clock.rel_ns(start),
                    ops: consumed as u32,
                    bytes: bytes as u32,
                    apply_ns: elapsed,
                    commit_ns: 0,
                    materialize_ns: 0,
                    docs: 0,
                    oversize: bytes > BULK_BYTES,
                    import: Some(k),
                });
                for response in responses {
                    match response {
                        Response::New(State::Admitted) => {
                            ir.admitted += 1;
                            evidence.counts.admitted += 1;
                        }
                        Response::New(State::Parked) => evidence.counts.parked += 1,
                        Response::Duplicate(_) => evidence.counts.duplicates += 1,
                        other => {
                            *evidence
                                .counts
                                .rejected
                                .entry(other.to_string())
                                .or_default() += 1
                        }
                    }
                    if response != Response::New(State::Admitted) {
                        rep.anomalies.push(Anomaly {
                            class: format!("import {k}"),
                            event: response.to_string(),
                        });
                    }
                }
                pending.drain(..consumed);
                ensure!(
                    rep.anomalies.is_empty(),
                    "unexpected production delivery response in import {k}"
                );
            }
            Work::ImportEnd(k) => {
                let start = Instant::now();
                let (doc, name) = &cx.imports[k];
                let text = store
                    .metrics_reader()
                    .text(*doc)?
                    .context("import final cold replay")?;
                let at = Instant::now();
                let ir = &mut imports[k];
                ir.text_matches_oracle = setup.oracles[k].0 == *name && text == setup.oracles[k].1;
                ir.chars = text.chars().count() as u64;
                drop(text);
                rep.materialize
                    .entry("import_final".into())
                    .or_default()
                    .push((sh.clock.rel_ns(start), (at - start).as_nanos() as u64));
                ir.peak_bytes = alloc_count::peak_bytes() as u64;
                ir.live_before_evict = alloc_count::live_bytes() as u64;
                ir.live_after_evict = ir.live_before_evict;
                ir.finish_ns = start.elapsed().as_nanos() as u64;
                ir.writer_ns += ir.finish_ns;
                let _ = cx.done.send((k, Instant::now()));
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn interactive(
    cx: &WriterCtx,
    store: &mut Store,
    ropes: &mut [Rope],
    seed: u64,
    observed: &[deve_model::DocId],
    rep: &mut WriterReport,
    evidence: &mut RunEvidence,
    entry: &Submit,
) -> Result<()> {
    let m = &entry.meta;
    let start = Instant::now();
    let rid = request_id(seed, m.client, m.seq);
    let key = RequestKey {
        creating_key: entry.signer,
        request_id: rid,
    };
    let repo = store.repo();
    let (single_frame, single_id) = ([entry.frame.as_slice()], [entry.id]);
    let (all_frames, all_ids);
    let (frames, ids) = if entry.following.is_empty() {
        (single_frame.as_slice(), single_id.as_slice())
    } else {
        ensure!(m.class != Class::Keystroke, "a keystroke has one frame");
        ensure!(
            entry
                .following
                .iter()
                .all(|s| s.op.signer == entry.signer && s.op.target == entry.target),
            "agent entry frames must share the creating key and hot document"
        );
        all_frames = single_frame
            .into_iter()
            .chain(entry.following.iter().map(|s| s.frame.as_slice()))
            .collect::<Vec<_>>();
        all_ids = single_id
            .into_iter()
            .chain(entry.following.iter().map(|s| s.id))
            .collect::<Vec<_>>();
        (all_frames.as_slice(), all_ids.as_slice())
    };
    let result = settle(
        store,
        repo,
        key,
        frames,
        ids,
        observed,
        &mut evidence.counts,
    );
    let Settled {
        receipt,
        changes,
        scan,
        returned,
    } = match result {
        Ok(done) => done,
        Err(e) => {
            let reason = format!("{e:#}");
            rep.anomalies.push(Anomaly {
                class: writer::group(m.class),
                event: reason,
            });
            return Err(e.context(format!(
                "client {} request {} ({:?})",
                m.client, m.seq, entry.id
            )));
        }
    };
    let Target::Doc(doc) = entry.target else {
        bail!("interactive op must target a hot document")
    };
    let h = cx.hot[&doc];
    let mut completed = Vec::with_capacity(changes.len());
    let mut touched = std::collections::BTreeSet::new();
    let c = cx.shared.clock;
    let mut finish = returned;
    for change in changes {
        let &index = cx
            .hot
            .get(&change.doc)
            .context("observation of a hot document")?;
        let t = Instant::now();
        viewer::apply_changes(&mut ropes[index], &change.changes)?;
        finish = Instant::now();
        let label = if cx.hot_long[index] {
            "viewer_update_hot_long"
        } else {
            "viewer_update_hot_short"
        };
        rep.viewer_update
            .entry(label.into())
            .or_default()
            .push((c.rel_ns(t), (finish - t).as_nanos() as u64));
        touched.insert(index);
        completed.push(change.op);
    }
    ensure!(
        completed == ids,
        "missing or extra viewer completion for {:?}",
        entry.id
    );
    for &i in &touched {
        let doc = observed
            .iter()
            .find(|d| cx.hot[*d] == i)
            .context("touched hot document")?;
        let heads = store.heads(Target::Doc(*doc), BranchId::MAIN)?;
        cx.shared.hot[i].lock().expect("hot view").publish(
            Snapshot {
                at: Instant::now(),
                frontier: Arc::new(heads),
                len: ropes[i].len_chars().try_into()?,
            },
            c.warm_end,
        );
    }
    writer::record(rep, m, finish, start, &c, h as u16);
    evidence.requests.push(RequestEvidence {
        client: m.client,
        seq: m.seq,
        class: m.class,
        scheduled_ns: c.rel_ns(m.scheduled),
        key: rid,
        signer: entry.signer.0,
        digest: receipt.digest,
        fingerprint: receipt.fingerprint,
        batch: rep.batches.len(),
        returned_ns: c.rel_ns(returned),
        viewer_ns: c.rel_ns(finish),
        pending_scan_ns: scan.as_nanos() as u64,
        ops: completed.into_iter().map(|id| id.0).collect(),
    });
    rep.batches.push(BatchRec {
        bulk: false,
        start_ns: c.rel_ns(start),
        ops: ids.len().try_into()?,
        bytes: frames.iter().map(|f| f.len()).sum::<usize>().try_into()?,
        apply_ns: (returned - start).as_nanos() as u64,
        commit_ns: 0,
        materialize_ns: (finish - returned).as_nanos() as u64,
        docs: touched.len() as u16,
        oversize: false,
        import: None,
    });
    evidence.counts.admitted += ids.len() as u64;
    cx.shared.resolved[usize::from(m.client)].fetch_add(1, SeqCst);
    Ok(())
}

struct Settled {
    pub receipt: deve_ledger::store::Receipt,
    pub changes: Vec<deve_ledger::store::AdmittedChanges>,
    scan: std::time::Duration,
    returned: Instant,
}

fn settle(
    store: &mut Store,
    repo: RepoId,
    key: RequestKey,
    frames: &[&[u8]],
    ids: &[OpId],
    observed: &[deve_model::DocId],
    counts: &mut crate::spike2::validate::Counts,
) -> Result<Settled> {
    let digest = RequestV1::signed_entry(repo, frames)?.digest();
    let (answer, changes, scan) =
        store.settle_signed_entry_profiled(key, repo, digest, frames, observed, &clock)?;
    let returned = Instant::now();
    let receipt = match answer {
        Settlement::Receipt(receipt) => receipt,
        Settlement::Waiting { missing } => {
            counts.parked += 1;
            bail!("signed entry waiting on {missing:?}");
        }
        other => bail!("signed entry: {other:?}"),
    };
    if let ReceiptState::Rejected { code, failing } = &receipt.state {
        *counts.rejected.entry(code.clone()).or_default() += 1;
        bail!("signed entry rejected: {code}, failing frame {failing:?}");
    }
    ensure!(
        receipt.repo == repo
            && receipt.key == key
            && receipt.digest == digest
            && receipt.state == ReceiptState::Committed
            && receipt.op_count == ids.len() as u64
            && receipt
                .inline_ops
                .iter()
                .map(|op| op.id)
                .eq(ids.iter().copied()),
        "signed entry receipt disagrees with request: {receipt:?}",
    );
    let duplicates = receipt.inline_ops.iter().filter(|op| !op.new).count();
    counts.duplicates += duplicates as u64;
    ensure!(duplicates == 0, "duplicate in signed entry");
    Ok(Settled {
        receipt,
        changes,
        scan,
        returned,
    })
}
