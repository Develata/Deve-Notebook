//! Measurement 2b: undoing a fresh delete of old text, `k` typed edits
//! later. It separates the age of the deleted text from the distance `k`,
//! which measurement 2 cannot: on C2 every delete it picks removes recently
//! typed text.
//!
//! **Construction.** The document is replayed once into a base replica.
//! The deleted character is the visible character whose insert event has
//! the smallest index (the oldest surviving text), at its first position;
//! its insert index and age (`n - index`) are recorded. Per `k` and per
//! sample, on a fresh clone of the base replica:
//!
//! 1. a Delete of that one character, by a fresh author and intent, with
//!    the document's frontier as parents (asserted: fast path);
//! 2. `k` typed edits, a forward typing run: edit `e` inserts one
//!    character at position `e` on the current head, right after the
//!    previous edit's character, each its own intent (asserted: fast path;
//!    before the Undo the replica holds no internal state);
//! 3. the measured apply: an `Undo` of the delete's intent at the head.
//!
//! The edits type forward on purpose. A first run with every edit at
//! position 0 (typing backwards) made the rebuild's replay of the edits
//! superlinear, about quadratic from `k = 10³` to `10⁴` (Mac, C2: the
//! `Undo` took 2.6–3.2 s at `k = 10⁴` against 0.11 s at `k = 0`, for 10⁴
//! more replayed events). That is a separate cost, and it would have
//! hidden the one this measurement isolates; it is not studied here.
//!
//! **Why the replay length is age + k** (kernel module docs, "Delete
//! targets", "Complexity"). A fast-path delete gets the exact `low`: the
//! event index of the smallest character number it removes, here the
//! insert's index. The `Undo`'s `low` is that, so the base check puts the
//! rebuild at a critical prefix at or below the insert: it replays at
//! least the `age` events from the insert to the end of the document, the
//! delete, and the `k` edits. Asserted: a `rebuilds` delta of 1, a
//! `replayed` delta of at least `age + 1 + k`, and exactly one character
//! shown and none hidden.

use super::{HeapWindow, StatsDelta, ensure_fresh, heads, heap_window, replay, timed_apply};
use crate::stats::{Percentiles, percentiles};
use anyhow::{Context, Result, ensure};
use deve_crdt::text::TextReplica;
use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Base of the IDs, authors and intents this measurement adds.
const ID_BASE: u64 = 1 << 62;

/// The oldest visible character of the replayed document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Its visible position at the document's frontier.
    pub position: u32,
    /// Index of its insert event in the document.
    pub insert_index: usize,
    /// `n - insert_index`: events from the insert to the end of the
    /// document, the insert included.
    pub insert_age: usize,
    /// Visible characters in the document.
    pub visible_chars: usize,
}

/// One sample.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    /// Wall time of the `Undo`'s apply.
    pub ns: u64,
    /// Stats delta of the `Undo`.
    pub stats: StatsDelta,
    /// Heap around the `Undo`; `live_before` includes the clone.
    pub heap: HeapWindow,
    /// `internal_base()` after the `Undo`: the base its rebuild used.
    pub internal_base_after: Option<usize>,
}

/// One `k`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KResult {
    /// Typed edits between the delete and the `Undo`.
    pub k: usize,
    /// The lower bound on `replayed` the scenario implies: `age + 1 + k`.
    pub min_replayed: u64,
    /// The samples.
    pub samples: Vec<Sample>,
    /// Percentiles of the samples' times.
    pub ns_summary: Percentiles,
}

/// Measurement 2b.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldTextMeasurement {
    /// The construction, in words.
    pub construction: String,
    /// What is asserted.
    pub assertions: Vec<String>,
    /// Events in the document.
    pub events: usize,
    /// The deleted character.
    pub target: Target,
    /// Fresh clones per `k`.
    pub reps: usize,
    /// One entry per `k`.
    pub ks: Vec<KResult>,
}

/// The oldest visible character of the replica of `events` (module docs).
pub fn pick_target(events: &[TextEvent], visible_ids: &[OpId]) -> Result<Target> {
    let index: HashMap<OpId, usize> = events.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
    let (position, insert_index) = visible_ids
        .iter()
        .enumerate()
        .map(|(p, id)| (p, index[id]))
        .min_by_key(|&(p, i)| (i, p))
        .context("the document is empty")?;
    Ok(Target {
        position: u32::try_from(position)?,
        insert_index,
        insert_age: events.len() - insert_index,
        visible_chars: visible_ids.len(),
    })
}

fn event(id: u64, author: ActorId, intent: u64, parents: Frontier, op: TextOp) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author,
        intent: IntentId::from_u64(intent),
        text_parents: parents,
        auth_deps: Frontier::root(),
        op,
    }
}

/// Where the `k` typed edits go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Typing {
    /// Edit `e` at position `e`: typing forward, as measurement 2b does.
    Forward,
    /// Every edit at position 0: typing backwards. B6.4 saw the rebuild's
    /// replay of these become about quadratic (module docs); Phase 2's P0
    /// measures it (`docs/work/2.md`, P0).
    AtZero,
}

