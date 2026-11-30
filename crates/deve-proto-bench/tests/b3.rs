//! B6.4 tests: each B3 micro-benchmark runs on small synthetic documents and
//! produces well-formed output; the `Revert` chain has the parity spec §2
//! gives; the per-op intent rewrite leaves the replayed text unchanged. No
//! fetched trace is needed.
//!
//! The heap counters are process-wide and tests run in parallel, so no test
//! asserts a byte count; the scenarios' paths are asserted on the kernel's
//! stats, inside the measurements.

use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, to_string};
use deve_model::TextOp;
use deve_proto_bench::b3::{
    self, Params, SCHEMA, chain, intent_mem, loglog_slope, median, old_delete, old_text, retained,
    synth,
};
use deve_proto_bench::convert::convert;
use deve_proto_bench::trace::TraceFile;
use serde_json::Value;

const CONCURRENT: &str = include_str!("fixtures/concurrent.json");

fn doc(seed: u64, n: usize) -> Vec<deve_model::TextEvent> {
    synth::document(seed, n)
}

#[test]
fn chain_parity_against_the_reference() {
    // Spec §2: c_j is effective iff L - j is even, x is undone iff L is odd.
    for l in 1..=7 {
        let events: Vec<_> = chain::events(l).into_iter().map(|(_, e)| e).collect();
        let mut eg = EgWalkerText::new();
        let mut reference = ReferenceText::default();
        for e in &events {
            eg.apply(e).unwrap();
            reference.apply(e).unwrap();
        }
        eg.check_invariants().unwrap();
        chain::check_parity(&eg, l).unwrap();
        chain::check_parity(&reference, l).unwrap();
        let text = to_string(&eg.visible());
        assert_eq!(
            text.ends_with('x'),
            l.is_multiple_of(2),
            "L = {l}: {text:?}"
        );
        assert_eq!(text.matches('y').count(), l as usize - 1);
        let effective: Vec<bool> = {
            let mut c = eg.control();
            c.sort_by_key(|c| c.id);
            c.iter().map(|c| !c.effective_on.is_empty()).collect()
        };
        let want: Vec<bool> = (1..=l).map(|j| (l - j).is_multiple_of(2)).collect();
        assert_eq!(effective, want, "L = {l}");
    }
}

#[test]
fn chain_measurement_is_well_formed() {
    let lengths = [2, 3, 4, 8];
    let m = chain::measure(&lengths, 2).unwrap();
    assert_eq!(m.runs.len(), lengths.len());
    for (run, &l) in m.runs.iter().zip(&lengths) {
        assert_eq!(run.l, l);
        assert_eq!(run.link_ns.len(), 2);
        assert!(run.link_ns.iter().all(|v| v.len() == l as usize));
        assert!(run.edit_ns.iter().all(|v| v.len() == l as usize - 1));
        assert_eq!(run.links.len(), l as usize);
        assert!(run.links.iter().all(|s| s.stats.rebuilds == 1));
        assert_eq!(run.chain_stats.rebuilds, u64::from(l));
        assert_eq!(run.x_visible, l.is_multiple_of(2));
        assert_eq!(run.link_summary.count, 2 * u64::from(l));
        assert_eq!(
            run.total_link_ns,
            run.link_ns
                .iter()
                .map(|v| v.iter().sum::<u64>())
                .collect::<Vec<_>>()
        );
    }
    // The replayed counts are deterministic: link j rebuilds from the empty
    // version and replays the 2j - 1 events before it (x, c1, then a y and
    // a c per earlier link, and its own y), so the chain replays
    // Σ (2j - 1) = L² events: an exponent of exactly 2.
    for run in &m.runs {
        for s in &run.links {
            assert_eq!(s.stats.replayed, 2 * u64::from(s.j) - 1, "L = {}", run.l);
        }
        assert_eq!(run.chain_stats.replayed, u64::from(run.l).pow(2));
    }
    assert!((m.fit.replayed_exponent.unwrap() - 2.0).abs() < 1e-9);
    assert!(m.fit.time_exponent_all.is_some());
    assert!(m.fit.control_edges_exponent.unwrap() > 2.0);
}

