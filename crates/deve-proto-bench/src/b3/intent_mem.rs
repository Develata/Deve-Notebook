//! Measurement 4: memory per intent.
//!
//! **Construction.** The document's events carry one intent per
//! transaction (as [`crate::convert::convert`] assigns them). A copy gets
//! one intent per op: event `i` gets intent `i`, so every `(author,
//! intent)` key is distinct. Neither intent field changes positions,
//! parents or IDs, so both replays give the same text (asserted).
//!
//! **Why it measures the per-intent cost** (kernel module docs, "Memory":
//! "one intent-map entry per distinct intent key"; B3 open follow-ups:
//! about +8.5 MB on C2). The two replays differ only in the number of
//! distinct intent keys, so the difference of the replicas' live heaps is
//! what those extra keys cost: the intent map's entries and the intent
//! chains behind them.
//!
//! **Method.** Both event vectors are built before any sample. In one
//! process, for per-transaction, per-op, then per-transaction again: sample
//! the live heap, replay into a fresh replica, sample again (the replica's
//! live bytes are the difference), only then read its text, and drop the
//! replica before the next run. The repeat shows whether the baseline
//! drifts.
//!
//! **Reference run (beyond the contract).** The intent map is a hash table
//! that grows in powers of two, so two key counts within one capacity step
//! cost the same bytes, and the per-transaction/per-op difference can be 0
//! (it is on C2: 134,476 and 160,700 keys). A fourth replay with a single
//! intent for every op (one key per author) gives the whole cost of the
//! per-transaction keys, from which a per-key figure follows.

use super::{HeapWindow, heap_window, replay};
use anyhow::{Result, ensure};
use deve_crdt::text::{TextReplica, to_string};
use deve_model::{IntentId, TextEvent};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The events with one intent per op: event `i` gets intent `i`.
pub fn per_op_intents(events: &[TextEvent]) -> Vec<TextEvent> {
    events
        .iter()
        .enumerate()
        .map(|(i, e)| TextEvent {
            intent: IntentId::from_u64(i as u64),
            ..e.clone()
        })
        .collect()
}

/// The events with one intent for every op (intent 0): one key per author.
pub fn single_intent(events: &[TextEvent]) -> Vec<TextEvent> {
    events
        .iter()
        .map(|e| TextEvent {
            intent: IntentId::from_u64(0),
            ..e.clone()
        })
        .collect()
}

/// Number of distinct `(author, intent)` keys.
pub fn distinct_keys(events: &[TextEvent]) -> usize {
    events
        .iter()
        .map(|e| (e.author, e.intent))
        .collect::<BTreeSet<_>>()
        .len()
}

/// The C2 replica's live heap after replay in B2, before B3: exactly
/// `egwalker.apply_pass.replica_live_bytes` of the B2 artifact
/// `docs/research/2026-11-22-b2-C2.json` (`docs/work/1b.md` rounds it to
/// 15.1 MB). Same method: live heap after the replay minus the live heap
/// before it, with the events already built.
pub const B2_C2_REPLICA_BYTES: u64 = 15_107_713;

/// SHA-256 of the C2 bytes B2 measured (`traces.sha256`, and the B2
/// artifact's `trace.sha256`). The comparison is made only for a document
/// whose bytes read hash to this.
pub const B2_C2_SHA256: &str = "130f86013d72b558571d0a41edd9d56024a04b47311210dabeca99217b608154";

/// The C2 replica after B3 against B2: the "+8.5 MB" of the B3 open
/// follow-ups, split with the single-intent run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct B2Comparison {
    /// What this is, and which part is inferred.
    pub note: String,
    /// [`B2_C2_REPLICA_BYTES`], exact, from the B2 artifact.
    pub b2_replica_bytes: u64,
    /// `per_txn.heap.live_delta` now.
    pub b3_replica_bytes: i64,
    /// `b3_replica_bytes - b2_replica_bytes`.
    pub growth_bytes: i64,
    /// Inferred: `per_txn - single_intent`, the per-transaction intent keys.
    pub intent_keys_bytes: i64,
    /// Inferred: `single_intent - b2_replica_bytes`, the other B3
    /// structures (intent links, effect counts, undo records and the like).
    pub other_b3_bytes: i64,
}

/// One replay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntentRun {
    /// Distinct `(author, intent)` keys in the events.
    pub intent_keys: usize,
    /// Heap around the replay: `live_delta` is the replica's live heap.
    pub heap: HeapWindow,
}

