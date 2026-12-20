use super::*;
use deve_core::{Point, Point::*, take_hook_counts, with_hook_counts, with_point_observer};
use deve_ledger::store::{CrashCut, CrashEvent, with_commit_failure, with_crash_observer};
use std::cell::RefCell;
use std::rc::Rc;

fn trace(run: impl FnOnce()) -> Vec<(Point, usize)> {
    let points = Rc::new(RefCell::new(Vec::new()));
    let sink = points.clone();
    with_point_observer(move |point, n| sink.borrow_mut().push((point, n)), run);
    Rc::into_inner(points).unwrap().into_inner()
}

fn selected(points: &[(Point, usize)], kinds: &[Point]) -> Vec<(Point, usize)> {
    points
        .iter()
        .copied()
        .filter(|(p, _)| kinds.contains(p))
        .collect()
}

#[test]
fn command_points_bracket_judgments_admissions_and_publication() {
    let (_db, mut e, b) = setup("abc");
    let points = trace(|| {
        success(&mut e, 1, &edit(b, false, &[(1, 1, "z")]), 2);
    });
    let expected = [
        (CommandPreflightBegin, 1),
        (CommandPreflightEnd, 1),
        (TrialBegin, 1),
        (JudgmentBegin, 1),
        (TrialApplyAfter, 1),
        (JudgmentEnd, 1),
        (IndexAdmissionBegin, 1),
        (IndexAdmissionEnd, 1),
        (JudgmentBegin, 2),
        (TrialApplyAfter, 2),
        (JudgmentEnd, 2),
        (IndexAdmissionBegin, 2),
        (IndexAdmissionEnd, 2),
        (TrialEnd, 1),
        (ReceiptBegin, 1),
        (RecordAfter, 1),
        (ReceiptEnd, 1),
        (CommitInfoBegin, 1),
        (DeliveryRowAfter, 1),
        (CommitInfoEnd, 1),
        (CommitBegin, 1),
        (CommitBefore, 1),
        (CommitAfter, 1),
        (CommitEnd, 1),
        (CommandHotPublish, 1),
        (EventsBegin, 1),
        (EventsEnd, 1),
    ];
    assert_eq!(selected(&points, &expected.map(|(p, _)| p)), expected);
}

#[test]
fn diff_points_follow_search_backtrack_and_fallback() {
    use deve_core::diff::{StopReason, diff_v1};
    let points = trace(|| {
        for (limit, reason) in [(100, StopReason::Myers), (0, StopReason::WMax)] {
            let result = diff_v1("abc", "azc", DiffLimits::for_tests(10, limit)).unwrap();
            assert_eq!(result.trace.reason, reason);
        }
    });
    let phases = [
        DiffTrimBegin,
        DiffTrimEnd,
        DiffMiddlesBegin,
        DiffMiddlesEnd,
        DiffSearchBegin,
        DiffSearchEnd,
        DiffBacktrackBegin,
        DiffBacktrackEnd,
        DiffSlideBegin,
        DiffSlideEnd,
        DiffReplayBegin,
        DiffReplayEnd,
    ];
    let mut expected = phases.map(|p| (p, 1)).to_vec();
    expected.extend(
        phases
            .into_iter()
            .filter(|p| !matches!(p, DiffBacktrackBegin | DiffBacktrackEnd))
            .map(|p| (p, 2)),
    );
    assert_eq!(points, expected);
}

#[test]
fn hidden_order_points_wrap_the_slot_query() {
    let (_db, mut e, b) = setup("abcde");
    admit(&mut e, &peer(b, 30, del(2, 1)));
    admit(&mut e, &peer(b, 31, ins(2, "X")));
    let points = trace(|| {
        success(&mut e, 1, &edit(b, true, &[(1, 3, "")]), 1);
    });
    assert_eq!(
        selected(
            &points,
            &[OrderInSlotBegin, OrderInSlotEnd, CommandPreflightBegin]
        ),
        [
            (OrderInSlotBegin, 1),
            (OrderInSlotEnd, 1),
            (CommandPreflightBegin, 1)
        ]
    );
    assert_eq!(read(&mut e).text, "aXe");
}