#[test]
fn old_delete_measurement_is_well_formed() {
    let events = doc(7, 600);
    let n = events.len();
    let ks = [5, 50, 400, n + 1];
    let m = old_delete::measure(&events, &ks, 2).unwrap();
    assert_eq!(m.ks.len(), ks.len());
    for r in &m.ks[..3] {
        assert_eq!(r.status, old_delete::Status::Measured, "{r:?}");
        let i = r.chosen_index.unwrap();
        assert!(i <= n - r.k);
        assert!(matches!(events[i].op, TextOp::Delete { .. }));
        assert_eq!(r.distance, Some(n - i));
        assert_eq!(r.samples.len(), 2);
        for s in &r.samples {
            assert_eq!(s.stats.rebuilds, 1);
            assert!(s.stats.replayed >= (n - i) as u64);
            assert!(s.internal_records_after.is_some());
        }
        // The cover is the whole transaction (same author and intent) of
        // the delete, by index, split into deletes and inserts.
        let want: Vec<usize> = (0..n)
            .filter(|&j| events[j].author == events[i].author)
            .filter(|&j| events[j].intent == events[i].intent)
            .collect();
        assert_eq!(r.cover_indices.as_ref(), Some(&want));
        assert!(want.contains(&i));
        let dels = want
            .iter()
            .filter(|&&j| matches!(events[j].op, TextOp::Delete { .. }))
            .count();
        assert_eq!(r.cover_deletes, Some(dels));
        assert_eq!(r.cover_inserts, Some(want.len() - dels));
        assert_eq!(r.cover_ops, Some(want.len()));
        assert_eq!(r.ns_summary.as_ref().unwrap().count, 2);
    }
    let last = &m.ks[3];
    assert_eq!(last.status, old_delete::Status::NotRun);
    assert!(last.samples.is_empty() && last.ns_summary.is_none());
}

#[test]
fn pick_delete_scans_toward_older_events() {
    let events = doc(3, 200);
    for k in 1..=events.len() {
        match old_delete::pick_delete(&events, k) {
            Some(i) => {
                assert!(i <= events.len() - k);
                assert!(matches!(events[i].op, TextOp::Delete { .. }));
                assert!(
                    events[i + 1..=events.len() - k]
                        .iter()
                        .all(|e| !matches!(e.op, TextOp::Delete { .. }))
                );
            }
            None => assert!(
                events[..=events.len() - k]
                    .iter()
                    .all(|e| !matches!(e.op, TextOp::Delete { .. }))
            ),
        }
    }
    assert_eq!(old_delete::pick_delete(&events, 0), None);
    assert_eq!(old_delete::pick_delete(&events, events.len() + 1), None);
}

#[test]
fn retained_measurement_is_well_formed() {
    let events = doc(11, 500);
    let m = retained::measure(&events).unwrap();
    assert_eq!(m.events, events.len());
    assert_eq!(m.undo.internal_base_after, Some(0));
    assert!(m.undo.internal_records_after.is_some());
    assert!(
        m.root_insert_with_retained
            .internal_records_before
            .is_some()
    );
    assert_eq!(
        m.root_insert_with_retained.stats.replayed,
        events.len() as u64 + 1
    );
    assert_eq!(
        m.root_insert_without_retained.stats.replayed,
        events.len() as u64
    );
    assert!(
        m.root_insert_without_retained
            .internal_records_before
            .is_none()
    );
}

#[test]
fn retained_rejects_a_document_that_does_not_start_with_a_root_insert() {
    let mut events = doc(11, 50);
    events.remove(0);
    let err = retained::measure(&events).unwrap_err().to_string();
    assert!(err.contains("not a root insert"), "{err}");
}

