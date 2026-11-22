//! B1 tests. They need no fetched traces: the fixtures are hand-written
//! (`tests/fixtures/`) and cover a merge, two roots, a character outside the
//! BMP, a patch that both deletes and inserts, multi-patch transactions,
//! empty and no-op patches, and a trailing element in a patch.

use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, to_string};
use deve_model::{ActorId, Frontier, OpId, TextOp};
use deve_proto_bench::convert::{Converted, IdScheme, convert};
use deve_proto_bench::measure::ReplayOptions;
use deve_proto_bench::run::{Mode, REF_1A_PASS, build_artifact, run_text, sha_for};
use deve_proto_bench::stats::percentiles;
use deve_proto_bench::trace::{TraceFile, TraceFormat};
use serde_json::Value;
use std::time::Duration;

const CONCURRENT: &str = include_str!("fixtures/concurrent.json");
const SEQUENTIAL: &str = include_str!("fixtures/sequential.json");

fn op(n: u64) -> OpId {
    OpId::from_u64(n)
}

fn front(ids: &[u64]) -> Frontier {
    ids.iter().map(|&n| op(n)).collect()
}

fn converted(json: &str) -> (Converted, String) {
    let trace = TraceFile::parse(json).unwrap();
    (convert(&trace).unwrap(), trace.end_content)
}

fn opts() -> ReplayOptions {
    ReplayOptions {
        cap: Duration::from_secs(60),
        visible_every: 3,
        mem_cap_bytes: 1 << 30,
        id_scheme: IdScheme::Trace,
    }
}

#[test]
fn concurrent_conversion_shape() {
    let trace = TraceFile::parse(CONCURRENT).unwrap();
    assert_eq!(trace.format().unwrap(), TraceFormat::Concurrent);
    let (c, _) = converted(CONCURRENT);
    // txn0: 1; txn1: delete + insert + insert; txn2..txn5: 1 each.
    assert_eq!(c.events.len(), 8);
    let ids: Vec<OpId> = c.events.iter().map(|e| e.id).collect();
    assert_eq!(ids, (1..=8).map(op).collect::<Vec<_>>());

    let parents: Vec<Frontier> = c.events.iter().map(|e| e.text_parents.clone()).collect();
    assert_eq!(
        parents,
        vec![
            front(&[]),     // txn0, a root
            front(&[1]),    // txn1 first event: last event of txn0
            front(&[2]),    // later event of a txn: the previous event
            front(&[3]),    //
            front(&[1]),    // txn2, branch from txn0
            front(&[4, 5]), // txn3 merges txn1 and txn2
            front(&[]),     // txn4, a second root
            front(&[6, 7]), // txn5 merges txn3 and txn4
        ]
    );
    assert!(c.events.iter().all(|e| e.auth_deps.is_empty()));
    let authors: Vec<ActorId> = c.events.iter().map(|e| e.author).collect();
    let want: Vec<u64> = vec![0, 1, 1, 1, 2, 0, 1, 2];
    assert_eq!(
        authors,
        want.into_iter().map(ActorId::from_u64).collect::<Vec<_>>()
    );

    // The replacing patch is a delete first, then an insert at the same pos.
    assert_eq!(c.events[1].op, TextOp::Delete { pos: 2, len: 1 });
    assert_eq!(
        c.events[2].op,
        TextOp::Insert {
            pos: 2,
            text: "X".into()
        }
    );
    // The astral character counts as one scalar value.
    let TextOp::Insert { text, .. } = &c.events[0].op else {
        panic!("first event must be an insert");
    };
    assert_eq!(text.chars().count(), 5);

    let s = &c.stats;
    assert_eq!(
        (s.txns, s.patches, s.noop_patches, s.replace_patches),
        (6, 7, 0, 1)
    );
    assert_eq!((s.events, s.inserts, s.deletes), (8, 7, 1));
    assert_eq!(
        (s.root_txns, s.merge_txns, s.empty_txns, s.agents),
        (2, 2, 0, 3)
    );
    // Local-like: parents equal the frontier. Events 5 (a branch) and 7
    // (a second root) are merge-like.
    assert_eq!(
        c.is_local,
        vec![true, true, true, true, false, true, false, true]
    );
    assert_eq!((s.local_like_events, s.merge_like_events), (6, 2));
}