#[test]
fn cold_view_points_match_unarmed_counts_and_reset_in_callbacks() {
    let (_db, mut e, _) = setup("abc");
    let (_, unarmed) = with_hook_counts(|| assert_eq!(read(&mut e).text, "abc"));
    assert_eq!(unarmed.boundaries, 4);
    assert!(unarmed.barriers > 0 && unarmed.profile_active > 0);
    let (points, armed) = with_hook_counts(|| {
        trace(|| {
            assert_eq!(read(&mut e).text, "abc");
        })
    });
    assert_eq!(armed, unarmed);
    assert_eq!(
        selected(
            &points,
            &[
                ViewLoadBegin,
                ViewReplayBegin,
                TextRowBefore,
                ViewReplayEnd,
                ViewLoadEnd
            ]
        ),
        [
            (ViewLoadBegin, 1),
            (ViewReplayBegin, 1),
            (TextRowBefore, 1),
            (ViewReplayEnd, 1),
            (ViewLoadEnd, 1)
        ]
    );
    with_hook_counts(|| {
        with_point_observer(
            |point, _| match point {
                ViewReplayBegin => {
                    take_hook_counts();
                }
                ViewReplayEnd => {
                    let counts = take_hook_counts();
                    assert_eq!(counts.boundaries, 1);
                    assert_eq!(counts.barriers, 1);
                }
                _ => {}
            },
            || read(&mut e),
        )
    });
}

#[test]
fn timing_keeps_crash_barriers_ordinals_and_cuts() {
    let run_once = |timed| {
        let (_db, mut e, b) = setup("abc");
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        let mut append = || success(&mut e, 1, &edit(b, false, &[(3, 0, "x")]), 1);
        let receipt = with_crash_observer(
            move |event| {
                if let CrashEvent::Barrier {
                    site,
                    phase,
                    ordinal,
                    cut,
                } = event
                {
                    sink.borrow_mut().push((site, phase, ordinal, cut));
                }
            },
            false,
            || {
                if timed {
                    with_point_observer(|_, _| {}, append)
                } else {
                    append()
                }
            },
        );
        (receipt, Rc::into_inner(events).unwrap().into_inner())
    };
    let baseline = run_once(false);
    assert!(
        baseline
            .1
            .contains(&("commit", "before", 1, CrashCut::BeforeCommit))
    );
    assert!(
        baseline
            .1
            .contains(&("commit", "after", 1, CrashCut::Published))
    );
    assert!(baseline.1.iter().any(|e| e.3 == CrashCut::DuringCommit));
    assert_eq!(run_once(true), baseline);
}

#[test]
fn commit_failure_closes_timing_without_publishing() {
    let (_db, mut e, b) = setup("abc");
    let session = e.open_session(key("K")).unwrap();
    let points = trace(|| {
        let result =
            with_commit_failure(|| e.command(&session, [1; 16], &edit(b, false, &[(3, 0, "x")])));
        assert!(result.is_err());
    });
    assert_eq!(
        selected(
            &points,
            &[
                CommitBegin,
                CommitBefore,
                CommitAfter,
                CommitEnd,
                CommandHotPublish,
                EventsBegin
            ]
        ),
        [(CommitBegin, 1), (CommitBefore, 1), (CommitEnd, 1)]
    );
}

#[test]
fn warm_append_a3_and_live_fixed_cache_charges() {
    let (db, b) = seed_db("abc");
    let budget = 1 << 20;
    let store = Store::open(
        db.0.path(),
        repo("R1"),
        Options {
            replica_budget: budget,
            a3_counting: true,
            ..Options::default()
        },
        CLOCK,
    )
    .unwrap();
    let mut e = Engine::new(
        store,
        db.0.path(),
        budget,
        Box::new(Signer("K")),
        Box::new(|| Some(1000)),
    )
    .unwrap();
    let head = success(&mut e, 1, &edit(b, false, &[(3, 0, "x")]), 1).inline_ops[0].id;
    e.test_take_a3_counters();
    success(&mut e, 2, &edit(head, false, &[(4, 0, "y")]), 1);
    let work = e.test_take_a3_counters();
    assert!(work.hot_hits >= 1);
    assert_eq!((work.trusted_replay, work.replica_load_frames), (0, 0));
    assert_eq!(e.test_take_a3_counters(), Default::default());

    assert_eq!(read(&mut e).text, "abcxy");
    let fixed = Frontier::from([b]);
    assert_eq!(read_at(&mut e, At::Frontier(fixed.clone())).text, "abc");
    let cache = e.test_cache_charges();
    assert_eq!(cache.budget, budget);
    assert_eq!(cache.entries.len(), 3);
    let bytes = |scope, fixed| {
        cache
            .entries
            .iter()
            .find(|v| v.branch == MAIN && v.scope == scope && v.fixed == fixed)
            .unwrap()
            .bytes
            .unwrap() as u128
    };
    let main = bytes(Scope::Tree, None);
    let live = bytes(Scope::Document(doc()), None);
    let old = bytes(Scope::Document(doc()), Some(fixed));
    assert!(main > 0 && live > 0 && old > 0);
    assert_eq!(cache.charged, live + old);
    assert_eq!(cache.resident, Some(cache.charged + main));
}
