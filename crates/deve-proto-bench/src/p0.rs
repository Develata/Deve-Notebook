//! Phase 2's P0 (`docs/work/2.md`, P0): the rebuild cost of a run of
//! inserts at position 0, which B6.4 saw become about quadratic.
//!
//! **Construction.** Measurement 2b ([`crate::b3::old_text`]) on two
//! documents, with the typed edits forward (the control) and at position 0:
//!
//! - **C2**, B6's original case exactly: delete the oldest surviving
//!   character, insert `k` times, then undo that delete. The rebuild replays
//!   at least `age + 1 + k` events, where `age` is C2's, so the `k` edits are
//!   a small part of it at small `k`;
//! - **a one-character document**, which isolates the edits: the rebuild
//!   replays the insert, the delete and the `k` edits, nothing else.
//!
//! Every sample asserts what measurement 2b asserts: the delete and the
//! edits take the fast path, and the `Undo` does exactly one rebuild that
//! shows one character. The artifact records per `k` the time, the
//! replayed events and the fitted log-log exponent of the median time over
//! the largest `k`s.

use crate::args::Args;
use crate::b3::old_text::{self, OldTextMeasurement, Typing};
use crate::b3::{load_trace, loglog_slope};
use anyhow::{Context, Result};
use deve_model::{ActorId, Frontier, IntentId, OpId, TextEvent, TextOp};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One document, one typing direction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Series {
    /// `C2` or `one-char`.
    pub document: String,
    /// The typing direction.
    pub typing: Typing,
    /// The log-log slope of the median time against `k`, over the `k`s at
    /// or above `fit_from`.
    pub time_exponent: Option<f64>,
    /// The log-log slope of `replayed` against `k`, over the same `k`s.
    pub replayed_exponent: Option<f64>,
    /// The smallest `k` in the fit.
    pub fit_from: usize,
    /// Measurement 2b's output.
    pub measurement: OldTextMeasurement,
}

/// The artifact.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    /// What this is.
    pub description: String,
    /// The build: `cfg!(debug_assertions)` must be false for numbers.
    pub release_build: bool,
    /// Samples per `k`.
    pub reps: usize,
    /// The series.
    pub series: Vec<Series>,
}

/// The one-character document: a single insert of `x` at position 0.
fn one_char() -> Vec<TextEvent> {
    vec![TextEvent {
        id: OpId::from_u64(1),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(1),
        text_parents: Frontier::root(),
        auth_deps: Frontier::root(),
        op: TextOp::Insert {
            pos: 0,
            text: "x".to_string(),
        },
    }]
}

fn series(
    document: &str,
    events: &[TextEvent],
    ks: &[usize],
    reps: usize,
    typing: Typing,
    fit_from: usize,
) -> Result<Series> {
    eprintln!("[p0] {document} {typing:?} k = {ks:?}");
    let m = old_text::measure_with(events, ks, reps, typing)?;
    let pts = |f: &dyn Fn(&old_text::KResult) -> f64| -> Vec<(f64, f64)> {
        m.ks.iter()
            .filter(|r| r.k >= fit_from)
            .map(|r| (r.k as f64, f(r)))
            .collect()
    };
    let time_exponent = loglog_slope(&pts(&|r| r.ns_summary.p50_ns as f64));
    let replayed_exponent = loglog_slope(&pts(&|r| {
        let mut v: Vec<u64> = r.samples.iter().map(|s| s.stats.replayed).collect();
        v.sort_unstable();
        v[v.len() / 2] as f64
    }));
    Ok(Series {
        document: document.to_string(),
        typing,
        time_exponent,
        replayed_exponent,
        fit_from,
        measurement: m,
    })
}

/// `p0 --trace-dir <dir> --out <file> [--reps N] [--quick]`.
pub fn cmd(args: &[String]) -> Result<()> {
    let a = Args::parse(args, &["quick"])?;
    let out = PathBuf::from(a.get("out").context("`--out` is required")?);
    let reps: usize = a.num("reps", 3)?;
    let (c2_ks, one_ks, fit_from): (Vec<usize>, Vec<usize>, usize) = if a.switch("quick") {
        (vec![0, 100, 1_000], vec![0, 100, 1_000], 100)
    } else {
        (
            vec![0, 100, 300, 1_000, 3_000, 10_000],
            vec![0, 100, 300, 1_000, 3_000, 10_000, 30_000, 100_000],
            1_000,
        )
    };
    let dir = a.get("trace-dir").context("`--trace-dir` is required")?;
    let c2 = load_trace(Path::new(dir), "C2")?;
    let one = one_char();
    let mut all = Vec::new();
    for typing in [Typing::Forward, Typing::AtZero] {
        all.push(series("one-char", &one, &one_ks, reps, typing, fit_from)?);
        all.push(series("C2", &c2.events, &c2_ks, reps, typing, fit_from)?);
    }
    let art = Artifact {
        description: "docs/work/2.md P0: undo of a fresh delete after k typed inserts, forward and at position 0, on C2 and a one-character document".to_string(),
        release_build: !cfg!(debug_assertions),
        reps,
        series: all,
    };
    if let Some(d) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&out, serde_json::to_string_pretty(&art)? + "\n")
        .with_context(|| format!("writing {out:?}"))?;
    for s in &art.series {
        let last = s.measurement.ks.last().context("no k")?;
        eprintln!(
            "[p0] {:9} {:8?} time exp {:?}, replayed exp {:?}; k = {}: p50 {:.1} ms, replayed {}",
            s.document,
            s.typing,
            s.time_exponent.map(|x| (x * 100.0).round() / 100.0),
            s.replayed_exponent.map(|x| (x * 100.0).round() / 100.0),
            last.k,
            last.ns_summary.p50_ns as f64 / 1e6,
            last.samples[0].stats.replayed
        );
    }
    Ok(())
}