#[test]
fn per_op_rewrite_keeps_the_text() {
    let synthetic = doc(5, 800);
    let trace = TraceFile::parse(CONCURRENT).unwrap();
    let fixture = convert(&trace).unwrap().events;
    for events in [&synthetic, &fixture] {
        let per_op = intent_mem::per_op_intents(events);
        assert_eq!(per_op.len(), events.len());
        assert_eq!(intent_mem::distinct_keys(&per_op), events.len());
        for (a, b) in events.iter().zip(&per_op) {
            assert_eq!(
                (a.id, a.author, &a.text_parents, &a.op),
                (b.id, b.author, &b.text_parents, &b.op)
            );
        }
        let text = |evs: &[deve_model::TextEvent]| to_string(&b3::replay(evs).unwrap().visible());
        assert_eq!(text(events), text(&per_op));
        assert_eq!(text(events), text(&intent_mem::single_intent(events)));
    }
    assert_eq!(
        to_string(&b3::replay(&fixture).unwrap().visible()),
        trace.end_content
    );
}

#[test]
fn intent_measurement_is_well_formed() {
    let events = doc(5, 800);
    let m = intent_mem::measure(&events, None, None).unwrap();
    assert_eq!(m.events, events.len());
    assert_eq!(m.per_op.intent_keys, events.len());
    assert_eq!(m.per_txn.intent_keys, intent_mem::distinct_keys(&events));
    assert!(m.single_intent.intent_keys <= 2);
    assert_eq!(
        m.extra_intent_keys,
        m.per_op.intent_keys as i64 - m.per_txn.intent_keys as i64
    );
    assert_eq!(m.end_content_matched, None);
    assert!(m.b2_comparison.is_none());
    // With a B2 figure, the split adds up: keys + other = growth.
    let m = intent_mem::measure(&events, None, Some(1_000)).unwrap();
    let c = m.b2_comparison.unwrap();
    assert_eq!(c.b3_replica_bytes, m.per_txn.heap.live_delta);
    assert_eq!(c.intent_keys_bytes + c.other_b3_bytes, c.growth_bytes);
}

#[test]
fn old_text_measurement_is_well_formed() {
    let events = doc(13, 700);
    let ks = [0, 5, 60];
    let m = old_text::measure(&events, &ks, 2).unwrap();
    assert_eq!(m.events, events.len());
    let t = &m.target;
    // The target is the oldest visible character, at its first position.
    let r = b3::replay(&events).unwrap();
    let vis = r.visible();
    let index = |id| events.iter().position(|e| e.id == id).unwrap();
    let oldest = vis.iter().map(|c| index(c.id.op)).min().unwrap();
    assert_eq!(t.insert_index, oldest);
    assert_eq!(index(vis[t.position as usize].id.op), oldest);
    assert!(
        vis[..t.position as usize]
            .iter()
            .all(|c| index(c.id.op) > oldest)
    );
    assert_eq!(t.insert_age, events.len() - oldest);
    assert_eq!(t.visible_chars, vis.len());
    assert_eq!(m.ks.len(), ks.len());
    for (res, &k) in m.ks.iter().zip(&ks) {
        assert_eq!(res.k, k);
        assert_eq!(res.min_replayed, (t.insert_age + 1 + k) as u64);
        assert_eq!(res.samples.len(), 2);
        assert_eq!(res.ns_summary.count, 2);
        for s in &res.samples {
            assert_eq!((s.stats.rebuilds, s.stats.chars_shown), (1, 1));
            assert!(s.stats.replayed >= res.min_replayed);
            assert!(s.internal_base_after.unwrap() <= oldest);
        }
    }
}

#[test]
fn old_text_rejects_an_empty_document() {
    // Everything typed is deleted again: nothing visible to delete.
    let mut events = doc(13, 1);
    let TextOp::Insert { text, .. } = &events[0].op else {
        panic!("the first event is an insert")
    };
    let len = text.chars().count() as u32;
    let mut del = events[0].clone();
    del.id = deve_model::OpId::from_u64(2);
    del.text_parents = deve_model::Frontier::from([events[0].id]);
    del.op = TextOp::Delete { pos: 0, len };
    events.push(del);
    let err = old_text::measure(&events, &[0], 1).unwrap_err().to_string();
    assert!(err.contains("empty"), "{err}");
}

