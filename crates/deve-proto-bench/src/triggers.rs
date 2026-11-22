//! The B2 triggers of `docs/work/1b.md`, evaluated exactly as defined there.
//!
//! Verdict vocabulary: `pass` means the trigger does **not** fire on this
//! trace; `fail` means it fires (B2 runs if any trace fails any trigger);
//! `not_evaluated` means the measurement needed was absent or, for a capped
//! run, did not exceed the threshold so no verdict is possible.

use crate::measure::EgWalkerRun;
use serde::{Deserialize, Serialize};

/// Decimal megabytes, the stricter reading of the plan's "MB".
const MB: f64 = 1_000_000.0;
const MS: f64 = 1_000_000.0;

/// One inequality of a trigger.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clause {
    /// What is measured.
    pub quantity: String,
    /// The unit of `threshold` and `measured`.
    pub unit: String,
    /// The trigger fires when `measured > threshold`.
    pub threshold: f64,
    /// The measured value, if any.
    pub measured: Option<f64>,
    /// `Some(true)` fires, `Some(false)` does not, `None` undecidable.
    pub fires: Option<bool>,
    /// Caveats (lower bounds, missing groups).
    pub note: String,
}

/// One trigger with its clauses and verdict.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trigger {
    /// `T1`, `T1b`, `T2` or `T3`.
    pub id: String,
    /// The definition, as in `docs/work/1b.md` B2.
    pub definition: String,
    /// The inequalities; the trigger fires if any fires.
    pub clauses: Vec<Clause>,
    /// `pass`, `fail` or `not_evaluated`.
    pub verdict: String,
}

fn clause(
    quantity: &str,
    unit: &str,
    threshold: f64,
    measured: Option<f64>,
    lower_bound: bool,
    note: &str,
) -> Clause {
    let fires = match (measured, lower_bound) {
        (Some(m), false) => Some(m > threshold),
        // A lower bound above the threshold fires; below it decides nothing.
        (Some(m), true) => (m > threshold).then_some(true),
        (None, _) => None,
    };
    Clause {
        quantity: quantity.into(),
        unit: unit.into(),
        threshold,
        measured,
        fires,
        note: note.into(),
    }
}

fn trigger(id: &str, definition: &str, clauses: Vec<Clause>) -> Trigger {
    let verdict = if clauses.iter().any(|c| c.fires == Some(true)) {
        "fail"
    } else if clauses.iter().all(|c| c.fires == Some(false)) {
        "pass"
    } else {
        "not_evaluated"
    };
    Trigger {
        id: id.into(),
        definition: definition.into(),
        clauses,
        verdict: verdict.into(),
    }
}

/// Evaluates T1, T1b, T2 and T3 on one `EgWalkerText` run.
pub fn evaluate(run: &EgWalkerRun) -> Vec<Trigger> {
    let a = &run.apply_pass;
    let complete = a.completed;
    let lb = |c: bool| {
        if c {
            "run did not finish: value is a lower bound"
        } else {
            ""
        }
    };

    let t1 = trigger(
        "T1",
        "keystroke: p95 of apply for local-like events > 4 ms",
        vec![clause(
            "p95 of apply, local-like events",
            "ms",
            4.0,
            a.apply_local_like.as_ref().map(|p| p.p95_ns as f64 / MS),
            !complete,
            if a.apply_local_like.is_none() {
                "no local-like events measured"
            } else if !complete {
                "run did not finish: percentile over the events reached; only a firing is decisive"
            } else {
                ""
            },
        )],
    );

    let t1b = trigger(
        "T1b",
        "p95 of apply plus visible() > 16 ms (scope then includes an incremental change output)",
        vec![clause(
            "p95 of apply + visible(), sampled events",
            "ms",
            16.0,
            run.visible_pass
                .as_ref()
                .and_then(|v| v.apply_plus_visible.as_ref())
                .map(|p| p.p95_ns as f64 / MS),
            !complete || run.visible_pass.as_ref().is_some_and(|v| !v.completed),
            "sampled on every k-th event, see visible_pass.sample_every; if the run did not finish, only a firing is decisive",
        )],
    );

    let total_ms = a.total_replay_ns as f64 / MS;
    let t2 = trigger(
        "T2",
        "merge: full replay takes more than 10 s, or a single event takes more than 250 ms",
        vec![
            clause(
                "full replay time",
                "s",
                10.0,
                Some(total_ms / 1000.0),
                !complete,
                lb(!complete),
            ),
            clause(
                "max single apply",
                "ms",
                250.0,
                a.apply_all.as_ref().map(|p| p.max_ns as f64 / MS),
                !complete,
                lb(!complete),
            ),
        ],
    );

    let t3 = trigger(
        "T3",
        "memory: replica live heap after replay > 40 MB, or peak during replay exceeds the live heap after conversion by > 80 MB",
        vec![
            clause(
                "replica live heap after replay (live after replay minus baseline)",
                "MB",
                40.0,
                Some(a.replica_live_bytes as f64 / MB),
                !complete,
                lb(!complete),
            ),
            clause(
                "peak heap during replay minus baseline (live after conversion, parsed trace dropped)",
                "MB",
                80.0,
                Some(a.replica_peak_over_baseline_bytes as f64 / MB),
                !complete,
                lb(!complete),
            ),
        ],
    );
    vec![t1, t1b, t2, t3]
}

/// Whether any trigger fires.
pub fn any_fires(triggers: &[Trigger]) -> bool {
    triggers.iter().any(|t| t.verdict == "fail")
}