#[test]
fn sequential_conversion_shape() {
    let trace = TraceFile::parse(SEQUENTIAL).unwrap();
    assert_eq!(trace.format().unwrap(), TraceFormat::Sequential);
    let (c, _) = converted(SEQUENTIAL);
    // t0: 1; t1: insert + (delete, insert); t2: 2; t3: 0; t4: 1; t5: 0.
    assert_eq!(c.events.len(), 7);
    assert_eq!(c.stats.noop_patches, 1);
    assert_eq!(c.stats.empty_txns, 2);
    assert_eq!(c.stats.replace_patches, 1);
    assert_eq!(c.stats.root_txns, 1);
    assert_eq!(c.stats.agents, 1);
    // A chain: every event's only parent is the previous event, also across
    // the empty transaction t3.
    for (i, e) in c.events.iter().enumerate() {
        let want = if i == 0 {
            front(&[])
        } else {
            front(&[i as u64])
        };
        assert_eq!(e.text_parents, want, "event {i}");
        assert_eq!(e.author, ActorId::from_u64(0));
    }
    assert!(c.is_local.iter().all(|&b| b));
}

fn replay<R: TextReplica>(c: &Converted) -> R {
    let mut r = R::default();
    for e in &c.events {
        r.apply(e).unwrap();
    }
    r
}

#[test]
fn end_content_equality_for_both_kernels() {
    for json in [CONCURRENT, SEQUENTIAL] {
        let (c, end) = converted(json);
        let eg: EgWalkerText = replay(&c);
        let rf: ReferenceText = replay(&c);
        assert_eq!(to_string(&eg.visible()), end);
        assert_eq!(to_string(&rf.visible()), end);
        // Same characters, same identities, same authors.
        assert_eq!(eg.visible(), rf.visible());
    }
}

#[test]
fn authors_follow_the_agent_field() {
    let (c, _) = converted(CONCURRENT);
    let eg: EgWalkerText = replay(&c);
    let v = eg.visible();
    let z = v.iter().find(|c| c.value == 'Z').unwrap();
    assert_eq!(z.author, ActorId::from_u64(2));
    let r = v.iter().find(|c| c.value == 'r').unwrap();
    assert_eq!(r.author, ActorId::from_u64(1));
}

#[test]
fn conversion_rejects_bad_traces() {
    let forward = r#"{"endContent":"","txns":[{"parents":[1],"agent":0,"patches":[]},{"parents":[],"agent":0,"patches":[]}]}"#;
    assert!(convert(&TraceFile::parse(forward).unwrap()).is_err());
    let start = r#"{"startContent":"x","endContent":"x","txns":[]}"#;
    assert!(convert(&TraceFile::parse(start).unwrap()).is_err());
    let mixed =
        r#"{"endContent":"","txns":[{"parents":[],"agent":0,"patches":[]},{"patches":[]}]}"#;
    assert!(TraceFile::parse(mixed).unwrap().format().is_err());
    let short = r#"{"endContent":"","txns":[{"patches":[[0,0]]}]}"#;
    assert!(TraceFile::parse(short).is_err());
}

#[test]
fn percentiles_use_nearest_rank() {
    assert!(percentiles(&[]).is_none());
    let v: Vec<u64> = (1..=100).rev().collect();
    let p = percentiles(&v).unwrap();
    assert_eq!(
        (p.count, p.p50_ns, p.p95_ns, p.p99_ns, p.max_ns, p.sum_ns),
        (100, 50, 95, 99, 100, 5050)
    );
    let one = percentiles(&[7]).unwrap();
    assert_eq!((one.p50_ns, one.p99_ns, one.max_ns), (7, 7, 7));
}

#[test]
fn checksum_lookup() {
    let text = "aaa  traces/S1.json\nbbb  traces/S2.json\n";
    assert_eq!(sha_for(text, "S2.json").as_deref(), Some("bbb"));
    assert_eq!(sha_for(text, "S3.json"), None);
}

fn get<'a>(v: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(v, |v, k| {
        v.get(k)
            .unwrap_or_else(|| panic!("missing key `{path}` at `{k}`"))
    })
}

