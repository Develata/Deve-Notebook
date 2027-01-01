//! A run that stops early must be recorded as such and must not look like a
//! pass anywhere.

use deve_proto_bench::convert::IdScheme;
use deve_proto_bench::measure::ReplayOptions;
use deve_proto_bench::run::{Mode, build_artifact, run_text};
use std::time::Duration;

fn opts() -> ReplayOptions {
    ReplayOptions {
        cap: Duration::from_secs(60),
        visible_every: 1,
        mem_cap_bytes: 1 << 30,
        id_scheme: IdScheme::Trace,
    }
}

/// The second transaction inserts at position 10 of a 3-character document.
const BAD: &str = r#"{"endContent":"abcx","txns":[
    {"patches":[[0,0,"abc"]]},
    {"patches":[[10,0,"x"]]}]}"#;

fn run() -> deve_proto_bench::run::ModeOutput {
    run_text(
        "bad",
        "bad.json",
        BAD.to_string(),
        None,
        Mode::EgWalker,
        &opts(),
    )
    .unwrap()
}

#[test]
fn an_apply_error_is_recorded() {
    let out = run();
    let eg = out.egwalker.unwrap();
    let a = &eg.apply_pass;
    assert!(
        a.stop_reason.starts_with("apply_error at event 1"),
        "{}",
        a.stop_reason
    );
    assert!(!a.completed);
    assert_eq!((a.events_reached, a.events_total), (1, 2));
    assert!(!a.end_content.reached);
    assert_eq!(a.end_content.matched, None);
    // Pass 2 replays only the prefix pass 1 reached, and that prefix is fine.
    let v = eg.visible_pass.unwrap();
    assert_eq!((v.events_limit, v.events_reached), (1, 1));
}

#[test]
fn an_unfinished_run_has_no_passing_trigger() {
    let art = build_artifact(run(), None, None).unwrap();
    // One slow event on a busy machine can already exceed a threshold. That
    // firing is decisive also for an unfinished run, so only a pass is wrong.
    for t in &art.thresholds {
        assert_ne!(t.verdict, "pass", "{}", t.id);
    }
    let fired = art.thresholds.iter().any(|t| t.verdict == "fail");
    assert_eq!(art.b2_triggered_on_this_trace, fired);
}
