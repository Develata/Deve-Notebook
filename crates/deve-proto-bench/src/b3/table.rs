//! Markdown result tables generated from an artifact (B6 review, finding
//! 16: docs tables come from the JSON, not by hand). `deve-proto-bench b3
//! --table PATH` prints them. Times are in milliseconds, bytes in decimal
//! megabytes (10⁶), both with the sample range where there are several
//! samples.
//!
//! [`read`] takes schema v2 and v1 (delta review, finding 14). A field v1
//! did not record is shown as "not recorded", never as zero or empty.

use super::{B3Artifact, SCHEMA, SCHEMA_V1};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::fmt::Write;

/// What the tables print for a field the artifact did not record.
pub const NOT_RECORDED: &str = "not recorded";

/// Parses an artifact of schema v2 or v1.
///
/// v1 differs in meaning as well as in fields: its `document.sha256` was
/// copied from `traces.sha256`, not computed over the bytes read. So for
/// v1 that value moves to `sha256_manifest`, and `sha256` (the digest of
/// the bytes read) becomes not recorded. Every field v1 lacks is optional
/// in the v2 types and reads as `None`.
pub fn read(json: &str) -> Result<B3Artifact> {
    let mut v: Value = serde_json::from_str(json).context("parsing the artifact JSON")?;
    let schema = v["schema"].as_str().unwrap_or_default().to_string();
    if schema == SCHEMA_V1 {
        let doc = v["document"]
            .as_object_mut()
            .context("a v1 artifact without a document")?;
        // Only a true v1 document has `sha256_source`. The artifacts of
        // `40a37e580`–`a4a87ba28` carry the v1 tag with v2 content (the
        // computed digest and `sha256_manifest`); they read unchanged.
        if doc.remove("sha256_source").is_some() {
            let pinned = doc.remove("sha256").unwrap_or(Value::Null);
            doc.insert("sha256_manifest".to_string(), pinned);
            doc.insert("sha256".to_string(), Value::Null);
        }
    } else if schema != SCHEMA {
        bail!("unknown artifact schema {schema:?} (expected {SCHEMA} or {SCHEMA_V1})");
    }
    serde_json::from_value(v).context("reading the artifact")
}

/// `v`, or [`NOT_RECORDED`].
fn nr<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| NOT_RECORDED.to_string(), |x| x.to_string())
}

fn ms(ns: u64) -> String {
    format!("{:.3}", ns as f64 / 1e6)
}

fn range_ms(ns: impl IntoIterator<Item = u64>) -> String {
    let v: Vec<u64> = ns.into_iter().collect();
    match (v.iter().min(), v.iter().max()) {
        (Some(&a), Some(&b)) if a == b => ms(a),
        (Some(&a), Some(&b)) => format!("{}–{}", ms(a), ms(b)),
        _ => "–".to_string(),
    }
}

fn mb(bytes: i64) -> String {
    format!("{:.2}", bytes as f64 / 1e6)
}

fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| "–".to_string(), |x| x.to_string())
}

fn exp(v: Option<f64>) -> String {
    v.map_or_else(|| "–".to_string(), |x| format!("{x:.3}"))
}

