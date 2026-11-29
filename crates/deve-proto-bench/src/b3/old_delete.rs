//! Measurement 2: undoing an old delete, `k` events back.
//!
//! **Construction.** The document is replayed once into a base replica.
//! For each `k`, the delete is the event at index `n - k` (so `k` counts
//! from the end, the last event being 1 back) if it is a delete, else the
//! nearest delete before it, scanning toward older events; its index and
//! real distance `n - index` are recorded. An `Undo` of that delete's
//! intent, by the same author, with the document's frontier as parents, is
//! applied to a fresh clone of the base replica per sample, so the samples
//! do not interact.
//!
//! **Why it costs a long replay** (kernel module docs, "Complexity",
//! "Control op"; spec §3.3, "Equivalent representations"). A control op
//! always goes through an internal state. The delete's exact targets are
//! not kept across clearing, so the `Undo`'s `low` is at or below the
//! insert of the oldest character the delete removed, and the base check
//! puts the rebuild at or below that insert: the rebuild replays at least
//! the `k` events after the delete, plus those between the deleted text's
//! insert and the delete: most of the history if old text was deleted, a
//! few events if the text was recent (as for every delete this rule picks
//! on C2). The base replica has no internal state (a
//! single head clears it; asserted), so the apply must rebuild.
//!
//! **Asserted per sample:** a `rebuilds` delta of 1 and a `replayed` delta
//! of at least the real distance. The `Undo`'s cover, read from `undone()`
//! after the first sample, must equal the intent's inserts and deletes in
//! the document. A `k` for which any of this fails is recorded as
//! `did_not_occur` with the reason and no numbers.

use super::{HeapWindow, StatsDelta, ensure_fresh, heads, heap_window, replay, timed_apply};
use crate::stats::{Percentiles, percentiles};
use anyhow::{Context, Result, ensure};
use deve_crdt::text::TextReplica;
use deve_model::{IntentId, IntentKey, OpId, TextEvent, TextOp};
use serde::{Deserialize, Serialize};

/// Base of the IDs and intents of the `Undo`s this measurement adds.
const UNDO_BASE: u64 = 1 << 60;

/// Outcome of one `k`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Measured as described.
    Measured,
    /// Not run: no such event or no delete at or before it.
    NotRun,
    /// Run, but the kernel did not take the path the scenario is about.
    DidNotOccur,
}

/// One sample: one `Undo` applied to a fresh clone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    /// Wall time of the apply.
    pub ns: u64,
    /// Stats delta of the apply.
    pub stats: StatsDelta,
    /// Heap around the apply; `live_before` includes the clone.
    pub heap: HeapWindow,
    /// `internal_base()` after the apply: the base the rebuild used (the
    /// state is retained at the single head the `Undo` leaves).
    pub internal_base_after: Option<usize>,
    /// `internal_records()` after the apply.
    pub internal_records_after: Option<usize>,
}

/// One `k`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KResult {
    /// The requested distance from the end.
    pub k: usize,
    /// The outcome.
    pub status: Status,
    /// Why it was not run or did not occur.
    pub reason: Option<String>,
    /// Index of the chosen delete in the document.
    pub chosen_index: Option<usize>,
    /// `n - chosen_index`, the real distance.
    pub distance: Option<usize>,
    /// The chosen delete's length.
    pub delete_len: Option<u32>,
    /// Inserts and deletes of its intent (the `Undo`'s cover).
    pub cover_ops: Option<usize>,
    /// The samples (empty unless measured).
    pub samples: Vec<Sample>,
    /// Percentiles of the samples' times.
    pub ns_summary: Option<Percentiles>,
}

/// Measurement 2.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldDeleteMeasurement {
    /// The construction, in words.
    pub construction: String,
    /// What is asserted.
    pub assertions: Vec<String>,
    /// Events in the document.
    pub events: usize,
    /// Samples (fresh clones) per `k`.
    pub reps: usize,
    /// One entry per `k`.
    pub ks: Vec<KResult>,
}

/// The delete `k` events from the end (module docs), or `None`.
pub fn pick_delete(events: &[TextEvent], k: usize) -> Option<usize> {
    let n = events.len();
    if k == 0 || k > n {
        return None;
    }
    (0..=n - k)
        .rev()
        .find(|&i| matches!(events[i].op, TextOp::Delete { .. }))
}

