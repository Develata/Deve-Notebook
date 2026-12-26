use super::*;
use deve_core::{Point, Point::*, take_hook_counts, with_hook_counts, with_point_observer};
use deve_ledger::store::{CrashCut, CrashEvent, with_commit_failure, with_crash_observer};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[path = "../../../../deve-ledger/tests/common/allocations.rs"]
pub(super) mod allocations;

pub(super) fn trace(run: impl FnOnce()) -> Vec<(Point, usize)> {
    trace_checked(|_, _| {}, run)
}

fn trace_checked(
    check: impl Fn(Point, usize) + 'static,
    run: impl FnOnce(),
) -> Vec<(Point, usize)> {
    let points = Rc::new(RefCell::new(Vec::new()));
    let sink = points.clone();
    with_point_observer(
        move |point, n| {
            check(point, n);
            sink.borrow_mut().push((point, n));
        },
        run,
    );
    Rc::into_inner(points).unwrap().into_inner()
}

pub(super) fn selected(points: &[(Point, usize)], kinds: &[Point]) -> Vec<(Point, usize)> {
    points
        .iter()
        .copied()
        .filter(|(p, _)| kinds.contains(p))
        .collect()
}

#[test]
fn command_points_bracket_judgments_admissions_and_publication() {
    let (_db, mut e, b) = setup("abc");
    let _subscription = e.subscribe(MAIN, Scope::Document(doc())).unwrap();
    let before = signatures();
    let points = trace_checked(
        move |point, n| match point {
            SignBegin => assert_eq!(signatures() - before, n - 1),
            SignEnd => assert_eq!(signatures() - before, n),
            EventsBegin => {
                take_hook_counts();
            }
            EventsEnd => {
                let work = take_hook_counts();
                assert_eq!(
                    work.check_live_cut_fault, 1,
                    "missing subscribed view must load"
                );
                assert!(
                    work.check_view_update_fault > 0,
                    "view must apply the commit"
                );
            }
            _ => {}
        },
        || {
            success(&mut e, 1, &edit(b, false, &[(1, 1, "z")]), 2);
        },
    );
    let expected = [
        (AuthorizationBegin, 1),
        (AuthorizationEnd, 1),
        (CommandPreflightBegin, 1),
        (CommandPreflightEnd, 1),
        (TrialBegin, 1),
        (SignBegin, 1),
        (SignEnd, 1),
        (JudgmentBegin, 1),
        (TrialApplyAfter, 1),
        (JudgmentEnd, 1),
        (IndexAdmissionBegin, 1),
        (IndexAdmissionEnd, 1),
        (SignBegin, 2),
        (SignEnd, 2),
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
        DiffBacktrackBegin,
        DiffBacktrackEnd,
        DiffSearchEnd,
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
fn since_points_wrap_the_list() {
    fn check(point: Point, _: usize) {
        match point {
            SinceBegin | SinceNamedBegin => {
                take_hook_counts();
            }
            SinceEnd => assert_eq!(take_hook_counts().diff_since, 1),
            SinceNamedEnd => assert_eq!(take_hook_counts().diff_since_named, 1),
            _ => {}
        }
    }
    let kinds = [
        SinceBegin,
        SinceEnd,
        SinceNamedBegin,
        SinceNamedEnd,
        CommandPreflightBegin,
    ];
    let (_db, mut e, b) = setup("abcde");
    admit(&mut e, &peer(b, 30, del(2, 1)));
    admit(&mut e, &peer(b, 31, ins(2, "X")));
    // A refusal reads names; a `--merge` commit does not (D93).
    let points = trace_checked(check, || {
        let r = answer(&mut e, 1, &edit(b, false, &[(1, 3, "")]));
        assert!(matches!(r.state, ReceiptState::Rejected { .. }), "{r:?}");
    });
    assert_eq!(
        selected(&points, &kinds),
        [
            (SinceBegin, 1),
            (SinceEnd, 1),
            (SinceNamedBegin, 1),
            (SinceNamedEnd, 1)
        ]
    );
    let points = trace_checked(check, || {
        success(&mut e, 2, &edit(b, true, &[(1, 3, "")]), 1);
    });
    assert_eq!(
        selected(&points, &kinds),
        [(SinceBegin, 1), (SinceEnd, 1), (CommandPreflightBegin, 1)]
    );
    assert_eq!(read(&mut e).text, "aXe");
}

#[test]
fn cold_view_points_match_unarmed_counts_and_reset_in_callbacks() {
    let (_db, mut e, _) = setup("abc");
    let (_, unarmed) = with_hook_counts(|| assert_eq!(read(&mut e).text, "abc"));
    assert_eq!(unarmed.boundaries, 4);
    assert_eq!((unarmed.crash_row, unarmed.load_frame), (1, 1));
    assert_eq!(
        (unarmed.profile_decode, unarmed.profile_materialize),
        (1, 1)
    );
    assert_eq!(unarmed.profile_active, 2 + unarmed.profile_log_range);
    assert_eq!((unarmed.profile_run, unarmed.crash_begin), (0, 0));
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
fn single_entry_skips_command_phases() {
    let (_db, mut e, b) = setup("abc");
    let points = trace(|| {
        let frame = peer(b, 30, ins(3, "x"));
        let Settlement::Receipt(receipt) = entry(&mut e, req("K", 1), &[&frame]) else {
            panic!()
        };
        assert_eq!(receipt.state, ReceiptState::Committed);
    });
    assert_eq!(
        selected(
            &points,
            &[
                CommandPreflightBegin,
                TrialBegin,
                SignBegin,
                ReceiptBegin,
                CommitInfoBegin,
                CommitBegin,
                CommitEnd,
                EventsBegin,
                EventsEnd
            ]
        ),
        [
            (CommitBegin, 1),
            (CommitEnd, 1),
            (EventsBegin, 1),
            (EventsEnd, 1)
        ]
    );
}

#[test]
fn cold_undo_counts_membership_queries() {
    let (_db, mut e, b) = setup("abc");
    let gone = admit(&mut e, &peer(b, 40, del(1, 1)));
    // A concurrent operation with the same intent cannot be answered
    // from the closed prefix. Undo must exclude it via the replay index.
    admit(&mut e, &peer(b, 40, ins(3, "x")));
    admit(&mut e, &peer(gone, 41, undo(40)));
    let (_, counts) = with_hook_counts(|| assert_eq!(read(&mut e).text, "abcx"));
    assert!(counts.replay_past_read > 0);
    assert_eq!(counts.profile_query, counts.replay_past_read);
    assert_eq!(counts.counting_judgment, counts.replay_past_read);
    assert!(counts.counting_load >= 2 * counts.replay_past_read);
}

#[test]
fn unarmed_append_and_profile_counts() {
    let (db, b) = seed_db("abc");
    let (store, open) = with_hook_counts(|| db.open());
    assert_eq!(open.crash_configure, 1);
    for trusted in [false, true] {
        let (_, profile) = with_hook_counts(|| {
            store
                .test_profile_load(Target::Doc(doc()), trusted)
                .unwrap()
        });
        assert_eq!(profile.profile_run, 1);
        assert_eq!(profile.kernel_replay, u64::from(!trusted));
        assert_eq!(profile.trusted_replay, u64::from(trusted));
        assert_eq!(profile.kernel_load_counters, u64::from(trusted));
    }
    store.close().unwrap();
    let mut e = db.engine();
    let request = edit(b, false, &[(3, 0, "x")]);
    let (_, counts) = with_hook_counts(|| success(&mut e, 1, &request, 1));
    assert!(counts.chunk_access > 0 && counts.stored_row_predicate > 0);
    assert!(counts.counting_load > 0 && counts.observations_load > 0);
    assert_eq!(counts.load_frame, 2);
    assert_eq!((counts.profile_decode, counts.profile_materialize), (2, 2));
    assert_eq!(
        (counts.crash_begin, counts.crash_content, counts.crash_ended),
        (1, 1, 0)
    );
    assert_eq!(
        (
            counts.crash_commit,
            counts.crash_armed,
            counts.crash_committed
        ),
        (1, 1, 0)
    );
    assert!(
        counts.crash_primary_written > 0 && counts.crash_synced > 0 && counts.observe_header > 0
    );
    assert_eq!((counts.trusted_replay, counts.kernel_load_counters), (1, 1));
    assert_eq!((counts.forced_parked, counts.judgment_kernel), (1, 1));
    assert!(counts.fault_check > 0 && counts.dependency_frame > 0);
    let (_, retry) = with_hook_counts(|| receipt(run(&mut e, req("K", 1), &request)));
    assert_eq!(
        (retry.crash_begin, retry.crash_content, retry.crash_ended),
        (1, 0, 1)
    );
}

#[test]
fn timing_keeps_crash_events_ordinals_and_cuts() {
    use CrashEvent::*;
    let run_once = |timing| {
        let (_db, mut e, b) = setup("abc");
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        let request = edit(b, false, &[(3, 0, "x")]);
        let append = || {
            let first = success(&mut e, 1, &request, 1);
            // An idempotent retry ends the second transaction without committing.
            assert_eq!(receipt(run(&mut e, req("K", 1), &request)), first);
            first
        };
        let record = move |event| sink.borrow_mut().push(event);
        let calls = Rc::new(Cell::new(0));
        let seen = calls.clone();
        let tick = move |point, n| {
            if point == SavepointAfter {
                seen.set(seen.get() + 1);
                assert_eq!(n, seen.get());
            }
        };
        let receipt = match timing {
            None => with_crash_observer(record, false, append),
            Some(true) => with_crash_observer(record, false, || with_point_observer(tick, append)),
            Some(false) => with_point_observer(tick, || with_crash_observer(record, false, append)),
        };
        assert_eq!(calls.get(), if timing.is_some() { 2 } else { 0 });
        (receipt, Rc::into_inner(events).unwrap().into_inner())
    };
    let baseline = run_once(None);
    let events = &baseline.1;
    assert!(events.contains(&Barrier {
        site: "commit",
        phase: "before",
        ordinal: 1,
        cut: CrashCut::BeforeCommit
    }));
    assert!(events.contains(&Barrier {
        site: "commit",
        phase: "after",
        ordinal: 1,
        cut: CrashCut::Published
    }));
    assert!(events.iter().any(|e| matches!(
        e,
        Barrier {
            cut: CrashCut::DuringCommit,
            ..
        }
    )));
    assert!(events.contains(&Begin(1)) && events.contains(&Committed(1)));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Content(1, _, Some(1000))))
    );
    assert!(events.contains(&Begin(2)) && events.contains(&Ended(2)));
    assert_eq!(run_once(Some(true)), baseline);
    assert_eq!(run_once(Some(false)), baseline);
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

#[test]
fn diff_boundaries_enclose_scalar_reads_and_buffer_lifetimes() {
    use deve_core::diff::{BaseText, StopReason, diff_v1};
    struct Base(Rc<Cell<usize>>);
    impl BaseText for Base {
        fn len(&self) -> u32 {
            5
        }
        fn scalars_from(&self, start: u32) -> impl Iterator<Item = char> + '_ {
            "abcde"
                .chars()
                .skip(start as usize)
                .inspect(|_| self.0.set(self.0.get() + 1))
        }
    }

    for (distance, work, reason) in [
        (10, 100, StopReason::Myers),
        (10, 2, StopReason::WMax),
        (1, 100, StopReason::DMax),
    ] {
        let reads = Rc::new(Cell::new(0));
        let base = Base(reads.clone());
        // Reserve the entire trace before measuring. Check after returning,
        // since an assertion in a nested End could panic again during unwind.
        let samples = Rc::new(RefCell::new(Vec::with_capacity(12)));
        let sink = samples.clone();
        let (_, counts) = with_hook_counts(|| {
            with_point_observer(
                move |point, _| {
                    sink.borrow_mut()
                        .push((point, reads.get(), allocations::snapshot()));
                },
                || {
                    let result =
                        diff_v1(&base, "abZde", DiffLimits::for_tests(distance, work)).unwrap();
                    assert_eq!(result.trace.reason, reason);
                },
            )
        });
        assert_eq!(counts.diff_calls, 1);
        let samples = samples.borrow();
        let at = |point| samples.iter().find(|s| s.0 == point).copied().unwrap();
        let delta = |begin, end| {
            let (_, i, a) = at(begin);
            let (_, j, b) = at(end);
            (j - i, b.allocations - a.allocations, b.frees - a.frees)
        };
        assert_eq!(
            delta(DiffTrimBegin, DiffTrimEnd).0,
            6,
            "prefix and aligned tail"
        );
        assert_eq!(
            delta(DiffMiddlesBegin, DiffMiddlesEnd),
            (1, 2, 0),
            "both char buffers"
        );
        let raw = if reason == StopReason::Myers {
            assert!(
                delta(DiffSearchBegin, DiffBacktrackBegin).1 >= 3,
                "rounds before backtracking"
            );
            assert_eq!(
                delta(DiffBacktrackBegin, DiffBacktrackEnd),
                (0, 1, 0),
                "raw hunk buffer"
            );
            1
        } else {
            0
        };
        let (_, allocated, freed) = delta(DiffSearchBegin, DiffSearchEnd);
        assert!(freed >= 2, "round table and completed values");
        assert_eq!(allocated, freed + raw, "only backtrack output survives");
        let (windows, buffers, _) = delta(DiffSlideBegin, DiffSlideEnd);
        assert!(windows > 0, "slide windows");
        assert_eq!(buffers, 2, "hunks and ranges");
        assert_eq!(
            delta(DiffReplayBegin, DiffReplayEnd).0,
            5,
            "gap, deletion and tail"
        );
    }
}