#[test]
fn artifact_shape_and_content() {
    let sha = "feedface  traces/concurrent.json\n";
    let eg = run_text(
        "concurrent",
        "concurrent.json",
        CONCURRENT.to_string(),
        Some(sha),
        Mode::EgWalker,
        &opts(),
    )
    .unwrap();
    let rf = run_text(
        "concurrent",
        "concurrent.json",
        CONCURRENT.to_string(),
        Some(sha),
        Mode::Reference,
        &opts(),
    )
    .unwrap();
    let art = build_artifact(eg, Some(rf), Some("2026-11-22")).unwrap();
    let json = serde_json::to_string_pretty(&art).unwrap();
    let v: Value = serde_json::from_str(&json).unwrap();

    for key in [
        "schema",
        "generated_utc_date",
        "host.hostname",
        "host.os",
        "host.arch",
        "host.cpu_model",
        "build.git_commit",
        "build.rustc",
        "build.profile",
        "valid_for_b2",
        "trace.name",
        "trace.sha256",
        "trace.convert.events",
        "trace.format",
        "heap_after_parse.live_bytes",
        "heap_after_conversion.peak_bytes",
        "egwalker.timer_pair_ns",
        "egwalker.apply_pass.total_replay_ns",
        "egwalker.apply_pass.apply_all.p95_ns",
        "egwalker.apply_pass.apply_local_like.p50_ns",
        "egwalker.apply_pass.apply_merge_like.p99_ns",
        "egwalker.apply_pass.baseline.live_bytes",
        "egwalker.apply_pass.after_replay.vm_hwm_kb",
        "egwalker.apply_pass.replica_live_bytes",
        "egwalker.apply_pass.kernel_stats.fast_path",
        "egwalker.apply_pass.end_content.matched",
        "egwalker.visible_pass.sample_every",
        "egwalker.visible_pass.apply_plus_visible.p95_ns",
        "reference.events_reached",
        "reference.equal_to_egwalker",
        "thresholds",
        "b2_triggered_on_this_trace",
        "ref_1a_pass",
        "notes",
    ] {
        get(&v, key);
    }
    assert_eq!(get(&v, "schema"), "deve-proto-bench/b1/v1");
    assert_eq!(get(&v, "ref_1a_pass"), REF_1A_PASS);
    assert_eq!(
        get(&v, "ref_1a_pass"),
        "docs/work/1a.md Status (commit a475238af)"
    );
    assert_eq!(get(&v, "trace.sha256"), "feedface");
    assert_eq!(get(&v, "generated_utc_date"), "2026-11-22");
    assert_eq!(get(&v, "egwalker.apply_pass.end_content.matched"), true);
    assert_eq!(get(&v, "egwalker.apply_pass.completed"), true);
    assert_eq!(get(&v, "reference.completed"), true);
    assert_eq!(get(&v, "reference.equal_to_egwalker"), true);
    assert_eq!(get(&v, "reference.end_content.matched"), true);
    // Merge-like events exist in this fixture; the sampled pass has
    // ceil(8 / 3) = 3 samples.
    assert_eq!(get(&v, "egwalker.apply_pass.apply_merge_like.count"), 2);
    assert_eq!(get(&v, "egwalker.apply_pass.apply_local_like.count"), 6);
    assert_eq!(get(&v, "egwalker.visible_pass.apply_plus_visible.count"), 3);
    assert!(
        art.notes
            .iter()
            .any(|n| n.contains("Mac is indicative") || n.contains("indicative"))
    );

    // All four triggers, each with a verdict and clauses.
    let ids: Vec<&str> = v["thresholds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["T1", "T1b", "T2", "T3"]);
    for t in v["thresholds"].as_array().unwrap() {
        assert!(["pass", "fail", "not_evaluated"].contains(&t["verdict"].as_str().unwrap()));
        for c in t["clauses"].as_array().unwrap() {
            for k in ["quantity", "unit", "threshold", "measured", "fires"] {
                assert!(c.get(k).is_some(), "clause key {k}");
            }
        }
    }
    // The artifact round-trips. serde_json without `float_roundtrip` may
    // move a float by one ulp, so floats are compared with a tolerance.
    let back: deve_proto_bench::run::Artifact = serde_json::from_str(&json).unwrap();
    assert_eq!(back.trace, art.trace);
    assert_eq!(back.host, art.host);
    assert_eq!(back.build, art.build);
    assert_eq!(back.egwalker.visible_pass, art.egwalker.visible_pass);
    assert_eq!(
        back.egwalker.apply_pass.apply_all,
        art.egwalker.apply_pass.apply_all
    );
    assert_eq!(
        back.egwalker.apply_pass.end_content,
        art.egwalker.apply_pass.end_content
    );
    assert_eq!(back.thresholds.len(), art.thresholds.len());
    for (b, a) in back.thresholds.iter().zip(&art.thresholds) {
        assert_eq!((&b.id, &b.verdict), (&a.id, &a.verdict));
        for (bc, ac) in b.clauses.iter().zip(&a.clauses) {
            assert_eq!(bc.fires, ac.fires);
            if let (Some(x), Some(y)) = (bc.measured, ac.measured) {
                assert!((x - y).abs() <= 1e-9 * y.abs().max(1.0));
            }
        }
    }
}

#[test]
fn mismatch_is_reported_not_worked_around() {
    // Two adjacent characters swapped in `endContent`.
    let wrong = CONCURRENT.replace("#>ZabXcd!root2", "#>ZabXdc!root2");
    let out = run_text("wrong", "wrong.json", wrong, None, Mode::EgWalker, &opts()).unwrap();
    let ec = out.egwalker.unwrap().apply_pass.end_content;
    assert_eq!(ec.matched, Some(false));
    let d = ec.first_diff.unwrap();
    assert_eq!(d.char_index, 6);
    assert!(d.expected_context.contains("Xdc"));
    assert!(d.actual_context.contains("Xcd"));
    assert_eq!(ec.differing_positions, Some(2));
    assert_eq!(ec.last_diff_index, Some(7));
    assert_eq!(ec.same_char_multiset, Some(true));
    assert_eq!(ec.unoptimized_agrees, Some(true));
}

#[test]
fn caps_are_reported() {
    // A zero time cap stops before the first event.
    let mut o = opts();
    o.cap = Duration::ZERO;
    let out = run_text(
        "c",
        "c.json",
        CONCURRENT.to_string(),
        None,
        Mode::EgWalker,
        &o,
    )
    .unwrap();
    let eg = out.egwalker.unwrap();
    assert_eq!(eg.apply_pass.stop_reason, "time_cap");
    assert_eq!(eg.apply_pass.events_reached, 0);
    assert!(!eg.apply_pass.end_content.reached);
    assert_eq!(eg.apply_pass.end_content.matched, None);
    assert!(eg.visible_pass.is_none());

    // A zero heap cap stops the reference before the first event.
    let mut o = opts();
    o.mem_cap_bytes = 0;
    let out = run_text(
        "c",
        "c.json",
        CONCURRENT.to_string(),
        None,
        Mode::Reference,
        &o,
    )
    .unwrap();
    let r = out.reference.unwrap();
    assert_eq!(r.stop_reason, "heap_cap");
    assert_eq!((r.events_reached, r.compared_events), (0, 0));
    assert_eq!(r.equal_to_egwalker, None);
}

#[test]
fn sampling_every_event() {
    let mut o = opts();
    o.visible_every = 1;
    let out = run_text(
        "s",
        "s.json",
        SEQUENTIAL.to_string(),
        None,
        Mode::EgWalker,
        &o,
    )
    .unwrap();
    let vp = out.egwalker.unwrap().visible_pass.unwrap();
    assert_eq!(vp.apply_plus_visible.unwrap().count, 7);
    assert_eq!(vp.visible_alone.unwrap().count, 7);
    assert!(vp.completed);
}

#[test]
fn civil_dates() {
    use deve_proto_bench::host::civil_date;
    assert_eq!(civil_date(0), "1970-01-01");
    assert_eq!(civil_date(1_795_305_600), "2026-11-22");
    assert_eq!(civil_date(1_795_305_600 + 86_399), "2026-11-22");
    // A leap day.
    assert_eq!(civil_date(1_709_164_800), "2024-02-29");
}

#[test]
fn id_scheme_decides_the_order_of_concurrent_roots() {
    use deve_proto_bench::convert::convert_with;
    let trace = TraceFile::parse(CONCURRENT).unwrap();
    // Agent 0 wrote the first root, agent 1 the second. Ascending agent
    // order puts agent 0's text first (as the trace order does); descending
    // order puts agent 1's "root2" first, and the final "#" lands before it.
    for (scheme, want) in [
        (IdScheme::Trace, "#>ZabXcd!root2"),
        (IdScheme::AgentAsc, "#>ZabXcd!root2"),
        (IdScheme::AgentDesc, "#root2>ZabXcd!"),
    ] {
        let c = convert_with(&trace, scheme).unwrap();
        let eg: EgWalkerText = replay(&c);
        let rf: ReferenceText = replay(&c);
        assert_eq!(to_string(&eg.visible()), want, "{scheme:?}");
        assert_eq!(eg.visible(), rf.visible(), "{scheme:?}");
    }
}