/// Measures every `k` in `ks`, `reps ≥ 1` samples each, typing forward.
pub fn measure(events: &[TextEvent], ks: &[usize], reps: usize) -> Result<OldTextMeasurement> {
    measure_with(events, ks, reps, Typing::Forward)
}

/// [`measure`], with the typed edits placed by `typing`.
pub fn measure_with(
    events: &[TextEvent],
    ks: &[usize],
    reps: usize,
    typing: Typing,
) -> Result<OldTextMeasurement> {
    ensure!(reps >= 1, "at least one rep");
    let base = replay(events).context("replaying the document")?;
    let n = events.len();
    let visible: Vec<OpId> = base.visible().iter().map(|c| c.id.op).collect();
    let target = pick_target(events, &visible)?;
    drop(visible);
    let deleter = ActorId::from_u64(ID_BASE);
    let typist = ActorId::from_u64(ID_BASE + 1);
    let del_id = ID_BASE + 2;
    let undo_id = ID_BASE + 3;
    let delete = event(
        del_id,
        deleter,
        del_id,
        heads(events),
        TextOp::Delete {
            pos: target.position,
            len: 1,
        },
    );
    for id in [del_id, undo_id] {
        ensure_fresh(events, OpId::from_u64(id))?;
    }
    let mut out = Vec::with_capacity(ks.len());
    for &k in ks {
        // The edits get IDs above the Undo's; the trace's IDs are far below.
        let first_edit = ID_BASE + 4;
        // Forward: edit `e` goes to position `e`; the document has at least
        // `e` visible characters then (the previous edits), so it is in
        // range. At zero: position 0 is always in range.
        let edits: Vec<TextEvent> = (0..k as u64)
            .map(|e| {
                let parent = if e == 0 { del_id } else { first_edit + e - 1 };
                let pos = match typing {
                    Typing::Forward => u32::try_from(e)?,
                    Typing::AtZero => 0,
                };
                Ok(event(
                    first_edit + e,
                    typist,
                    first_edit + e,
                    Frontier::from([OpId::from_u64(parent)]),
                    TextOp::Insert {
                        pos,
                        text: "z".to_string(),
                    },
                ))
            })
            .collect::<Result<_>>()?;
        let head = if k == 0 {
            del_id
        } else {
            first_edit + k as u64 - 1
        };
        let undo = event(
            undo_id,
            deleter,
            undo_id,
            Frontier::from([OpId::from_u64(head)]),
            TextOp::Undo {
                target: IntentKey {
                    author: deleter,
                    intent: IntentId::from_u64(del_id),
                },
            },
        );
        let min_replayed = (target.insert_age + 1 + k) as u64;
        let mut samples = Vec::with_capacity(reps);
        for _ in 0..reps {
            let mut r = base.clone();
            let before = r.stats();
            r.apply(&delete)
                .map_err(|e| anyhow::anyhow!("the delete failed: {e:?}"))?;
            for e in &edits {
                r.apply(e)
                    .map_err(|err| anyhow::anyhow!("a typed edit failed: {err:?}"))?;
            }
            let setup = StatsDelta::between(&before, &r.stats());
            ensure!(
                setup.fast_path == 1 + k as u64 && setup.rebuilds == 0,
                "k = {k}: the delete and the edits did not all take the fast path: {setup:?}"
            );
            ensure!(
                r.internal_records().is_none(),
                "k = {k}: an internal state exists before the Undo"
            );
            let (res, heap) = heap_window(|| timed_apply(&mut r, &undo));
            let (ns, stats) =
                res.map_err(|e| anyhow::anyhow!("k = {k}: the Undo failed: {e:?}"))?;
            ensure!(
                stats.rebuilds == 1
                    && stats.replayed >= min_replayed
                    && stats.chars_shown == 1
                    && stats.chars_hidden == 0,
                "k = {k}: expected one rebuild replaying at least {min_replayed} events and one character shown, got {stats:?}"
            );
            samples.push(Sample {
                ns,
                stats,
                heap,
                internal_base_after: r.internal_base(),
            });
        }
        let times: Vec<u64> = samples.iter().map(|s| s.ns).collect();
        out.push(KResult {
            k,
            min_replayed,
            ns_summary: percentiles(&times).context("no samples")?,
            samples,
        });
    }
    let typed = match typing {
        Typing::Forward => "typing forward from position 0",
        Typing::AtZero => "each at position 0 (typing backwards)",
    };
    Ok(OldTextMeasurement {
        construction: format!("replay the document; pick the visible character with the smallest insert index (first position); per k and sample, on a fresh clone: Delete it (len 1, fresh author and intent, at the frontier), k one-character inserts {typed} on the head, then the measured Undo of the delete's intent"),
        assertions: vec![
            "the delete and the k edits: fast_path delta 1 + k, rebuilds 0; no internal state before the Undo".to_string(),
            "the Undo: rebuilds 1, replayed >= insert_age + 1 + k, chars_shown 1, chars_hidden 0".to_string(),
        ],
        events: n,
        target,
        reps,
        ks: out,
    })
}
