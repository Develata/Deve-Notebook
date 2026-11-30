//! Measurement 2: an `Undo` of the transaction containing a delete `k`
//! events back.
//!
//! **What is undone** (B6 review, finding 16). The `Undo` targets the
//! chosen delete's intent, and [`crate::convert::convert`] gives one intent
//! per transaction, so it undoes the whole transaction that contains the
//! delete: every insert and delete of it (on C2 at `k = 100`, 15 deletes
//! and 31 inserts). Times and replay lengths belong to that transaction,
//! not to the delete alone; measurement 2b ([`super::old_text`]) isolates
//! one delete with its own intent.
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
//! **Why it costs a replay** (kernel module docs, "Complexity", "Control
//! op"; spec §3.3, "Equivalent representations"). A control op always goes
//! through an internal state. Exact delete targets are not kept across
//! clearing, so the `Undo`'s `low` is at or below the insert of the oldest
//! character its cover can show or hide, and the base check puts the
//! rebuild at or below it: the rebuild replays at least the `k` events
//! after the delete, plus those between that insert and the delete: most
//! of the history if old text was involved, a few events if it was recent
//! (as for every transaction this rule picks on C2). The base replica has
//! no internal state (a single head clears it; asserted), so the apply
//! must rebuild.
//!
//! **Asserted per sample:** a `rebuilds` delta of 1, a `replayed` delta of
//! at least the real distance, and `undone()` after the apply is exactly
//! the transaction's inserts and deletes, by `OpId`, each covered by this
//! `Undo` alone. A `k` for which any of this fails is recorded as
//! `did_not_occur` with the reason and no numbers.

use super::{HeapWindow, StatsDelta, ensure_fresh, heads, heap_window, replay, timed_apply};
use crate::stats::{Percentiles, percentiles};
use anyhow::{Context, Result, ensure};
use deve_crdt::text::TextReplica;
use deve_model::{IntentId, IntentKey, OpId, TextEvent, TextOp};
use serde::{Deserialize, Serialize};

/// What this measurement is (B6 review, finding 16).
pub const LABEL: &str = "Undo of the transaction containing the delete k events back (its intent is the whole transaction's; see cover_deletes and cover_inserts). Measurement 2b isolates one delete.";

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
    /// Inserts and deletes of its intent (the `Undo`'s cover): the whole
    /// transaction containing the delete.
    pub cover_ops: Option<usize>,
    /// Deletes in the cover (`None`: not run, or a v1 artifact, which did
    /// not record it).
    #[serde(default)]
    pub cover_deletes: Option<usize>,
    /// Inserts in the cover (as `cover_deletes`).
    #[serde(default)]
    pub cover_inserts: Option<usize>,
    /// Event indices of the cover, ascending; asserted equal, as `OpId`s,
    /// to the ops `undone()` reports after every sample (as
    /// `cover_deletes`).
    #[serde(default)]
    pub cover_indices: Option<Vec<usize>>,
    /// The samples (empty unless measured).
    pub samples: Vec<Sample>,
    /// Percentiles of the samples' times.
    pub ns_summary: Option<Percentiles>,
}

/// Measurement 2.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldDeleteMeasurement {
    /// What the measurement is: an `Undo` of the transaction containing
    /// the delete, not of the delete alone (`None` in a v1 artifact).
    #[serde(default)]
    pub label: Option<String>,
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
        cover_deletes: None,
        cover_inserts: None,
        cover_indices: None,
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
        // The transaction's inserts and deletes: the `Undo` is at the
        // document's frontier, so all of them are in its replay past.
        let cover_indices: Vec<usize> = (0..n)
            .filter(|&j| events[j].author == key.author && events[j].intent == key.intent)
            .filter(|&j| matches!(events[j].op, TextOp::Insert { .. } | TextOp::Delete { .. }))
            .collect();
        let cover_ops = cover_indices.len();
        let cover_deletes = cover_indices
            .iter()
            .filter(|&&j| matches!(events[j].op, TextOp::Delete { .. }))
            .count();
        let mut want: Vec<OpId> = cover_indices.iter().map(|&j| events[j].id).collect();
        want.sort_unstable();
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
        for _ in 0..reps {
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
            // Exactly the transaction's ops are undone, each by this Undo
            // alone (the base replica has no other control op).
            let undone = r.undone();
            let mut got: Vec<OpId> = undone.iter().map(|u| u.op).collect();
            got.sort_unstable();
            if got != want || undone.iter().any(|u| u.covered_by != [id]) {
                failure = Some(format!(
                    "undone() is not exactly the transaction's {cover_ops} ops covered by this Undo: {undone:?}"
                ));
                break;
            }
            drop(undone);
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
            cover_deletes: Some(cover_deletes),
            cover_inserts: Some(cover_ops - cover_deletes),
            cover_indices: Some(cover_indices),
            ns_summary: percentiles(&times),
            samples,
        });
    }
    Ok(OldDeleteMeasurement {
        label: Some(LABEL.to_string()),
        construction: "replay the document once; per k pick the delete at index n-k, or the nearest older delete; apply Undo(its intent, i.e. its transaction) by its author at the document frontier to a fresh clone per sample".to_string(),
        assertions: vec![
            "the base replica holds no internal state".to_string(),
            "per sample: rebuilds delta 1, replayed delta >= the real distance".to_string(),
            "per sample: undone() is exactly the transaction's inserts and deletes, by OpId, each covered by this Undo alone".to_string(),
        ],
        events: n,
        reps,
        ks: out,
    })
}