#[test]
fn synthetic_document_is_deterministic_and_valid() {
    assert_eq!(doc(42, 300), doc(42, 300));
    assert_ne!(doc(42, 300), doc(43, 300));
    let events = doc(42, 300);
    assert_eq!(events.len(), 300);
    assert!(events[0].text_parents.is_root());
    assert!(events.iter().any(|e| matches!(e.op, TextOp::Delete { .. })));
    b3::replay(&events).unwrap().check_invariants().unwrap();
}

#[test]
fn fit_and_median() {
    let cubic: Vec<(f64, f64)> = [8.0, 16.0, 32.0f64]
        .iter()
        .map(|&x| (x, x * x * x))
        .collect();
    assert!((loglog_slope(&cubic).unwrap() - 3.0).abs() < 1e-9);
    assert_eq!(loglog_slope(&cubic[..1]), None);
    assert_eq!(loglog_slope(&[(1.0, 1.0), (2.0, 0.0)]), None);
    assert_eq!(median(&[5, 1, 3]), Some(3));
    assert_eq!(median(&[4, 1, 3, 2]), Some(2));
    assert_eq!(median(&[]), None);
}

#[test]
fn artifact_end_to_end() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("b3-artifact");
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("b3.json");
    let args: Vec<String> = ["--quick", "--seed", "9", "--out"]
        .iter()
        .map(ToString::to_string)
        .chain([out.display().to_string()])
        .collect();
    b3::cmd(&args).unwrap();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(v["schema"], SCHEMA);
    assert_eq!(v["params"], serde_json::to_value(Params::quick(9)).unwrap());
    assert_eq!(v["document"]["source"], "synthetic");
    assert_eq!(v["document"]["synthetic_seed"], 9);
    assert!(v["document"]["file"].is_null());
    assert!(v["memory_per_intent"]["b2_comparison"].is_null());
    for key in [
        "host",
        "build",
        "revert_chain",
        "old_delete_undo",
        "retained_rebuild",
        "memory_per_intent",
        "notes",
    ] {
        assert!(!v[key].is_null(), "{key}");
    }
    let runs = v["revert_chain"]["runs"].as_array().unwrap();
    assert_eq!(runs.len(), Params::quick(9).chain_lengths.len());
    // The artifact round-trips through its own type.
    let art: b3::B3Artifact = serde_json::from_value(v).unwrap();
    assert_eq!(art.old_delete_undo.ks.len(), Params::quick(9).undo_ks.len());
    assert_eq!(
        art.old_text_delete_undo.ks.len(),
        Params::quick(9).old_text_ks.len()
    );
    assert!(
        b3::cmd(&["--quick".to_string()]).is_err(),
        "--out is required"
    );
    // The binary that ran is identified by the digest of its bytes.
    assert_eq!(
        art.binary
            .as_ref()
            .and_then(|b| b.sha256.as_ref())
            .map(String::len),
        Some(64)
    );
    // The result tables come from the JSON, and `--table` reads it back.
    let md = b3::table::markdown(&art);
    for heading in [
        "**1. Revert chain**",
        "**2. Undo of the transaction containing",
        "**2b.",
        "**3.",
        "**4.",
    ] {
        assert!(md.contains(heading), "{heading}");
    }
    assert!(md.contains(&format!("| {} |", art.revert_chain.runs[0].l)));
    b3::cmd(&["--table".to_string(), out.display().to_string()]).unwrap();
}

