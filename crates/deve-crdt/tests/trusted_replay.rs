//! P2c-0: the trusted replay entry `apply_admitted` against `apply`
//! (`docs/work/2-p2c.md`, "Tests", groups A, B and C).
//!
//! Every test lives in `mod trusted`, so `cargo test trusted` selects them
//! (the release run of "Acceptance commands"). Every comparison gives the
//! entry a reference `ReplayPast` computed by test code from the test's
//! own event list (`common::replay_past`), never by a kernel.

mod common;

mod trusted {
    use super::common::replay_past::{RefPast, WrongPast};
    use super::common::tree_undo_fixtures::{create, mv, node, tree_revert, tree_undo};
    use super::common::undo_fixtures::{delete, insert, op, revert, undo};
    use deve_crdt::testkit::{
        PastWalkSteps, ReplayCounters, Rng, TextHistoryConfig, TextUndoConfig, TreeHistoryConfig,
        TreeUndoConfig, random_delivery_order, text_history, text_undo_history, tree_history,
        tree_undo_history,
    };
    use deve_crdt::text::{EgWalkerText, TextReplica};
    use deve_crdt::tree::{MoveTree, TreeReplica};
    use deve_crdt::{LogCorrupt, ReplayError};
    use deve_model::{NodeId, OpId, TextEvent, TextOp, TreeEvent, TreeOp};
    use std::sync::mpsc;
    use std::time::Duration;

    const A: u64 = 1;
    const B: u64 = 2;
    const C: u64 = 3;
    const H: u64 = 4;
    const ROOT: NodeId = NodeId::ROOT;

    // ------------------------------------------------------------------
    // Support
    // ------------------------------------------------------------------