#[test]
fn command_write_work() {
    use deve_ledger::store::HookCounts;
    let three = &[(0, 0, "x"), (1, 0, "y"), (2, 0, "z")][..];
    for (splices, q, resident, nodes) in [
        (three, 3, false, 0),
        (&three[..1], 1, false, 0),
        // Replace siblings fork the chain.
        (&[(1, 1, "z")], 2, false, 3),
        (three, 3, true, 0),
    ] {
        let (db, b) = seed_db("abc");
        let mut store = Store::open(
            db.0.path(),
            repo("R1"),
            Options {
                replica_budget: 1 << 22,
                ..Options::default()
            },
            CLOCK,
        )
        .unwrap();
        store.set_shadow_oracle(false);
        let mut e = Engine::new(
            store,
            db.0.path(),
            if resident { 1 << 22 } else { 0 },
            Box::new(Signer("K")),
            Box::new(|| Some(1000)),
        )
        .unwrap();
        let session = e.open_session(key("K")).unwrap();
        // Warm the judging replica independently of the core view.
        let warm = request(Command::DocEdit {
            doc: doc(),
            base: at(b, 499),
            merge: false,
            input: list(&[(3, 0, "!")]),
        });
        let head = receipt(run_in(&mut e, &session, [1; 16], &warm)).inline_ops[0].id;
        if resident {
            assert_eq!(read(&mut e).text, "abc!");
        }
        assert_eq!(
            e.test_cache_state(MAIN, Scope::Document(doc())).is_some(),
            resident
        );
        let r = edit(head, false, splices);
        let grant = id(&fixture("gH"));
        let ((answer, hashed), c) =
            with_hook_counts(|| HookCounts::with_op_ids(|| run_in(&mut e, &session, [2; 16], &r)));
        let got = receipt(answer);
        assert_eq!(got.state, ReceiptState::Committed);
        assert_eq!(got.op_count, q);
        let hashes = |id| hashed.iter().filter(|&&h| h == id).count() as u64;
        assert_eq!(c.op_encodings, 3 * q);
        // No listener, so the event's admissions are never copied.
        assert_eq!(c.admission_copies, 0);
        assert_eq!((c.signatures, c.verifications, c.trie_nodes), (q, q, nodes));
        // The cut selects one grant independently of the writer trial.
        assert_eq!((c.stored_grants, hashes(grant)), (2, 2));
        let per_op = 4 + u64::from(resident);
        assert_eq!(got.inline_ops.len() as u64, q);
        for op in &got.inline_ops {
            assert!(op.new);
            assert_eq!(hashes(op.id), per_op);
        }
        // Without a live view preparation replays the two historical rows.
        let replay = u64::from(!resident);
        assert_eq!((hashes(b), hashes(head)), (replay, replay));
        assert_eq!(c.op_id_hashes, q * per_op + 2 + 2 * replay);
    }
}