/// The result tables of `art`, as Markdown.
pub fn markdown(art: &B3Artifact) -> String {
    let mut s = String::new();
    // `write!` to a `String` cannot fail.
    let _ = writeln!(
        s,
        "Generated from the artifact ({}): commit {}, source dirty {}, profile {}, binary sha256 {}, low power mode {}, document {} (sha256 of the bytes read {}; manifest {}).\n",
        art.schema,
        nr(art.build.git_commit.as_deref()),
        nr(art.build.git_source_dirty),
        art.build.profile,
        nr(art.binary.as_ref().and_then(|b| b.sha256.as_deref())),
        nr(art.low_power_mode),
        art.document.name,
        nr(art.document.sha256.as_deref()),
        nr(art.document.sha256_manifest.as_deref()),
    );

    let c = &art.revert_chain;
    let _ = writeln!(
        s,
        "**1. Revert chain** ({} reps; the fit uses the lower median of the summed link times)\n",
        c.reps
    );
    let _ = writeln!(
        s,
        "| L | median total (ms) | totals range (ms) | control edges | replayed |"
    );
    let _ = writeln!(s, "|---|---|---|---|---|");
    for r in &c.runs {
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} |",
            r.l,
            ms(r.total_link_ns_median),
            range_ms(r.total_link_ns.iter().copied()),
            r.chain_stats.control_edges,
            r.chain_stats.replayed
        );
    }
    let f = &c.fit;
    let _ = writeln!(
        s,
        "\nExponents: time {} (all L), {} (L ≥ 32); control edges {}; replayed {}.\n",
        exp(f.time_exponent_all),
        exp(f.time_exponent_l_ge_32),
        exp(f.control_edges_exponent),
        exp(f.replayed_exponent)
    );

    let d = &art.old_delete_undo;
    // The heading describes the measurement, which v1 ran the same way; v1
    // only lacked the label field.
    let _ = writeln!(
        s,
        "**2. Undo of the transaction containing the delete k events back** ({} samples)\n",
        d.reps
    );
    let _ = writeln!(
        s,
        "| k | status | delete index | distance | cover (deletes + inserts) | replayed | time (ms) | peak over live-before (MB) |"
    );
    let _ = writeln!(s, "|---|---|---|---|---|---|---|---|");
    for k in &d.ks {
        let replayed: Vec<u64> = k.samples.iter().map(|x| x.stats.replayed).collect();
        let peaks: Vec<i64> = k.samples.iter().map(|x| x.heap.peak_over_before).collect();
        // A `k` that was not run has no cover; a measured one without the
        // split is a v1 artifact, which did not record it.
        let cover = match k.chosen_index {
            None => "–".to_string(),
            Some(_) => format!(
                "{} ({} + {})",
                nr(k.cover_ops),
                nr(k.cover_deletes),
                nr(k.cover_inserts)
            ),
        };
        let _ = writeln!(
            s,
            "| {} | {:?} | {} | {} | {} | {} | {} | {} |",
            k.k,
            k.status,
            opt(k.chosen_index),
            opt(k.distance),
            cover,
            span(&replayed),
            range_ms(k.samples.iter().map(|x| x.ns)),
            span_mb(&peaks),
        );
    }

    let o = &art.old_text_delete_undo;
    let t = &o.target;
    let _ = writeln!(
        s,
        "\n**2b. Undo of a one-character delete of the oldest visible text** (insert index {}, age {} events; {} samples)\n",
        t.insert_index, t.insert_age, o.reps
    );
    let _ = writeln!(
        s,
        "| k edits | age + 1 + k | replayed | time (ms) | peak over live-before (MB) |"
    );
    let _ = writeln!(s, "|---|---|---|---|---|");
    for k in &o.ks {
        let replayed: Vec<u64> = k.samples.iter().map(|x| x.stats.replayed).collect();
        let peaks: Vec<i64> = k.samples.iter().map(|x| x.heap.peak_over_before).collect();
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} |",
            k.k,
            k.min_replayed,
            span(&replayed),
            range_ms(k.samples.iter().map(|x| x.ns)),
            span_mb(&peaks),
        );
    }

    let r = &art.retained_rebuild;
    let _ = writeln!(s, "\n**3. Retained state alongside a rebuild**\n");
    let _ = writeln!(s, "| quantity | value |");
    let _ = writeln!(s, "|---|---|");
    for (name, v) in [
        (
            "retained state (live delta of the Undo, MB)",
            mb(r.retained_bytes),
        ),
        (
            "root insert with retained: peak over its live-before (MB)",
            mb(r.peak_over_before_with_retained),
        ),
        (
            "root insert without retained: peak over its live-before (MB)",
            mb(r.peak_over_before_without_retained),
        ),
        (
            "with retained: peak over live-before of the Undo (MB)",
            mb(r.peak_over_before_undo),
        ),
        (
            "ratio (previous row / without-retained row)",
            exp(r.peak_ratio),
        ),
        (
            "retained bytes alive at the peak, inferred (MB)",
            r.retained_alive_at_peak_bytes
                .map_or_else(|| NOT_RECORDED.to_string(), mb),
        ),
    ] {
        let _ = writeln!(s, "| {name} | {v} |");
    }

    let m = &art.memory_per_intent;
    let _ = writeln!(s, "\n**4. Memory per intent**\n");
    let _ = writeln!(s, "| replay | intent keys | replica live heap (bytes) |");
    let _ = writeln!(s, "|---|---|---|");
    for (name, run) in [
        ("one per transaction", &m.per_txn),
        ("one per op", &m.per_op),
        ("one per transaction, repeat", &m.per_txn_repeat),
        ("single intent (reference)", &m.single_intent),
    ] {
        let _ = writeln!(
            s,
            "| {name} | {} | {} |",
            run.intent_keys, run.heap.live_delta
        );
    }
    let _ = writeln!(
        s,
        "\nPer-op minus per-transaction: {} bytes. Per-transaction key against the single intent: {} bytes per key.",
        m.difference_bytes,
        exp(m.bytes_per_txn_intent_vs_single)
    );
    if let Some(b) = &m.b2_comparison {
        let _ = writeln!(
            s,
            "Against B2: {} → {} bytes (+{}); inferred split: intent keys {}, other B3 structures {}.",
            b.b2_replica_bytes,
            b.b3_replica_bytes,
            b.growth_bytes,
            b.intent_keys_bytes,
            b.other_b3_bytes
        );
    }
    s
}

fn span(v: &[u64]) -> String {
    match (v.iter().min(), v.iter().max()) {
        (Some(a), Some(b)) if a == b => a.to_string(),
        (Some(a), Some(b)) => format!("{a}–{b}"),
        _ => "–".to_string(),
    }
}

fn span_mb(v: &[i64]) -> String {
    match (v.iter().min(), v.iter().max()) {
        (Some(&a), Some(&b)) if a == b => mb(a),
        (Some(&a), Some(&b)) => format!("{}–{}", mb(a), mb(b)),
        _ => "–".to_string(),
    }
}
