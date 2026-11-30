//! Measurement 3: a retained internal state alive alongside a rebuild.
//!
//! **Construction** (B3 fix-round review, the counterexample to the old
//! "peak unchanged" claim; kernel module docs, "Memory"), through the
//! public API only:
//!
//! 1. Replay the document. It must end at a single head with no internal
//!    state (asserted).
//! 2. Apply `Undo` of the intent of the first event, which must be a root
//!    insert, at the document's frontier. The first event has index 0, so
//!    the `Undo`'s `low` is 0 and its rebuild starts at the empty version:
//!    the internal state holds the whole document. The `Undo` leaves a
//!    single head, so the state is *retained* rather than dropped
//!    (asserted: `internal_records()` is `Some` and `internal_base()` is
//!    `Some(0)`).
//! 3. Apply a root insert (no parents, position 0). It is a primary op, so
//!    it does not use the retained state, and `k*` is the empty version, so
//!    it rebuilds from there, replaying every event (asserted: `rebuilds`
//!    delta 1, `replayed` delta `n + 1`). The retained state is dropped
//!    only when the insert commits, so during the rebuild both states are
//!    alive: that apply's peak is the measurement.
//!
//! **Baseline:** the same root insert applied to a clone of the replayed
//! document without the `Undo`, so with no state to retain (`replayed`
//! delta `n`).

use super::{HeapWindow, StatsDelta, ensure_fresh, heads, heap_window, replay, timed_apply};
use anyhow::{Context, Result, ensure};
use deve_crdt::text::EgWalkerText;
use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
use serde::{Deserialize, Serialize};

/// Base of the IDs and intents this measurement adds.
const ID_BASE: u64 = 1 << 61;

/// One measured apply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    /// Wall time.
    pub ns: u64,
    /// Stats delta.
    pub stats: StatsDelta,
    /// Heap around the apply.
    pub heap: HeapWindow,
    /// `internal_records()` before the apply.
    pub internal_records_before: Option<usize>,
    /// `internal_records()` after the apply.
    pub internal_records_after: Option<usize>,
    /// `internal_base()` after the apply.
    pub internal_base_after: Option<usize>,
}

/// Measurement 3.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RetainedMeasurement {
    /// The construction, in words.
    pub construction: String,
    /// What is asserted.
    pub assertions: Vec<String>,
    /// Events in the document.
    pub events: usize,
    /// Ops the `Undo` covers (the first event's intent).
    pub cover_ops: usize,
    /// Step 2: the `Undo` that leaves the retained state.
    pub undo: Applied,
    /// Step 3: the root insert while the retained state exists.
    pub root_insert_with_retained: Applied,
    /// Baseline: the same root insert with no retained state.
    pub root_insert_without_retained: Applied,
    /// `undo.heap.live_delta`: what the retained state (and the `Undo`'s
    /// store entry) keeps alive.
    pub retained_bytes: i64,
    /// `root_insert_with_retained.heap.peak_over_before`.
    pub peak_over_before_with_retained: i64,
    /// `root_insert_without_retained.heap.peak_over_before`.
    pub peak_over_before_without_retained: i64,
    /// Peak during the root insert over the live heap before the `Undo`:
    /// both states, on top of the replica without either.
    pub peak_over_before_undo: i64,
    /// `peak_over_before_undo / peak_over_before_without_retained`. The
    /// denominator is the baseline rebuild's extra peak over its own
    /// live-before, not a replica size nor a process peak (B6 review,
    /// finding 17).
    pub peak_ratio: Option<f64>,
    /// Inferred, not observed: how much of the retained state was still
    /// alive at the root insert's peak, `peak_over_before_with_retained -
    /// (peak_over_before_without_retained - retained_bytes)`. It assumes
    /// the rebuild's own allocation profile is the same in both applies
    /// (the same replay, plus the `Undo`). About `retained_bytes` means
    /// the retained state was alive at the peak; about 0 means it was
    /// released before the rebuild peaked. The public API exposes nothing
    /// during an `apply`, so the overlap cannot be checked directly; and
    /// the heap counters are process-wide, so this is recorded, not
    /// asserted (tests run measurements in parallel threads). `None` in a
    /// v1 artifact, which did not record it.
    #[serde(default)]
    pub retained_alive_at_peak_bytes: Option<i64>,
}