/// Measurement 4.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IntentMemMeasurement {
    /// The construction, in words.
    pub construction: String,
    /// What is asserted.
    pub assertions: Vec<String>,
    /// Events in the document.
    pub events: usize,
    /// One intent per transaction.
    pub per_txn: IntentRun,
    /// One intent per op.
    pub per_op: IntentRun,
    /// One intent per transaction again, after the per-op run.
    pub per_txn_repeat: IntentRun,
    /// Reference: one intent for every op (module docs).
    pub single_intent: IntentRun,
    /// `per_op.heap.live_delta - per_txn.heap.live_delta`.
    pub difference_bytes: i64,
    /// `per_op.intent_keys - per_txn.intent_keys`.
    pub extra_intent_keys: i64,
    /// `difference_bytes / extra_intent_keys`.
    pub bytes_per_extra_intent: Option<f64>,
    /// `(per_txn.heap.live_delta - single_intent.heap.live_delta) /
    /// (per_txn.intent_keys - single_intent.intent_keys)`: the average cost
    /// of a per-transaction key, hash-table slack included.
    pub bytes_per_txn_intent_vs_single: Option<f64>,
    /// Whether the replayed text matched the trace's `endContent` (`None`
    /// without a trace).
    pub end_content_matched: Option<bool>,
    /// The comparison with B2, on the C2 trace only.
    pub b2_comparison: Option<B2Comparison>,
}

fn one(events: &[TextEvent]) -> Result<(IntentRun, String)> {
    let intent_keys = distinct_keys(events);
    let (r, heap) = heap_window(|| replay(events));
    let r = r?;
    // Read the text only after the sample, and drop the replica (and with
    // it nothing else) before the next run's baseline.
    let text = to_string(&r.visible());
    drop(r);
    Ok((IntentRun { intent_keys, heap }, text))
}

/// Runs the measurement on `events` (intent per transaction).
/// `b2_replica_bytes` is the same document's replica in B2, if known
/// ([`B2_C2_REPLICA_BYTES`] for C2).
pub fn measure(
    events: &[TextEvent],
    end_content: Option<&str>,
    b2_replica_bytes: Option<u64>,
) -> Result<IntentMemMeasurement> {
    let per_op_events = per_op_intents(events);
    let single_events = single_intent(events);
    let (per_txn, text_txn) = one(events)?;
    let (per_op, text_op) = one(&per_op_events)?;
    ensure!(
        text_txn == text_op,
        "one intent per op changed the replayed text"
    );
    drop(text_op);
    let (per_txn_repeat, text_repeat) = one(events)?;
    ensure!(text_txn == text_repeat, "the repeat changed the text");
    drop(text_repeat);
    let (single, text_single) = one(&single_events)?;
    ensure!(
        text_txn == text_single,
        "a single intent changed the replayed text"
    );
    let fewer_keys = per_txn.intent_keys as i64 - single.intent_keys as i64;
    let single_diff = per_txn.heap.live_delta - single.heap.live_delta;
    let difference_bytes = per_op.heap.live_delta - per_txn.heap.live_delta;
    let extra_intent_keys = per_op.intent_keys as i64 - per_txn.intent_keys as i64;
    let b2_comparison = b2_replica_bytes.map(|b2| {
        let b2_signed = i64::try_from(b2).unwrap_or(i64::MAX);
        B2Comparison {
            note: "Enabled because document.sha256 equals the C2 digest B2 measured. The +8.5 MB of the B3 open follow-ups is the C2 replica's live heap after B3 against B2 (b2_replica_bytes = replica_live_bytes of docs/research/2026-11-22-b2-C2.json, exact; 15.1 MB in docs/work/1b.md). Measured: b3_replica_bytes, in this process; b2_replica_bytes in B2's own process and build. Inferred, not measured directly: the split into the per-transaction intent keys (per_txn - single_intent, the intent_last hash map) and the other B3 structures (single_intent - b2_replica_bytes, which also absorbs any non-B3 change since B2).".to_string(),
            b2_replica_bytes: b2,
            b3_replica_bytes: per_txn.heap.live_delta,
            growth_bytes: per_txn.heap.live_delta - b2_signed,
            intent_keys_bytes: single_diff,
            other_b3_bytes: single.heap.live_delta - b2_signed,
        }
    });
    Ok(IntentMemMeasurement {
        b2_comparison,
        construction: "replay the events with one intent per transaction, then a copy with event i given intent i, then the first again, then (reference) a copy with intent 0 for every op; each into a fresh replica dropped before the next".to_string(),
        assertions: vec![
            "the per-op replay's text equals the per-transaction replay's".to_string(),
            "the repeat's and the single-intent replay's texts equal the first".to_string(),
        ],
        bytes_per_txn_intent_vs_single: (fewer_keys > 0)
            .then(|| single_diff as f64 / fewer_keys as f64),
        single_intent: single,
        events: events.len(),
        bytes_per_extra_intent: (extra_intent_keys > 0)
            .then(|| difference_bytes as f64 / extra_intent_keys as f64),
        end_content_matched: end_content.map(|c| c == text_txn),
        per_txn,
        per_op,
        per_txn_repeat,
        difference_bytes,
        extra_intent_keys,
    })
}
