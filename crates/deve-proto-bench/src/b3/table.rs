//! Markdown result tables generated from an artifact (B6 review, finding
//! 16: docs tables come from the JSON, not by hand). `deve-proto-bench b3
//! --table PATH` prints them. Times are in milliseconds, bytes in decimal
//! megabytes (10⁶), both with the sample range where there are several
//! samples.

use super::B3Artifact;
use std::fmt::Write;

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
        "Generated from the artifact: commit {}, source dirty {}, profile {}, low power mode {}, document {} (sha256 {}).\n",
        opt(art.build.git_commit.as_deref()),
        opt(art.build.git_source_dirty),
        art.build.profile,
        opt(art.low_power_mode),
        art.document.name,
        opt(art.document.sha256.as_deref()),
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
    let _ = writeln!(s, "**2. {}** ({} samples)\n", d.label, d.reps);
    let _ = writeln!(
        s,
        "| k | status | delete index | distance | cover (deletes + inserts) | replayed | time (ms) | peak over live-before (MB) |"
    );
    let _ = writeln!(s, "|---|---|---|---|---|---|---|---|");
    for k in &d.ks {
        let replayed: Vec<u64> = k.samples.iter().map(|x| x.stats.replayed).collect();
        let peaks: Vec<i64> = k.samples.iter().map(|x| x.heap.peak_over_before).collect();
        let _ = writeln!(
            s,
            "| {} | {:?} | {} | {} | {} ({} + {}) | {} | {} | {} |",
            k.k,
            k.status,
            opt(k.chosen_index),
            opt(k.distance),
            opt(k.cover_ops),
            opt(k.cover_deletes),
            opt(k.cover_inserts),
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
            mb(r.retained_alive_at_peak_bytes),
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