    /// Runs `case` on its own thread and takes the verdict from the message
    /// it sends last. A case that does not finish by the deadline fails the
    /// test; the thread is never joined, so a thread stuck after sending
    /// cannot hold the test either (spec, "Acceptance commands").
    fn within<T: Send + 'static>(secs: u64, case: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(case());
        });
        match rx.recv_timeout(Duration::from_secs(secs)) {
            Ok(v) => v,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("case did not finish within {secs} s"),
            Err(mpsc::RecvTimeoutError::Disconnected) => panic!("case panicked"),
        }
    }

    fn counters_t(r: &EgWalkerText) -> ReplayCounters {
        r.replay_counters()
    }

    fn counters_m(r: &MoveTree) -> ReplayCounters {
        r.replay_counters()
    }

    /// Every observable of the postcondition, text.
    fn same_text(a: &EgWalkerText, b: &EgWalkerText, ctx: &str) {
        assert_eq!(a.visible(), b.visible(), "visible: {ctx}");
        assert_eq!(a.undone(), b.undone(), "undone: {ctx}");
        assert_eq!(a.control(), b.control(), "control: {ctx}");
        assert_eq!(a.stats(), b.stats(), "stats: {ctx}");
        assert_eq!(
            a.applied_frontier(),
            b.applied_frontier(),
            "frontier: {ctx}"
        );
        assert_eq!(a.internal_records(), b.internal_records(), "records: {ctx}");
        assert_eq!(a.internal_base(), b.internal_base(), "base: {ctx}");
        assert_eq!(a.document_spans(), b.document_spans(), "spans: {ctx}");
        b.check_invariants()
            .unwrap_or_else(|e| panic!("invariants: {e}: {ctx}"));
    }

    /// Every observable of the postcondition, tree.
    fn same_tree(a: &MoveTree, b: &MoveTree, ctx: &str) {
        assert!(a == b, "MoveTree: {ctx}");
        assert_eq!(
            a.replayed_entries(),
            b.replayed_entries(),
            "replayed: {ctx}"
        );
        assert_eq!(a.nodes(), b.nodes(), "nodes: {ctx}");
        assert_eq!(a.control(), b.control(), "control: {ctx}");
    }

    fn reason(r: Result<(), LogCorrupt>) -> &'static str {
        match r {
            Ok(()) => panic!("expected LogCorrupt, got Ok"),
            Err(e) => e.reason,
        }
    }

    /// Replays `events` through the entry with an exact past, in order,
    /// expecting `Ok` for all but the last, and returns the last answer.
    fn text_entry_last(events: &[TextEvent], past: &mut WrongPast) -> Result<(), LogCorrupt> {
        let mut r = EgWalkerText::new();
        let (last, init) = events.split_last().unwrap();
        for e in init {
            past.exact.add_text(e);
            r.apply_admitted(e, past).unwrap();
        }
        past.exact.add_text(last);
        r.apply_admitted(last, past)
    }

    fn tree_entry_last(events: &[TreeEvent], past: &mut WrongPast) -> Result<(), LogCorrupt> {
        let mut r = MoveTree::default();
        let (last, init) = events.split_last().unwrap();
        for e in init {
            past.exact.add_tree(e);
            r.apply_admitted(e, past).unwrap();
        }
        past.exact.add_tree(last);
        r.apply_admitted(last, past)
    }

    fn exact() -> WrongPast {
        WrongPast::default()
    }

    // ------------------------------------------------------------------
    // Group A: equality with `apply` on valid sequences
    // ------------------------------------------------------------------

    type Maker = (&'static str, fn() -> EgWalkerText);

    fn text_makers() -> [Maker; 3] {
        [
            ("new", EgWalkerText::new),
            ("cap3", || EgWalkerText::with_node_capacity(true, 3)),
            ("plain", EgWalkerText::without_optimizations),
        ]
    }

    fn text_histories(seed: u64) -> Vec<Vec<TextEvent>> {
        let shape = |seed: u64| TextHistoryConfig {
            replicas: 2 + (seed % 3) as usize,
            steps: 20 + (seed % 25) as usize,
            ..TextHistoryConfig::default()
        };
        let undo = TextUndoConfig {
            text: shape(seed),
            ..TextUndoConfig::default()
        };
        vec![
            text_history(&mut Rng::new(0x2c0a_0000 + seed), &shape(seed)),
            text_undo_history(&mut Rng::new(0x2c0b_0000 + seed), &undo),
        ]
    }

    fn tree_histories(seed: u64) -> Vec<Vec<TreeEvent>> {
        let shape = TreeHistoryConfig::default();
        let undo = TreeUndoConfig::default();
        vec![
            tree_history(&mut Rng::new(0x2c1a_0000 + seed), &shape),
            tree_undo_history(&mut Rng::new(0x2c1b_0000 + seed), &undo),
        ]
    }

    fn ordered<E: Clone + deve_crdt::Event>(events: &[E], rng: &mut Rng) -> Vec<E> {
        random_delivery_order(events, rng)
            .into_iter()
            .map(|i| events[i].clone())
            .collect()
    }

    /// `apply` over `events` and the entry over the accepted ones, compared
    /// after each step. From `switch` on, the entry's replica continues by
    /// `apply` ("a trusted prefix, then `apply`"). Returns both replicas.
    fn text_run(
        events: &[TextEvent],
        make: fn() -> EgWalkerText,
        switch: usize,
        ctx: &str,
    ) -> (EgWalkerText, EgWalkerText) {
        let (mut a, mut b) = (make(), make());
        let mut past = RefPast::default();
        let mut accepted = 0;
        for (k, e) in events.iter().enumerate() {
            let want = a.apply(e);
            if accepted < switch {
                if want.is_ok() {
                    past.add_text(e);
                    b.apply_admitted(e, &mut past).unwrap_or_else(|err| {
                        panic!("entry refused an accepted event: {err}: {ctx}")
                    });
                    accepted += 1;
                    assert_eq!(counters_t(&b).judgments, 0, "judgments: {ctx}");
                    assert_eq!(counters_t(&b).past_walk_steps.total(), 0, "walks: {ctx}");
                }
            } else {
                assert_eq!(b.apply(e), want, "continuation answer at {k}: {ctx}");
            }
            same_text(&a, &b, &format!("{ctx}, step {k}"));
        }
        (a, b)
    }

    fn tree_run(events: &[TreeEvent], switch: usize, ctx: &str) -> (MoveTree, MoveTree) {
        let (mut a, mut b) = (MoveTree::default(), MoveTree::default());
        let mut past = RefPast::default();
        let mut accepted = 0;
        for (k, e) in events.iter().enumerate() {
            let want = a.apply(e);
            if accepted < switch {
                if want.is_ok() {
                    past.add_tree(e);
                    b.apply_admitted(e, &mut past).unwrap_or_else(|err| {
                        panic!("entry refused an accepted event: {err}: {ctx}")
                    });
                    accepted += 1;
                    assert_eq!(counters_m(&b).judgments, 0, "judgments: {ctx}");
                    assert_eq!(counters_m(&b).past_walk_steps.total(), 0, "walks: {ctx}");
                }
            } else {
                assert_eq!(b.apply(e), want, "continuation answer at {k}: {ctx}");
            }
            same_tree(&a, &b, &format!("{ctx}, step {k}"));
        }
        (a, b)
    }

    /// Group A, text: random histories in random causal orders, after each
    /// step (so every prefix), with every replica configuration.
    #[test]
    fn trusted_text_equals_apply_on_random_histories() {
        for seed in 0..40 {
            let mut rng = Rng::new(0x2c00 + seed);
            for (h, events) in text_histories(seed).iter().enumerate() {
                let order = ordered(events, &mut rng);
                for (name, make) in text_makers() {
                    text_run(
                        &order,
                        make,
                        usize::MAX,
                        &format!("seed {seed}, history {h}, {name}"),
                    );
                }
            }
        }
    }

    /// Group A, text: a trusted prefix, then `apply`.
    #[test]
    fn trusted_text_prefix_then_apply() {
        for seed in 0..20 {
            let mut rng = Rng::new(0x2c10 + seed);
            for (h, events) in text_histories(seed).iter().enumerate() {
                let order = ordered(events, &mut rng);
                for switch in [0, order.len() / 3, order.len() / 2, order.len() - 1] {
                    text_run(
                        &order,
                        EgWalkerText::new,
                        switch,
                        &format!("seed {seed}, h {h}, k {switch}"),
                    );
                }
            }
        }
    }

    /// Group A, tree: random histories, after each step.
    #[test]
    fn trusted_tree_equals_apply_on_random_histories() {
        for seed in 0..40 {
            let mut rng = Rng::new(0x2c20 + seed);
            for (h, events) in tree_histories(seed).iter().enumerate() {
                let order = ordered(events, &mut rng);
                tree_run(&order, usize::MAX, &format!("seed {seed}, history {h}"));
                let k = order.len() / 2;
                tree_run(&order, k, &format!("seed {seed}, history {h}, switch {k}"));
            }
        }
    }

    /// Events `apply` must reject on any replica holding `applied`: one of
    /// each `ReplayError` class (group A's continuation and filtered
    /// histories; group C's generator of invalid events).
    fn invalid_text(applied: &[TextEvent], rng: &mut Rng, next_id: &mut u64) -> TextEvent {
        *next_id += 1;
        let id = *next_id;
        let is_control =
            |e: &&TextEvent| matches!(e.op, TextOp::Undo { .. } | TextOp::Revert { .. });
        let primary = applied.iter().find(|e| !is_control(e)).map(|e| e.id);
        let control: Vec<OpId> = applied.iter().filter(is_control).map(|e| e.id).collect();
        // Built on the last applied event, so only the named defect is wrong;
        // the missing-parent case and the out-of-past case keep their own.
        let (mut e, on_last) = match rng.below(13) {
            0 if !applied.is_empty() => {
                return applied[rng.below(applied.len() as u64) as usize].clone();
            }
            1 => (insert(id, A, 1, &[999_999], 0, "q"), false),
            2 => (insert(id, A, 1, &[], 1_000_000, "q"), true),
            3 => (insert(id, A, 1, &[], 0, ""), true),
            4 => (delete(id, A, 1, &[], 0, 0), true),
            5 => (delete(id, A, 1, &[], 0, 1_000_000), true),
            6 => (undo(id, H, 90, &[], C, 777), true),
            7 => (revert(id, H, 91, &[], &[]), true),
            8 => (revert(id, H, 91, &[], &[999_998]), true),
            9 if primary.is_some() => {
                let mut e = revert(id, H, 91, &[], &[]);
                e.op = TextOp::Revert {
                    targets: primary.into_iter().collect(),
                };
                (e, true)
            }
            10 if control.len() >= 2 => {
                let mut e = revert(id, H, 91, &[], &[]);
                // Descending, or repeated if equal: the codec would refuse
                // it at parse; the kernel checks too.
                let (lo, hi) = (control[0].min(control[1]), control[0].max(control[1]));
                e.op = TextOp::Revert {
                    targets: vec![hi, lo],
                };
                (e, true)
            }
            11 if !control.is_empty() => {
                // A control op outside the event's past: no parents at all.
                let mut e = revert(id, H, 91, &[], &[]);
                e.op = TextOp::Revert {
                    targets: vec![control[0]],
                };
                (e, false)
            }
            12 if !control.is_empty() => {
                // A repeated target.
                let mut e = revert(id, H, 91, &[], &[]);
                e.op = TextOp::Revert {
                    targets: vec![control[0], control[0]],
                };
                (e, true)
            }
            _ => (revert(id, H, 91, &[], &[]), true),
        };
        if on_last && let Some(l) = applied.last() {
            e.text_parents = [l.id].into_iter().collect();
        }
        e
    }

    /// Group A: continuation through `apply` and `apply_reporting`, valid
    /// and invalid, from the entry's replica and `apply`'s.
    #[test]
    fn trusted_text_continuation_through_apply() {
        for seed in 0..20 {
            let mut rng = Rng::new(0x2c30 + seed);
            let events = &text_histories(seed)[1];
            let order = ordered(events, &mut rng);
            let cut = order.len() * 2 / 3;
            let (mut a, mut b) = text_run(&order[..cut], EgWalkerText::new, usize::MAX, "prefix");
            let mut next_id = 10_000_000;
            for (k, e) in order[cut..].iter().enumerate() {
                let bad = invalid_text(&order[..cut + k], &mut rng, &mut next_id);
                for ev in [&bad, e] {
                    let (mut ca, mut cb) = (Vec::new(), Vec::new());
                    let (ra, rb) = if k % 2 == 0 {
                        (a.apply(ev), b.apply(ev))
                    } else {
                        (
                            a.apply_reporting(ev, &mut ca),
                            b.apply_reporting(ev, &mut cb),
                        )
                    };
                    assert_eq!(ra, rb, "seed {seed}, step {k}");
                    assert_eq!(ca, cb, "reported changes, seed {seed}, step {k}");
                    same_text(&a, &b, &format!("seed {seed}, continuation {k}"));
                }
            }
        }
    }

    /// Group A: filtered histories. `apply` takes valid and invalid events
    /// in order and keeps the accepted ones; the entry replays those.
    #[test]
    fn trusted_text_filtered_histories() {
        let mut rejected = 0;
        for seed in 0..20 {
            let mut rng = Rng::new(0x2c40 + seed);
            let events = &text_histories(seed)[1];
            let order = ordered(events, &mut rng);
            let mut mixed = Vec::new();
            let mut next_id = 20_000_000;
            for (k, e) in order.iter().enumerate() {
                if rng.below(3) == 0 {
                    mixed.push(invalid_text(&order[..k], &mut rng, &mut next_id));
                }
                mixed.push(e.clone());
            }
            let mut probe = EgWalkerText::new();
            rejected += mixed.iter().filter(|e| probe.apply(e).is_err()).count();
            text_run(
                &mixed,
                EgWalkerText::new,
                usize::MAX,
                &format!("seed {seed}"),
            );
        }
        assert!(rejected > 0, "the filter never rejected an event");
    }

    /// Group A: the walker's paths, forced. Each fixed history makes
    /// `apply` take one path at its last event (checked by `stats()`), and
    /// the entry takes the same path at the same step (`same_text` compares
    /// `stats()` after each step).
    #[test]
    fn trusted_text_walker_paths_forced() {
        // Fast path: a chain.
        let fast = vec![insert(1, A, 1, &[], 0, "ab"), insert(2, A, 2, &[1], 2, "c")];
        // Kept walker: two concurrent inserts, then one more on a branch.
        let kept = vec![
            insert(1, A, 1, &[], 0, "ab"),
            insert(2, A, 2, &[1], 0, "x"),
            insert(3, B, 3, &[1], 1, "y"),
            insert(4, B, 4, &[3], 0, "z"),
        ];
        // Rebuild: a chain clears the walker, then an event on an old version.
        let rebuild = vec![
            insert(1, A, 1, &[], 0, "ab"),
            insert(2, A, 2, &[1], 0, "x"),
            insert(3, A, 3, &[2], 0, "y"),
            insert(4, B, 4, &[1], 1, "z"),
        ];
        // Retained walker: a control op at a single head, then another.
        let retained = vec![
            insert(1, A, 1, &[], 0, "ab"),
            undo(2, H, 90, &[1], A, 1),
            revert(3, H, 91, &[2], &[2]),
        ];
        let check = |name: &str,
                     events: &[TextEvent],
                     path: fn(
            &deve_crdt::text::EgWalkerStats,
            &deve_crdt::text::EgWalkerStats,
        ) -> bool| {
            let (a, _) = text_run(events, EgWalkerText::new, usize::MAX, name);
            let mut before = EgWalkerText::new();
            for e in &events[..events.len() - 1] {
                before.apply(e).unwrap();
            }
            assert!(
                path(&before.stats(), &a.stats()),
                "{name}: path not taken: {:?} -> {:?}",
                before.stats(),
                a.stats()
            );
        };
        check("fast", &fast, |s, t| t.fast_path == s.fast_path + 1);
        check("kept", &kept, |s, t| {
            t.walked == s.walked + 1 && t.rebuilds == s.rebuilds
        });
        check("rebuild", &rebuild, |s, t| t.rebuilds == s.rebuilds + 1);
        check("retained", &retained, |s, t| {
            t.walked == s.walked + 1 && t.rebuilds == s.rebuilds
        });
    }

    /// Group A: a move that would close a cycle is `Skipped` in both, and
    /// later undo and redo of it match.
    #[test]
    fn trusted_tree_cycles() {
        let n = node;
        let events = vec![
            create(1, A, 1, &[], ROOT, "a"),
            create(2, A, 2, &[1], ROOT, "b"),
            // Concurrent: a under b, b under a; the later timestamp is skipped.
            mv(3, A, 3, &[2], n(1), n(2), "a"),
            mv(4, B, 4, &[2], n(2), n(1), "b"),
            tree_undo(5, H, 90, &[3, 4], A, 3),
            tree_revert(6, H, 91, &[5], &[5]),
            tree_undo(7, H, 92, &[6], B, 4),
        ];
        tree_run(&events, usize::MAX, "cycle");
    }

    /// Group A: bounded histories in every causal order: the fixtures of
    /// the papers and of the undo spec, every delivery order up to a limit.
    #[test]
    fn trusted_fixtures_in_every_order() {
        use super::common::order::delivery_orders;
        for f in super::common::undo_fixtures::text_undo_fixtures() {
            for order in delivery_orders(&f.events, 200) {
                let events: Vec<TextEvent> = order.iter().map(|&i| f.events[i].clone()).collect();
                for (name, make) in text_makers() {
                    text_run(&events, make, usize::MAX, &format!("{} {name}", f.name));
                }
            }
        }
        for f in super::common::text_fixtures::text_fixtures() {
            for order in delivery_orders(&f.events, 200) {
                let events: Vec<TextEvent> = order.iter().map(|&i| f.events[i].clone()).collect();
                text_run(&events, EgWalkerText::new, usize::MAX, f.name);
            }
        }
        for f in super::common::tree_undo_fixtures::tree_undo_fixtures() {
            for order in delivery_orders(&f.events, 200) {
                let events: Vec<TreeEvent> = order.iter().map(|&i| f.events[i].clone()).collect();
                tree_run(&events, usize::MAX, &f.name);
            }
        }
        for f in super::common::tree_fixtures::tree_fixtures() {
            for order in delivery_orders(&f.events, 200) {
                let events: Vec<TreeEvent> = order.iter().map(|&i| f.events[i].clone()).collect();
                tree_run(&events, usize::MAX, f.name);
            }
        }
    }

    // ------------------------------------------------------------------
    // Group B: the proof's observables
    // ------------------------------------------------------------------

    /// `apply` and the entry over `events`; returns the increase of each
    /// replica's counters over the last event, and the questions the
    /// entry asked over it.
    fn text_last_increase(
        events: &[TextEvent],
    ) -> (ReplayCounters, ReplayCounters, Vec<(OpId, OpId)>) {
        let (mut a, mut b) = (EgWalkerText::new(), EgWalkerText::new());
        let mut past = RefPast::default();
        let (last, init) = events.split_last().unwrap();
        for e in init {
            a.apply(e).unwrap();
            past.add_text(e);
            b.apply_admitted(e, &mut past).unwrap();
        }
        let (a0, b0) = (counters_t(&a), counters_t(&b));
        past.add_text(last);
        past.asked.clear();
        a.apply(last).unwrap();
        b.apply_admitted(last, &mut past).unwrap();
        same_text(&a, &b, "last increase");
        (
            diff(a0, counters_t(&a)),
            diff(b0, counters_t(&b)),
            past.asked,
        )
    }

    fn tree_last_increase(
        events: &[TreeEvent],
    ) -> (ReplayCounters, ReplayCounters, Vec<(OpId, OpId)>) {
        let (mut a, mut b) = (MoveTree::default(), MoveTree::default());
        let mut past = RefPast::default();
        let (last, init) = events.split_last().unwrap();
        for e in init {
            a.apply(e).unwrap();
            past.add_tree(e);
            b.apply_admitted(e, &mut past).unwrap();
        }
        let (a0, b0) = (counters_m(&a), counters_m(&b));
        past.add_tree(last);
        past.asked.clear();
        a.apply(last).unwrap();
        b.apply_admitted(last, &mut past).unwrap();
        same_tree(&a, &b, "last increase");
        (
            diff(a0, counters_m(&a)),
            diff(b0, counters_m(&b)),
            past.asked,
        )
    }

    fn diff(x: ReplayCounters, y: ReplayCounters) -> ReplayCounters {
        let (s, t) = (y.past_walk_steps, x.past_walk_steps);
        ReplayCounters {
            judgments: y.judgments - x.judgments,
            past_questions: y.past_questions - x.past_questions,
            past_walk_steps: PastWalkSteps {
                cover: s.cover - t.cover,
                revert: s.revert - t.revert,
                v4: s.v4 - t.v4,
                oracle: s.oracle - t.oracle,
            },
        }
    }

    fn entry_is_zero(d: &ReplayCounters, asked: &[(OpId, OpId)]) {
        assert_eq!(d.judgments, 0);
        assert_eq!(d.past_walk_steps.total(), 0);
        assert_eq!(
            d.past_questions,
            asked.len() as u64,
            "past_questions counts the questions"
        );
    }

    /// Group B, text cover: a cover walk that visits an op. `I` (A/1) at
    /// index 0; `X` after it; `Y` concurrent with `X`, so the prefix of
    /// length 2 is not critical; `I2` (A/1) after `X`; `U` undoes A/1 with
    /// parents `{I2}`. `k*` = 1: `I` is below it, `I2` above.
    #[test]
    fn trusted_counts_text_cover() {
        let events = vec![
            insert(1, A, 1, &[], 0, "a"),
            insert(2, B, 2, &[1], 1, "x"),
            insert(3, C, 3, &[1], 0, "y"),
            insert(4, A, 1, &[2], 0, "b"),
            undo(5, H, 90, &[4], A, 1),
        ];
        let (a, b, asked) = text_last_increase(&events);
        assert!(
            a.past_walk_steps.cover > 0,
            "apply's cover walk visits: {a:?}"
        );
        assert!(a.judgments > 0);
        entry_is_zero(&b, &asked);
        assert_eq!(asked, vec![(op(5), op(4))], "only the candidate above k*");
    }

    /// Group B, text `Revert`, the `k*` boundary. With `X` concurrent with
    /// `U`, the prefix `{I, U}` is not critical, so `k*` = 1 = `U`'s index:
    /// the entry asks about `U` once. Without `X`, `k*` = 2 and `U` (index
    /// 1 = `k* − 1`) is not asked about.
    #[test]
    fn trusted_counts_text_revert_k_star_boundary() {
        let at = vec![
            insert(1, A, 1, &[], 0, "a"),
            undo(2, H, 90, &[1], A, 1),
            insert(3, B, 3, &[1], 0, "x"),
            revert(4, H, 91, &[2], &[2]),
        ];
        let (a, b, asked) = text_last_increase(&at);
        entry_is_zero(&b, &asked);
        assert_eq!(asked, vec![(op(4), op(2))], "target exactly at k*");
        assert!(
            a.past_walk_steps.revert > 0,
            "apply walks for a target at k*: {a:?}"
        );

        let below = vec![
            insert(1, A, 1, &[], 0, "a"),
            undo(2, H, 90, &[1], A, 1),
            revert(4, H, 91, &[2], &[2]),
        ];
        let (a, b, asked) = text_last_increase(&below);
        entry_is_zero(&b, &asked);
        assert!(asked.is_empty(), "target at k* - 1: {asked:?}");
        assert_eq!(
            a.past_walk_steps.revert, 0,
            "below k*, apply's membership source adds nothing"
        );
    }

    /// Group B, tree: the cover, a `Revert`'s targets and V4, each its own
    /// source.
    #[test]
    fn trusted_counts_tree_sources() {
        let n = node;
        let cover = vec![
            create(1, A, 1, &[], ROOT, "a"),
            tree_undo(2, H, 90, &[1], A, 1),
        ];
        let (a, b, asked) = tree_last_increase(&cover);
        assert!(a.past_walk_steps.cover > 0, "{a:?}");
        entry_is_zero(&b, &asked);
        assert_eq!(asked, vec![(op(2), op(1))]);

        let rev = vec![
            create(1, A, 1, &[], ROOT, "a"),
            tree_undo(2, H, 90, &[1], A, 1),
            tree_revert(3, H, 91, &[2], &[2]),
        ];
        let (a, b, asked) = tree_last_increase(&rev);
        assert!(a.past_walk_steps.revert > 0, "{a:?}");
        entry_is_zero(&b, &asked);
        assert_eq!(asked, vec![(op(3), op(2))]);

        let v4 = vec![
            create(1, A, 1, &[], ROOT, "a"),
            mv(2, A, 2, &[1], n(1), ROOT, "b"),
        ];
        let (a, b, asked) = tree_last_increase(&v4);
        assert!(a.past_walk_steps.v4 > 0, "{a:?}");
        entry_is_zero(&b, &asked);
        assert!(asked.is_empty());
    }

    /// Group B over group A's histories: the entry's judgments and walks
    /// stay 0 (in `text_run` and `tree_run`), and every question it asks is
    /// about a candidate of the event's intent or a listed target.
    #[test]
    fn trusted_questions_are_candidates_or_targets() {
        for seed in 0..10 {
            let events = &text_histories(seed)[1];
            let mut r = EgWalkerText::new();
            let mut past = RefPast::default();
            for e in events {
                past.add_text(e);
                past.asked.clear();
                let before = counters_t(&r).past_questions;
                r.apply_admitted(e, &mut past).unwrap();
                assert_eq!(
                    counters_t(&r).past_questions - before,
                    past.asked.len() as u64
                );
                for &(ev, cand) in &past.asked {
                    assert_eq!(ev, e.id);
                    let candidate = events.iter().find(|x| x.id == cand).unwrap();
                    match &e.op {
                        TextOp::Undo { target } => {
                            assert!(
                                candidate.author == target.author
                                    && candidate.intent == target.intent
                            );
                        }
                        TextOp::Revert { targets } => assert!(targets.contains(&cand)),
                        _ => panic!("a primary op asked a question"),
                    }
                }
            }
            let tevents = &tree_histories(seed)[1];
            let mut t = MoveTree::default();
            let mut past = RefPast::default();
            for e in tevents {
                past.add_tree(e);
                past.asked.clear();
                t.apply_admitted(e, &mut past).unwrap();
                let want = match &e.op {
                    TreeOp::Undo { target } => tevents
                        .iter()
                        .take_while(|x| x.id != e.id)
                        .filter(|x| {
                            matches!(x.op, TreeOp::Move(_))
                                && x.author == target.author
                                && x.intent == target.intent
                        })
                        .count(),
                    TreeOp::Revert { targets } => targets.len(),
                    TreeOp::Move(_) => 0,
                };
                assert_eq!(past.asked.len(), want, "tree questions for {:?}", e.id);
            }
        }
    }

    // ------------------------------------------------------------------
    // Group C: invalid input, in debug and release builds
    // ------------------------------------------------------------------

    // The named regressions, one per blocker of the spec reviews.

    #[test]
    fn trusted_text_revert_outside_past() {
        let events = vec![
            insert(1, A, 1, &[], 0, "x"),
            undo(2, H, 90, &[1], A, 1),
            revert(3, H, 91, &[], &[2]),
        ];
        let r = within(20, move || text_entry_last(&events, &mut exact()));
        assert_eq!(reason(r), "text revert: target outside past");
    }

    #[test]
    fn trusted_tree_revert_later_lamport() {
        let events = vec![
            create(1, A, 1, &[], ROOT, "m"),
            tree_undo(2, H, 90, &[1], A, 1),
            tree_revert(3, H, 91, &[], &[2]),
        ];
        let e = events.clone();
        let mut wrong = exact();
        wrong.set(op(3), op(2), true);
        let r = within(20, move || tree_entry_last(&e, &mut wrong));
        assert_eq!(reason(r), "tree revert: target Lamport order");
        // With the exact past, the membership question refuses it first.
        let r = within(20, move || tree_entry_last(&events, &mut exact()));
        assert_eq!(reason(r), "tree revert: target outside past");
    }

    #[test]
    fn trusted_tree_undo_empty_cover() {
        let events = vec![tree_undo(1, H, 90, &[], A, 1)];
        let r = within(20, move || tree_entry_last(&events, &mut exact()));
        assert_eq!(reason(r), "tree cover: empty cover");
    }

    #[test]
    fn trusted_tree_revert_no_target() {
        let events = vec![tree_revert(1, H, 91, &[], &[])];
        let r = within(20, move || tree_entry_last(&events, &mut exact()));
        assert_eq!(reason(r), "tree revert: empty targets");
    }

    #[test]
    fn trusted_tree_revert_cross_branch() {
        let events = vec![
            create(1, A, 1, &[], ROOT, "m"),
            tree_undo(2, H, 90, &[1], A, 1),
            create(3, B, 2, &[], ROOT, "a"),
            create(4, B, 3, &[3], ROOT, "b"),
            tree_revert(5, H, 91, &[4], &[2]),
        ];
        let r = within(20, move || tree_entry_last(&events, &mut exact()));
        assert_eq!(reason(r), "tree revert: target outside past");
    }

    #[test]
    fn trusted_text_count_targets_underflow() {
        let events = vec![
            insert(1, A, 1, &[], 0, "x"),
            delete(2, B, 2, &[1], 0, 1),
            undo(3, H, 90, &[1], B, 2),
        ];
        let mut wrong = exact();
        wrong.set(op(3), op(2), true);
        let r = within(20, move || text_entry_last(&events, &mut wrong));
        assert_eq!(reason(r), "walker count targets: delete count underflow");
    }

    #[test]
    fn trusted_text_shift_after_incorrect_cover() {
        let first = vec![
            insert(1, A, 1, &[], 0, "x"),
            delete(2, B, 2, &[1], 0, 1),
            delete(3, C, 3, &[1], 0, 1),
            undo(4, H, 90, &[2], C, 3),
        ];
        let second = revert(5, H, 91, &[3, 4], &[4]);
        let r = within(20, move || {
            let mut wrong = exact();
            wrong.set(op(4), op(3), true);
            let mut r = EgWalkerText::new();
            for e in &first {
                wrong.exact.add_text(e);
                r.apply_admitted(e, &mut wrong)
                    .expect("the incorrect cover loads Ok");
            }
            wrong.exact.add_text(&second);
            r.apply_admitted(&second, &mut wrong)
        });
        assert_eq!(reason(r), "walker shift: moving primary is undone");
    }

    // Each point of use an incorrect membership answer reaches.

    #[test]
    fn trusted_point_prepare_flips_insert_absent() {
        let events = vec![insert(1, A, 1, &[], 0, "x"), undo(2, H, 90, &[], A, 1)];
        let mut wrong = exact();
        wrong.set(op(2), op(1), true);
        let r = within(20, move || text_entry_last(&events, &mut wrong));
        assert_eq!(reason(r), "walker prepare flips: insert absent");
    }

    #[test]
    fn trusted_point_contribute_underflow() {
        let events = vec![
            insert(1, A, 1, &[], 0, "x"),
            undo(2, H, 90, &[1], A, 1),
            revert(3, H, 91, &[1], &[2]),
        ];
        let mut wrong = exact();
        wrong.set(op(3), op(2), true);
        let r = within(20, move || text_entry_last(&events, &mut wrong));
        assert_eq!(reason(r), "control contribute: count underflow");
    }

    #[test]
    fn trusted_point_count_targets_insert_absent() {
        // `D`'s target is not in the prepare version: `U`'s parents are
        // empty and the answer puts `D` in its past.
        let events = vec![
            insert(1, A, 1, &[], 0, "x"),
            delete(2, B, 2, &[1], 0, 1),
            undo(3, H, 90, &[], B, 2),
        ];
        let mut wrong = exact();
        wrong.set(op(3), op(2), true);
        let r = within(20, move || text_entry_last(&events, &mut wrong));
        let got = reason(r);
        assert!(
            [
                "walker count targets: insert absent",
                "walker prepare flips: insert absent"
            ]
            .contains(&got),
            "{got}"
        );
    }

    // The range step's end, on the three primary paths.

    fn range_case(prefix: Vec<TextEvent>, bad: TextEvent, path: &'static str) -> &'static str {
        within(20, move || {
            let mut r = EgWalkerText::new();
            let mut past = RefPast::default();
            for e in &prefix {
                past.add_text(e);
                r.apply_admitted(e, &mut past).unwrap();
            }
            // The probe of the branch taken: the walker kept or not.
            match path {
                "fast" => assert!(r.internal_records().is_none()),
                "kept" => assert!(r.internal_records().is_some()),
                _ => assert!(r.internal_records().is_none()),
            }
            past.add_text(&bad);
            reason(r.apply_admitted(&bad, &mut past))
        })
    }

    #[test]
    fn trusted_range_fast_path() {
        let p = || vec![insert(1, A, 1, &[], 0, "ab")];
        assert_eq!(
            range_case(p(), delete(2, A, 2, &[1], 1, 2), "fast"),
            "fast delete: end with characters left"
        );
        assert_eq!(
            range_case(p(), insert(2, A, 2, &[1], 3, "q"), "fast"),
            "fast insert: locate past end"
        );
        assert_eq!(
            range_case(p(), delete(2, A, 2, &[1], 3, 1), "fast"),
            "fast delete: locate past end"
        );
        let mut ok = EgWalkerText::new();
        let mut past = RefPast::default();
        for e in [insert(1, A, 1, &[], 0, "ab"), insert(2, A, 2, &[1], 2, "q")] {
            past.add_text(&e);
            ok.apply_admitted(&e, &mut past)
                .expect("insert at End is legal");
        }
    }

    #[test]
    fn trusted_range_kept_walker() {
        let p = || {
            vec![
                insert(1, A, 1, &[], 0, "ab"),
                insert(2, A, 2, &[1], 0, "x"),
                insert(3, B, 3, &[1], 1, "y"),
            ]
        };
        assert_eq!(
            range_case(p(), delete(4, B, 4, &[1], 1, 2), "kept"),
            "kept delete: end with characters left"
        );
        assert_eq!(
            range_case(p(), delete(4, B, 4, &[1], 3, 1), "kept"),
            "kept delete: locate past end"
        );
        assert_eq!(
            range_case(p(), insert(4, B, 4, &[1], 3, "q"), "kept"),
            "kept insert: locate past end"
        );
    }

    #[test]
    fn trusted_range_rebuild() {
        let p = || {
            vec![
                insert(1, A, 1, &[], 0, "ab"),
                insert(2, A, 2, &[1], 0, "x"),
                insert(3, A, 3, &[2], 0, "y"),
            ]
        };
        assert_eq!(
            range_case(p(), delete(4, B, 4, &[1], 1, 2), "rebuild"),
            "rebuilt delete: end with characters left"
        );
        assert_eq!(
            range_case(p(), delete(4, B, 4, &[1], 3, 1), "rebuild"),
            "rebuilt delete: locate past end"
        );
        assert_eq!(
            range_case(p(), insert(4, B, 4, &[1], 3, "q"), "rebuild"),
            "rebuilt insert: locate past end"
        );
    }

    /// The retained walker's legal `End`: a single-head insert, undo and
    /// revert re-show the characters at the document's end.
    #[test]
    fn trusted_retained_reinsert_at_end() {
        let events = vec![
            insert(1, A, 1, &[], 0, "ab"),
            undo(2, H, 90, &[1], A, 1),
            revert(3, H, 91, &[2], &[2]),
        ];
        text_run(&events, EgWalkerText::new, usize::MAX, "retained End");
    }

    // Each materialization and structural row of the tables.

    #[test]
    fn trusted_rows_text() {
        let i = || insert(1, A, 1, &[], 0, "ab");
        let cases: Vec<(Vec<TextEvent>, &str)> = vec![
            (vec![i(), i()], "store register: duplicate event"),
            (
                vec![insert(2, A, 1, &[9], 0, "a")],
                "text parents: missing parent",
            ),
            (vec![insert(2, A, 1, &[], 0, "")], "text insert: empty text"),
            (
                vec![i(), delete(2, A, 2, &[1], 0, 0)],
                "text delete: empty length",
            ),
            (vec![undo(2, H, 90, &[], A, 1)], "text cover: empty cover"),
            (
                vec![revert(2, H, 91, &[], &[])],
                "text revert: empty targets",
            ),
            (
                vec![
                    i(),
                    undo(2, H, 90, &[1], A, 1),
                    undo(3, H, 92, &[2], A, 1),
                    revert(4, H, 91, &[3], &[3, 2]),
                ],
                "text revert: target order",
            ),
            (
                vec![i(), revert(2, H, 91, &[1], &[7])],
                "text revert: target control lookup",
            ),
            (
                vec![i(), revert(2, H, 91, &[1], &[1])],
                "text revert: target control lookup",
            ),
        ];
        for (events, want) in cases {
            let r = within(20, move || text_entry_last(&events, &mut exact()));
            assert_eq!(reason(r), want);
        }
    }

    #[test]
    fn trusted_rows_text_capacity() {
        let r = within(20, || {
            let mut r = EgWalkerText::new();
            r.set_capacity_limit(3);
            let mut past = RefPast::default();
            let e = insert(1, A, 1, &[], 0, "abcd");
            past.add_text(&e);
            r.apply_admitted(&e, &mut past)
        });
        assert_eq!(reason(r), "text numbering: store capacity");
    }

    #[test]
    fn trusted_rows_tree() {
        let n = node;
        let m = || create(1, A, 1, &[], ROOT, "a");
        let cases: Vec<(Vec<TreeEvent>, &str)> = vec![
            (vec![m(), m()], "tree register: duplicate event"),
            (
                vec![create(2, A, 1, &[9], ROOT, "a")],
                "tree parents: missing parent",
            ),
            (
                vec![mv(2, A, 2, &[], NodeId::TRASH, ROOT, "t")],
                "tree move: reserved child",
            ),
            (
                vec![mv(2, A, 2, &[], n(7), ROOT, "a")],
                "tree move: child creator",
            ),
            (
                vec![create(2, A, 2, &[], n(7), "a")],
                "tree move: parent creator",
            ),
            // A move at Lamport 1 of a node created at Lamport 1.
            (
                vec![m(), mv(2, B, 2, &[], n(1), ROOT, "b")],
                "tree move: child creator",
            ),
            (
                vec![
                    m(),
                    tree_undo(2, H, 90, &[1], A, 1),
                    tree_undo(3, H, 92, &[2], A, 1),
                    tree_revert(4, H, 91, &[3], &[3, 2]),
                ],
                "tree revert: target order",
            ),
            (
                vec![
                    m(),
                    tree_undo(2, H, 90, &[1], A, 1),
                    tree_revert(3, H, 91, &[2], &[2, 2]),
                ],
                "tree revert: target order",
            ),
            (
                vec![m(), tree_revert(2, H, 91, &[1], &[1])],
                "tree revert: target control lookup",
            ),
            (
                vec![m(), tree_revert(2, H, 91, &[1], &[8])],
                "tree revert: target control lookup",
            ),
        ];
        for (events, want) in cases {
            let r = within(20, move || tree_entry_last(&events, &mut exact()));
            assert_eq!(reason(r), want);
        }
        // A cover with a later Lamport number, under an incorrect answer.
        let events = vec![
            create(1, A, 1, &[], ROOT, "a"),
            mv(2, A, 1, &[1], n(1), ROOT, "b"),
            tree_undo(3, H, 90, &[1], A, 1),
        ];
        let mut wrong = exact();
        wrong.set(op(3), op(2), true);
        let r = within(20, move || tree_entry_last(&events, &mut wrong));
        assert_eq!(reason(r), "tree cover: move Lamport order");
    }

    /// The one dropped judgment left, V4's past: `apply` rejects a move of
    /// a node created on a concurrent branch at a smaller Lamport number;
    /// the entry accepts it, and the replica stays structurally sound.
    #[test]
    fn trusted_dropped_v4_past() {
        let n = node;
        let events = vec![
            create(1, A, 1, &[], ROOT, "a"),
            create(2, B, 2, &[], ROOT, "b"),
            mv(3, B, 3, &[2], n(1), n(2), "c"),
        ];
        let mut a = MoveTree::default();
        a.apply(&events[0]).unwrap();
        a.apply(&events[1]).unwrap();
        assert!(matches!(
            a.apply(&events[2]),
            Err(ReplayError::UnknownNode { .. })
        ));
        let mut t = within(20, move || {
            let mut t = MoveTree::default();
            tree_entry_last_into(&events, &mut t).unwrap();
            t
        });
        let _ = (t.nodes(), t.undone(), t.control());
        t.apply(&tree_undo(4, H, 90, &[3], B, 3)).unwrap();
        t.apply(&create(5, A, 4, &[1, 4], n(1), "d")).unwrap();
        let _ = (t.nodes(), t.undone(), t.control());
    }

    fn tree_entry_last_into(events: &[TreeEvent], t: &mut MoveTree) -> Result<(), LogCorrupt> {
        let mut past = RefPast::default();
        for e in events {
            past.add_tree(e);
            t.apply_admitted(e, &mut past)?;
        }
        Ok(())
    }

    /// A membership source that flips the exact answer on a share of its
    /// questions: incorrect membership answers at random.
    struct FlipPast {
        exact: RefPast,
        rng: Rng,
        per_mille: u64,
        flipped: u64,
    }

    impl deve_crdt::ReplayPast for FlipPast {
        fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
            let right = self.exact.in_past(event, candidate);
            if self.rng.below(1000) < self.per_mille {
                self.flipped += 1;
                Ok(!right)
            } else {
                Ok(right)
            }
        }
    }

    #[derive(Default)]
    struct Tally {
        accepted_invalid: u64,
        refused: u64,
        flipped: u64,
        sound_checks: u64,
        reasons: std::collections::BTreeMap<&'static str, u64>,
    }

    impl Tally {
        fn add(&mut self, t: Tally) {
            self.accepted_invalid += t.accepted_invalid;
            self.refused += t.refused;
            self.flipped += t.flipped;
            self.sound_checks += t.sound_checks;
            for (r, n) in t.reasons {
                *self.reasons.entry(r).or_default() += n;
            }
        }
    }

    /// Arbitrary sequences of valid and invalid events through the entry,
    /// bounded in size and time. Each event is offered to a copy of the
    /// replica: on `Err` the copy is dropped (the caller discards it), on
    /// `Ok` it replaces the replica. Never a panic, in this call or a later
    /// one. With the exact past, the replica after its `Ok` steps keeps its
    /// invariants, and its reads and further `apply` calls do not panic.
    #[test]
    fn trusted_text_invalid_sequences() {
        let mut total = Tally::default();
        for seed in 0..60 {
            let t = within(60, move || {
                let mut tally = Tally::default();
                let mut rng = Rng::new(0x2c50 + seed);
                let events = text_histories(seed)[1].clone();
                let mut next_id = 30_000_000;
                let mut past = FlipPast {
                    exact: RefPast::default(),
                    rng: Rng::new(0x2c51 + seed),
                    per_mille: if seed % 2 == 1 { 200 } else { 0 },
                    flipped: 0,
                };
                let mut r = EgWalkerText::new();
                let mut oracle = EgWalkerText::new();
                for (k, e) in events.iter().enumerate() {
                    let mut offer = vec![e.clone()];
                    if rng.below(3) == 0 {
                        offer.insert(0, invalid_text(&events[..k], &mut rng, &mut next_id));
                    }
                    for e in offer {
                        let valid = oracle.clone().apply(&e).is_ok();
                        if valid {
                            oracle.apply(&e).unwrap();
                        }
                        past.exact.add_text(&e);
                        let mut copy = r.clone();
                        match copy.apply_admitted(&e, &mut past) {
                            Ok(()) => {
                                tally.accepted_invalid += u64::from(!valid);
                                // With the exact past, the text entry keeps
                                // no dropped judgment: below `k*` every op is
                                // in the past.
                                assert!(
                                    valid || past.per_mille != 0,
                                    "exact past accepted an invalid event: {e:?}"
                                );
                                r = copy;
                            }
                            Err(err) => {
                                assert!(
                                    !valid || past.per_mille != 0,
                                    "exact past refused a valid event: {err}"
                                );
                                tally.refused += 1;
                                *tally.reasons.entry(err.reason).or_default() += 1;
                            }
                        }
                    }
                }
                tally.flipped = past.flipped;
                if past.per_mille == 0 {
                    same_text(&oracle, &r, &format!("seed {seed}"));
                    let _ = (r.visible(), r.undone(), r.control(), r.stats());
                    r.check_invariants().unwrap();
                    let mut id = 40_000_000;
                    for _ in 0..5 {
                        let e = invalid_text(&events, &mut rng, &mut id);
                        let _ = r.clone().apply(&e);
                    }
                    tally.sound_checks += 1;
                }
                tally
            });
            total.add(t);
        }
        assert!(total.refused > 0 && total.flipped > 0 && total.sound_checks > 0);
        eprintln!(
            "text: refused {}, accepted invalid {}, flipped {}, sound checks {}, reasons {:#?}",
            total.refused, total.accepted_invalid, total.flipped, total.sound_checks, total.reasons
        );
    }

    /// The `k`-th event of `history` made invalid: a duplicate `OpId`;
    /// parents dropped or missing; a `Revert` of itself, of nothing, of a
    /// repeated or descending pair, or of an applied control op with no
    /// Lamport order below it; a move of an uncreated or reserved node, or
    /// of an applied node with no Lamport order below its creator; an
    /// `Undo` of an intent with no move. With the exact past the Lamport
    /// cases fail at the membership question first; with incorrect
    /// membership answers they reach the Lamport guards.
    fn invalid_tree(history: &[TreeEvent], k: usize, rng: &mut Rng) -> TreeEvent {
        let is_control =
            |e: &&TreeEvent| matches!(e.op, TreeOp::Undo { .. } | TreeOp::Revert { .. });
        let before: Vec<OpId> = history[..k]
            .iter()
            .filter(is_control)
            .map(|e| e.id)
            .collect();
        let applied_node = history[..k].iter().rev().find_map(|e| match &e.op {
            TreeOp::Move(m) if matches!(m.child, deve_model::NodeRef::New(_)) => {
                Some(NodeId(e.id.0))
            }
            _ => None,
        });
        let mut e = history[k].clone();
        let move_child = |e: &mut TreeEvent, n: NodeId| {
            if let TreeOp::Move(m) = &mut e.op {
                m.child = deve_model::NodeRef::Existing(n);
            }
        };
        match rng.below(12) {
            0 => e.parents = Default::default(),
            1 => {
                e.op = TreeOp::Revert {
                    targets: [e.id].into_iter().collect(),
                }
            }
            2 => {
                e.op = TreeOp::Revert {
                    targets: Default::default(),
                }
            }
            3 => move_child(&mut e, node(888_888)),
            4 => move_child(&mut e, NodeId::TRASH),
            5 if !before.is_empty() => {
                e.op = TreeOp::Revert {
                    targets: vec![before[0], before[0]].into_iter().collect(),
                }
            }
            6 if before.len() >= 2 => {
                let (lo, hi) = (before[0].min(before[1]), before[0].max(before[1]));
                e.op = TreeOp::Revert {
                    targets: vec![hi, lo].into_iter().collect(),
                }
            }
            // Root events have Lamport 1, so every applied control op or
            // creator is at or above it.
            7 if !before.is_empty() => {
                e.parents = Default::default();
                e.op = TreeOp::Revert {
                    targets: vec![*before.last().unwrap()],
                }
            }
            8 if applied_node.is_some() && matches!(e.op, TreeOp::Move(_)) => {
                e.parents = Default::default();
                move_child(&mut e, applied_node.unwrap())
            }
            9 if k > 0 => return history[rng.below(k as u64) as usize].clone(),
            10 => e.parents = [op(999_999)].into_iter().collect(),
            _ => {
                e.op = TreeOp::Undo {
                    target: super::common::undo_fixtures::key(C, 777),
                }
            }
        }
        e.id = op(50_000_000 + rng.below(1_000_000));
        e
    }

    #[test]
    fn trusted_tree_invalid_sequences() {
        let mut total = Tally::default();
        for seed in 0..60 {
            let t = within(60, move || {
                let mut tally = Tally::default();
                let mut rng = Rng::new(0x2c60 + seed);
                let events = tree_histories(seed)[1].clone();
                let mut past = FlipPast {
                    exact: RefPast::default(),
                    rng: Rng::new(0x2c61 + seed),
                    per_mille: if seed % 2 == 1 { 200 } else { 0 },
                    flipped: 0,
                };
                let mut t = MoveTree::default();
                let mut oracle = MoveTree::default();
                for (k, e) in events.iter().enumerate() {
                    let mut offer = vec![e.clone()];
                    if rng.below(3) == 0 {
                        offer.insert(0, invalid_tree(&events, k, &mut rng));
                    }
                    for e in offer {
                        let valid = oracle.clone().apply(&e).is_ok();
                        if valid {
                            oracle.apply(&e).unwrap();
                        }
                        past.exact.add_tree(&e);
                        let mut copy = t.clone();
                        match copy.apply_admitted(&e, &mut past) {
                            Ok(()) => {
                                tally.accepted_invalid += u64::from(!valid);
                                t = copy;
                            }
                            Err(err) => {
                                assert!(
                                    !valid || past.per_mille != 0,
                                    "exact past refused a valid event: {err}"
                                );
                                tally.refused += 1;
                                *tally.reasons.entry(err.reason).or_default() += 1;
                            }
                        }
                        let _ = (t.nodes(), t.undone(), t.control());
                    }
                }
                tally.flipped = past.flipped;
                if past.per_mille == 0 {
                    for k in 0..events.len().min(5) {
                        let _ = t.clone().apply(&invalid_tree(&events, k, &mut rng));
                    }
                    tally.sound_checks += 1;
                }
                tally
            });
            total.add(t);
        }
        assert!(total.refused > 0 && total.flipped > 0 && total.sound_checks > 0);
        eprintln!(
            "tree: refused {}, accepted invalid {}, flipped {}, sound checks {}, reasons {:#?}",
            total.refused, total.accepted_invalid, total.flipped, total.sound_checks, total.reasons
        );
    }
    /// The watchdog's own control: a case that never finishes fails
    /// within the deadline, by the watchdog's panic (spec, "Acceptance
    /// commands"). The stuck thread is never joined. Also run once alone,
    /// in its own process, under an outer `timeout`.
    #[test]
    #[should_panic(expected = "case did not finish within 2 s")]
    fn trusted_watchdog_control_never_finishes() {
        within(2, || {
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        });
    }
}
