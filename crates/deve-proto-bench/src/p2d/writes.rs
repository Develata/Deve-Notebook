//! Replay only after the timed worker has finished.
use super::store_cut::{Cut, DB};
use super::{distribution, note_uptime, required};
use crate::args::Args;
use crate::spike2::corpus::sha256_file;
use crate::spike2::frames::ChunkReader;
use anyhow::{Context, Result, ensure};
use deve_ledger::store::{
    Options, RequestStatus, Settlement, Store, WriteTrace, codec::RequestKey,
};
use deve_ledger::{Response, State};
use deve_model::{OpId, SignerKey, request::RequestV1};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};

#[derive(Deserialize)]
struct Run {
    complete: bool,
    writer: Writer,
}

#[derive(Deserialize)]
struct Writer {
    batches: Vec<Batch>,
    production: Production,
}

#[derive(Deserialize)]
struct Batch {
    ops: usize,
    bytes: usize,
    import: Option<usize>,
}

#[derive(Deserialize)]
struct Production {
    requests: Vec<Request>,
    storage_io: [u64; 6],
}

#[derive(Deserialize)]
struct Request {
    batch: usize,
    key: [u8; 16],
    signer: [u8; 32],
    digest: [u8; 32],
    fingerprint: [u8; 32],
    ops: Vec<[u8; 32]>,
}

fn pages(trace: &WriteTrace, size: u64) -> [u64; 6] {
    let mut distinct = BTreeSet::new();
    let (mut bytes, mut visits) = (0, 0);
    for &(offset, len) in &trace.writes {
        if len != 0 {
            let range = offset / size..=(offset + len - 1) / size;
            visits += range.end() - range.start() + 1;
            distinct.extend(range);
        }
        bytes += len;
    }
    let count = distinct.len() as u64;
    [
        trace.writes.len() as u64,
        bytes,
        visits,
        count,
        visits - count,
        trace.syncs,
    ]
}