fn not_run(k: usize, reason: String) -> KResult {
    KResult {
        k,
        status: Status::NotRun,
        reason: Some(reason),
        chosen_index: None,
        distance: None,
        delete_len: None,
        cover_ops: None,
        samples: Vec::new(),
        ns_summary: None,
    }
}

/// Measures every `k` in `ks`, `reps ≥ 1` samples each.
pub fn measure(events: &[TextEvent], ks: &[usize], reps: usize) -> Result<OldDeleteMeasurement> {
    ensure!(reps >= 1, "at least one rep");
    let base = replay(events).context("replaying the document")?;
    ensure!(
        base.internal_records().is_none(),
        "the base replica holds an internal state, so an Undo might reuse it instead of rebuilding"
    );
    let frontier = heads(events);
    let n = events.len();
    let mut out = Vec::with_capacity(ks.len());
    for &k in ks {
        let Some(i) = pick_delete(events, k) else {
            out.push(not_run(
                k,
                format!("no delete at or before index n - k (n = {n})"),
            ));
            continue;
        };
        let del = &events[i];
        let TextOp::Delete { len, .. } = del.op else {
            unreachable!("pick_delete returns deletes")
        };
        let key = IntentKey {
            author: del.author,
            intent: del.intent,
        };
        let cover_ops = events
            .iter()
            .filter(|e| e.author == key.author && e.intent == key.intent)
            .filter(|e| matches!(e.op, TextOp::Insert { .. } | TextOp::Delete { .. }))
            .count();
        let id = OpId::from_u64(UNDO_BASE + k as u64);
        ensure_fresh(events, id)?;
        let undo = TextEvent {
            id,
            author: key.author,
            intent: IntentId::from_u64(UNDO_BASE + k as u64),
            text_parents: frontier.clone(),
            auth_deps: deve_model::Frontier::root(),
            op: TextOp::Undo { target: key },
        };
        let distance = n - i;
        let mut samples = Vec::with_capacity(reps);
        let mut failure = None;
        for rep in 0..reps {
            let mut r = base.clone();
            let (res, heap) = heap_window(|| timed_apply(&mut r, &undo));
            let (ns, stats) =
                res.map_err(|e| anyhow::anyhow!("k = {k}: the Undo failed: {e:?}"))?;
            if stats.rebuilds != 1 || stats.replayed < distance as u64 {
                failure = Some(format!(
                    "expected one rebuild replaying at least {distance} events, got {stats:?}"
                ));
                break;
            }
            if rep == 0 {
                let covered = r
                    .undone()
                    .iter()
                    .filter(|u| u.covered_by.contains(&id))
                    .count();
                if covered != cover_ops {
                    failure = Some(format!(
                        "the Undo covers {covered} ops, the intent has {cover_ops}"
                    ));
                    break;
                }
            }
            samples.push(Sample {
                ns,
                stats,
                heap,
                internal_base_after: r.internal_base(),
                internal_records_after: r.internal_records(),
            });
        }
        let (status, samples) = match &failure {
            Some(_) => (Status::DidNotOccur, Vec::new()),
            None => (Status::Measured, samples),
        };
        let times: Vec<u64> = samples.iter().map(|s| s.ns).collect();
        out.push(KResult {
            k,
            status,
            reason: failure,
            chosen_index: Some(i),
            distance: Some(distance),
            delete_len: Some(len),
            cover_ops: Some(cover_ops),
            ns_summary: percentiles(&times),
            samples,
        });
    }
    Ok(OldDeleteMeasurement {
        construction: "replay the document once; per k pick the delete at index n-k, or the nearest older delete; apply Undo(its intent) by its author at the document frontier to a fresh clone per sample".to_string(),
        assertions: vec![
            "the base replica holds no internal state".to_string(),
            "per sample: rebuilds delta 1, replayed delta >= the real distance".to_string(),
            "the Undo's cover (from undone()) equals the intent's inserts and deletes".to_string(),
        ],
        events: n,
        reps,
        ks: out,
    })
}