fn applied(r: &mut EgWalkerText, e: &TextEvent, what: &str) -> Result<Applied> {
    let internal_records_before = r.internal_records();
    let (res, heap) = heap_window(|| timed_apply(r, e));
    let (ns, stats) = res.map_err(|err| anyhow::anyhow!("{what} failed: {err:?}"))?;
    Ok(Applied {
        ns,
        stats,
        heap,
        internal_records_before,
        internal_records_after: r.internal_records(),
        internal_base_after: r.internal_base(),
    })
}

/// Runs the scenario on `events` (module docs).
pub fn measure(events: &[TextEvent]) -> Result<RetainedMeasurement> {
    let n = events.len();
    let first = events.first().context("an empty document")?;
    ensure!(
        first.text_parents.is_root() && matches!(first.op, TextOp::Insert { .. }),
        "the first event is not a root insert, so the Undo's low need not be 0"
    );
    let base = replay(events).context("replaying the document")?;
    let frontier = heads(events);
    ensure!(
        frontier.len() == 1 && base.internal_records().is_none(),
        "the document does not end at a single head without internal state"
    );
    let key = IntentKey {
        author: first.author,
        intent: first.intent,
    };
    let cover_ops = events
        .iter()
        .filter(|e| e.author == key.author && e.intent == key.intent)
        .filter(|e| matches!(e.op, TextOp::Insert { .. } | TextOp::Delete { .. }))
        .count();
    let (undo_id, root_id) = (OpId::from_u64(ID_BASE + 1), OpId::from_u64(ID_BASE + 2));
    ensure_fresh(events, undo_id)?;
    ensure_fresh(events, root_id)?;
    let undo = TextEvent {
        id: undo_id,
        author: key.author,
        intent: IntentId::from_u64(ID_BASE + 1),
        text_parents: frontier,
        auth_deps: Frontier::root(),
        op: TextOp::Undo { target: key },
    };
    let root = TextEvent {
        id: root_id,
        author: ActorId::from_u64(ID_BASE + 2),
        intent: IntentId::from_u64(ID_BASE + 2),
        text_parents: Frontier::root(),
        auth_deps: Frontier::root(),
        op: TextOp::Insert {
            pos: 0,
            text: "r".to_string(),
        },
    };

    // Baseline first, on its own clone, dropped before the scenario.
    let mut plain = base.clone();
    let without = applied(&mut plain, &root, "the baseline root insert")?;
    drop(plain);
    ensure!(
        without.stats.rebuilds == 1 && without.stats.replayed == n as u64,
        "baseline: expected one rebuild replaying {n} events, got {:?}",
        without.stats
    );

    let mut r = base.clone();
    drop(base);
    let undo_applied = applied(&mut r, &undo, "the Undo")?;
    ensure!(
        undo_applied.stats.rebuilds == 1
            && undo_applied.internal_records_after.is_some()
            && undo_applied.internal_base_after == Some(0),
        "the Undo did not leave a retained state rooted at the empty version: {undo_applied:?}"
    );
    let with = applied(&mut r, &root, "the root insert")?;
    ensure!(
        with.internal_records_before.is_some()
            && with.stats.rebuilds == 1
            && with.stats.replayed == n as u64 + 1
            && with.internal_base_after == Some(0),
        "the root insert did not rebuild from the empty version beside the retained state: {with:?}"
    );
    let peak_over_before_undo = super::signed(with.heap.peak, undo_applied.heap.live_before);
    let base_peak = without.heap.peak_over_before;
    Ok(RetainedMeasurement {
        construction: "replay the document (single head, no state); Undo(intent of event 0) at the frontier, retained at base 0; then a root insert at position 0, which rebuilds from the empty version while the retained state is alive. Baseline: the same root insert on a clone without the Undo.".to_string(),
        assertions: vec![
            "event 0 is a root insert; the document ends at a single head with no internal state".to_string(),
            "the Undo: rebuilds 1, internal_records Some, internal_base Some(0)".to_string(),
            "the root insert: internal state present before, rebuilds 1, replayed n + 1, internal_base Some(0) after".to_string(),
            "the baseline root insert: rebuilds 1, replayed n".to_string(),
        ],
        events: n,
        cover_ops,
        retained_bytes: undo_applied.heap.live_delta,
        peak_over_before_with_retained: with.heap.peak_over_before,
        peak_over_before_without_retained: base_peak,
        peak_over_before_undo,
        peak_ratio: (base_peak > 0).then(|| peak_over_before_undo as f64 / base_peak as f64),
        retained_alive_at_peak_bytes: Some(
            with.heap.peak_over_before - (base_peak - undo_applied.heap.live_delta),
        ),
        undo: undo_applied,
        root_insert_with_retained: with,
        root_insert_without_retained: without,
    })
}