pub(super) fn run(args: &Args) -> Result<Value> {
    let cut = Cut::read(args)?;
    let raw = required(args, "raw")?;
    let work = required(args, "work-dir")?;
    std::fs::create_dir(work)?;
    let final_dir = work.join("final-copy");
    cut.copy(&final_dir)?;
    let replay_dir = work.join("replay");
    let setup = required(args, "setup-dir")?;
    let seed_journal = "ledger-setup.frames";
    let setup_sha = sha256_file(&setup.join(seed_journal))?;
    ensure!(
        setup_sha == sha256_file(&cut.directory.join(seed_journal))?,
        "M7 setup stream differs"
    );
    std::fs::create_dir(&replay_dir)?;
    std::fs::copy(setup.join(DB), replay_dir.join(DB))?;
    let mut parser = serde_json::Deserializer::from_reader(BufReader::new(File::open(raw)?));
    let run = Run::deserialize(&mut parser)?;
    ensure!(run.complete, "M7 only replays completed workers");
    let imports = cut.directory.join("imports.frames");
    let import_sha = sha256_file(&imports)?;
    ensure!(
        import_sha == cut.meta.frames_sha256,
        "M7 import digest differs"
    );
    let mut imports = cut
        .meta
        .imports
        .iter()
        .map(|s| ChunkReader::open(&imports, s.offset, s.len, 1))
        .collect::<Result<Vec<_>>>()?;
    let original = Store::open(&final_dir, cut.repo.id, Options::default(), &|| None)?;
    let orig_cut = original.metrics_snapshot()?;
    let stats_original = original.metrics_reach_stats()?;
    let mut replay = Store::open(
        &replay_dir,
        cut.repo.id,
        Options {
            replica_budget: args.num("replica-budget", 96 << 20)?,
            ..Options::default()
        },
        &|| None,
    )?;
    let size = super::redb_header::read(&replay_dir.join(DB))?.page_size;
    let trace_path = work.join("successful-writes.jsonl");
    let mut raw_trace = BufWriter::new(File::create(&trace_path)?);
    let mut samples = Vec::with_capacity(run.writer.batches.len());
    let before = replay.storage_io();
    let mut requests = run.writer.production.requests.into_iter();
    replay.metrics_trace_writes();
    note_uptime("M7 recorded worker transaction replay");
    for (i, batch) in run.writer.batches.into_iter().enumerate() {
        if let Some(section) = batch.import {
            let frames = (0..batch.ops)
                .map(|_| {
                    let mut chunk = imports
                        .get_mut(section)
                        .context("M7 section")?
                        .next_chunk()?
                        .context("M7 import exhausted")?;
                    Ok(chunk.pop().unwrap())
                })
                .collect::<Result<Vec<_>>>()?;
            ensure!(frames.iter().map(Vec::len).sum::<usize>() == batch.bytes);
            let frames: Vec<_> = frames.iter().map(Vec::as_slice).collect();
            let answers = replay.deliver_batch(&frames, &|| Some(1))?;
            ensure!(
                answers.len() == batch.ops
                    && answers.iter().all(|a| *a == Response::New(State::Admitted)),
                "M7 import batch {i}"
            );
        } else {
            let entry = requests
                .next()
                .context("M7 interactive request exhausted")?;
            ensure!(entry.batch == i && entry.ops.len() == batch.ops);
            let key = RequestKey {
                creating_key: SignerKey(entry.signer),
                request_id: entry.key,
            };
            let frames = entry
                .ops
                .iter()
                .map(|&id| orig_cut.kept_frame(OpId(id)))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            ensure!(frames.iter().map(Vec::len).sum::<usize>() == batch.bytes);
            let frames: Vec<_> = frames.iter().map(Vec::as_slice).collect();
            ensure!(RequestV1::signed_entry(cut.repo.id, &frames)?.digest() == entry.digest);
            let original_receipt = original.request_status(key, entry.digest)?;
            let RequestStatus::Receipt(original_receipt) = original_receipt else {
                anyhow::bail!("M7 missing original receipt")
            };
            let result =
                replay.settle_signed_entry(key, cut.repo.id, entry.digest, &frames, &|| Some(1))?;
            ensure!(
                original_receipt.fingerprint == entry.fingerprint
                    && result == Settlement::Receipt(original_receipt),
                "M7 receipt differs for batch {i}"
            );
        }
        let trace = replay.metrics_take_writes();
        let tally = pages(&trace, size);
        ensure!(tally[0] > 0 && tally[5] > 0, "M7 trace missed commit {i}");
        serde_json::to_writer(&mut raw_trace, &json!([i, trace.writes, tally[5]]))?;
        raw_trace.write_all(b"\n")?;
        samples.push(tally);
    }
    raw_trace.flush()?;
    ensure!(requests.next().is_none());
    for reader in &mut imports {
        ensure!(
            reader.next_chunk()?.is_none(),
            "M7 unconsumed import frames"
        );
    }
    let after = replay.storage_io();
    let dist: Vec<_> = (0..6)
        .map(|i| distribution(&samples.iter().map(|s| s[i]).collect::<Vec<_>>()))
        .collect();
    ensure!(
        dist[0]["sum"] == after.writes - before.writes
            && dist[1]["sum"] == after.written_bytes - before.written_bytes
            && dist[5]["sum"] == after.syncs - before.syncs,
        "M7 trace reconciliation"
    );
    ensure!(replay.metrics_snapshot()?.states()? == orig_cut.states()?);
    let stats_replay = replay.metrics_reach_stats()?;
    ensure!(
        stats_original
            .iter()
            .map(|(name, s)| (*name, s[0]))
            .eq(stats_replay.iter().map(|(name, s)| (*name, s[0]))),
        "M7 replay reach table row counts differ"
    );
    replay.close()?;
    drop(orig_cut);
    original.close()?;
    Ok(json!({
        "label":"verified", "cache":"fresh redb handle on setup copy, no concurrent reader; OS cache retained",
        "input_store_sha256":cut.sha,"raw_stream_sha256":sha256_file(raw)?,"setup_frames_sha256":setup_sha,"import_frames_sha256":import_sha,
        "write_trace_sha256":sha256_file(&trace_path)?,"page_size_bytes":size,
        "whole_file_stats":{"write_calls":dist[0],"written_bytes":dist[1],"file_pages_covered":dist[2],
            "distinct_pages_per_tx":dist[3],"rewrites_within_tx":dist[4],"syncs":dist[5]},
        "timed_worker_storage_io_including_open":run.writer.production.storage_io,
        "table_stat_fields":["rows","tree_height","leaf_pages","branch_pages","stored_bytes","metadata_bytes","fragmented_bytes"],
        "original_snapshot":stats_original,"replay_snapshot":stats_replay,
        "index_attribution":{"label":"unverified",
            "reason":"redb 5.0.0 CachedFile::flush_lowest_priority flushes required buffers with only file offsets and bytes. TableTree::visit_all_pages visits pages through the table definitions and their current roots. An evicted page may be released or reused before a commit publishes that directory. The backend lacks a table or allocation identity at the time of write, and final root traversal cannot classify such versions. The exact per-table write attribution needs an internal owner trace."},
        "reconciled":"successful trace calls, bytes and syncs equal the counting backend deltas over replay transactions",
        "memory":super::resident(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m7_counts_cross_page_and_rewritten_page_spans() {
        let trace = WriteTrace {
            writes: vec![(0, 512), (4095, 2), (4096, 4096), (8192, 0)],
            syncs: 2,
        };
        assert_eq!(pages(&trace, 4096), [4, 4610, 4, 2, 2, 2]);
    }
}