/// Delta review, finding 14: the reader takes the v1 artifact committed at
/// `a46542b5c` (kept verbatim as a fixture). Fields v1 lacks show as "not
/// recorded", never as zero or empty, and v1's copied manifest digest is
/// not passed off as a digest of the bytes read.
#[test]
fn table_reads_the_v1_artifact() {
    let v1 = include_str!("fixtures/b3-v1-a46542b5c.json");
    let art = b3::table::read(v1).unwrap();
    assert_eq!(art.schema, b3::SCHEMA_V1);
    assert!(art.binary.is_none() && art.low_power_mode.is_none());
    assert_eq!(art.document.sha256, None);
    assert_eq!(
        art.document.sha256_manifest.as_deref(),
        Some(intent_mem::B2_C2_SHA256)
    );
    assert_eq!(art.document.sha256_matches_manifest, None);
    assert!(art.old_delete_undo.label.is_none());
    for k in &art.old_delete_undo.ks {
        assert!(k.cover_indices.is_none() && k.cover_deletes.is_none());
        assert!(k.cover_ops.is_some(), "v1 recorded cover_ops");
    }
    assert_eq!(art.retained_rebuild.retained_alive_at_peak_bytes, None);
    // What v1 did record comes through unchanged.
    assert_eq!(art.old_delete_undo.ks[0].cover_ops, Some(46));
    assert_eq!(art.memory_per_intent.per_txn.heap.live_delta, 23_630_464);
    assert_eq!(art.revert_chain.runs.len(), 5);

    let md = b3::table::markdown(&art);
    let nr = b3::table::NOT_RECORDED;
    assert!(md.contains(&format!("binary sha256 {nr}")), "{md}");
    assert!(md.contains(&format!("low power mode {nr}")));
    assert!(md.contains(&format!("sha256 of the bytes read {nr}")));
    assert!(md.contains(&format!("| 46 ({nr} + {nr}) |")));
    assert!(md.contains(&format!(
        "retained bytes alive at the peak, inferred (MB) | {nr} |"
    )));
    assert!(!md.contains("(0 + 0)") && !md.contains("| 0.00 |"));

    // An unknown schema is refused.
    let mut v: Value = serde_json::from_str(v1).unwrap();
    v["schema"] = Value::from("deve-proto-bench/b6-b3/v9");
    assert!(b3::table::read(&v.to_string()).is_err());
}

#[test]
fn sha256_matches_the_fips_vectors() {
    use b3::sha256::hex;
    // FIPS 180-4 examples (NIST CSRC "SHA256.pdf", "SHA256_2_block"), the
    // empty message, and one million 'a' (NIST CAVS long message).
    assert_eq!(
        hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // 56 bytes: the length field no longer fits, so padding takes two blocks.
    assert_eq!(
        hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        hex(&vec![b'a'; 1_000_000]),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn trace_digest_is_of_the_bytes_read_and_gates_the_b2_comparison() {
    let bytes = CONCURRENT.as_bytes().to_vec();
    let digest = b3::sha256::hex(&bytes);
    // A manifest that pins these bytes: recorded and matching.
    let good = format!("{digest}  traces/C2.json\n");
    let d = b3::document_from_bytes("C2", "C2.json", bytes.clone(), Some(&good)).unwrap();
    assert_eq!(d.info.sha256.as_deref(), Some(digest.as_str()));
    assert_eq!(d.info.sha256_matches_manifest, Some(true));
    assert_eq!(d.info.file.as_deref(), Some("C2.json"));
    // A file named C2.json whose bytes are not B2's, even with a manifest
    // that claims the real C2 digest: the digest recorded is the computed
    // one, the mismatch is flagged, and no B2 comparison is made.
    let claim = format!("{}  traces/C2.json\n", intent_mem::B2_C2_SHA256);
    let d = b3::document_from_bytes("C2", "C2.json", bytes.clone(), Some(&claim)).unwrap();
    assert_eq!(d.info.sha256.as_deref(), Some(digest.as_str()));
    assert_eq!(
        d.info.sha256_manifest.as_deref(),
        Some(intent_mem::B2_C2_SHA256)
    );
    assert_eq!(d.info.sha256_matches_manifest, Some(false));
    assert_eq!(b3::b2_reference(&d.info), None);
    let d = b3::document_from_bytes("C2", "C2.json", bytes, None).unwrap();
    assert_eq!(d.info.sha256_matches_manifest, None);
    // Only the exact digest enables it, with B2's exact baseline.
    let mut info = d.info;
    info.sha256 = Some(intent_mem::B2_C2_SHA256.to_string());
    assert_eq!(b3::b2_reference(&info), Some(15_107_713));
}