/// Listeners share one copy of a commit's admissions; without one, none.
#[test]
fn listeners_share_one_admissions_copy() {
    let (_db, mut e, b) = setup("abc");
    let (r, alone) = with_hook_counts(|| success(&mut e, 1, &edit(b, false, &[(3, 0, "x")]), 1));
    assert_eq!(alone.admission_copies, 0);
    let first = e.subscribe(MAIN, Scope::Document(doc())).unwrap();
    let second = e.subscribe(MAIN, Scope::Tree).unwrap();
    let head = r.inline_ops[0].id;
    let (_, shared) =
        with_hook_counts(|| success(&mut e, 2, &edit(head, false, &[(0, 0, "y")]), 1));
    assert_eq!(shared.admission_copies, 1);
    let (one, two) = (first.try_recv().unwrap(), second.try_recv().unwrap());
    assert!(std::sync::Arc::ptr_eq(&one, &two));
    assert_eq!(one.admissions.len(), 1);
}

#[test]
fn one_byte_insert_fits_the_initial_buffer() {
    let mut op = world().get("tX").op.clone();
    op.payload = ins(0, "x");
    let before = allocations::snapshot();
    let body = encode(&op);
    let after = allocations::snapshot();
    assert_eq!(body.len(), 246);
    assert_eq!(after.allocations - before.allocations, 1);
}
