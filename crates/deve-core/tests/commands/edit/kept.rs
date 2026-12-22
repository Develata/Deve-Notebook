//! A command keeps the current view it had to load, as a read would.
use super::*;
use deve_core::{Point, with_point_observer};
use std::{cell::RefCell, rc::Rc};

const UNBOUNDED: u64 = u64::MAX;

fn engine_at(db: &Db, budget: u64) -> Engine {
    let mut e = Engine::with_diff_limits(
        db.open(),
        db.0.path(),
        budget,
        Box::new(Signer("K")),
        Box::new(|| Some(1000)),
        DiffLimits::for_tests(100, 10000),
    )
    .unwrap();
    e.test_comparison(false, true);
    e
}

fn edit_on<'a>(base: &Frontier, n: u64, splices: &[(u32, u32, &'a str)]) -> RequestV1<'a> {
    request(Command::DocEdit {
        doc: doc(),
        base: CommandBase {
            base: base.clone(),
            ..super::base(n)
        },
        merge: false,
        input: list(splices),
    })
}

fn text_heads(e: &Engine) -> Frontier {
    e.test_reader()
        .at_cut(|cut| cut.heads(Target::Doc(doc()), MAIN))
        .unwrap()
}

/// The document at the tip, by a trusted replay outside the cache.
fn cold_text(e: &Engine) -> String {
    e.test_reader()
        .at_cut(|cut| {
            let heads = cut.heads(Target::Doc(doc()), MAIN)?;
            Ok(cut.text_view(doc(), &heads, MAIN)?.unwrap().0.text())
        })
        .unwrap()
}

/// The resident document entry's heads, if any.
fn kept_heads(e: &Engine, branch: BranchId, scope: Scope) -> Option<Frontier> {
    e.test_cache_state(branch, scope).map(|(_, heads, _)| heads)
}

fn materializations(e: &Engine) -> u64 {
    e.test_command_reads().materializations
}

/// Edits at the tip, each on the last one's result: the views each loaded.
fn chain(e: &mut Engine, b: OpId, n: u8) -> Vec<u64> {
    let mut base: Frontier = [b].into();
    let mut loads = vec![];
    for i in 0..n {
        let before = materializations(e);
        let r = edit_on(&base, 600 + u64::from(i), &[(0, 0, "x")]);
        let got = success(e, i + 1, &r, 1);
        loads.push(materializations(e) - before);
        base = next(e, &r, &got);
    }
    loads
}

#[test]
fn kept_edits_load_once_and_advance() {
    for (budget, want, updates) in [
        (UNBOUNDED, vec![1, 0, 0, 0], 4),
        (1 << 20, vec![1, 0, 0, 0], 4),
        (0, vec![1, 1, 1, 1], 0),
    ] {
        let (db, b) = seed_db("ab");
        let mut e = engine_at(&db, budget);
        e.take_view_work();
        assert_eq!(chain(&mut e, b, 4), want, "budget {budget}");
        let work = e.take_view_work();
        assert_eq!((work.loads, work.updates), (0, updates), "budget {budget}");
        let resident = kept_heads(&e, MAIN, Scope::Document(doc()));
        assert_eq!(resident, (budget != 0).then(|| text_heads(&e)));
        assert_eq!(read(&mut e).text, "xxxxab");
        assert_eq!(cold_text(&e), "xxxxab");
    }
}

/// A subscribed document that no read has loaded: today the first commit
/// loads its state before the commit again.
#[test]
fn kept_subscribed_document_is_advanced() {
    let (db, b) = seed_db("ab");
    let mut e = engine_at(&db, UNBOUNDED);
    let _subscription = e.subscribe(MAIN, Scope::Document(doc())).unwrap();
    e.take_view_work();
    assert_eq!(chain(&mut e, b, 2), [1, 0]);
    let work = e.take_view_work();
    assert_eq!((work.loads, work.updates), (0, 2));
    assert_eq!(read(&mut e).text, cold_text(&e));
}

/// As `seed_db("ab")`, with K's only grant leased until 5000.
fn leased_db() -> (Db, OpId) {
    let gh = deve_ledger::decode_body(deve_ledger::parse_frame(&fixture("gH")).unwrap().body)
        .unwrap()
        .op;
    let lease = signed(&grant(900, 5000, gh.parents), "R");
    let g = id(&lease);
    let mut t = world().get("t0").op.clone();
    t.signer = key("K");
    t.grant = Some(g);
    t.auth_deps = [world().id("c0"), g].into();
    t.payload = ins(0, "ab");
    let frame = signed(&t, "K");
    let head = id(&frame);
    (Db::new(&[fixture("g1"), fixture("c0"), lease, frame]), head)
}

/// An answer that changed nothing keeps the view at the heads it was
/// loaded at; the next edit loads nothing.
#[test]
fn kept_by_refused_unrecorded_achieved_and_signer_failures() {
    struct Refusing;
    impl DeviceSigner for Refusing {
        fn public_key(&self) -> SignerKey {
            key("K")
        }
        fn sign_op_body(&self, _: &[u8]) -> Result<[u8; 64], DeviceSignError> {
            Err(DeviceSignError::SignRefused)
        }
    }
    for outcome in ["refused", "achieved", "unrecorded", "signer"] {
        // Only a leased grant needs the clock, after the text is loaded.
        let (db, b) = if outcome == "unrecorded" {
            leased_db()
        } else {
            seed_db("ab")
        };
        let mut e = engine_at(&db, UNBOUNDED);
        let before = materializations(&e);
        match outcome {
            "refused" => {
                failure(&mut e, 1, &edit(b, false, &[(9, 0, "x")]), Code::OutOfRange);
            }
            "achieved" => {
                success(&mut e, 1, &edit(b, false, &[]), 0);
            }
            "unrecorded" => {
                e.test_set_clock(Box::new(|| None));
                let answer = run(&mut e, req("K", 1), &edit(b, false, &[(0, 0, "x")]));
                assert!(
                    matches!(answer, CommandSettlement::Unrecorded(_)),
                    "{answer:?}"
                );
                e.test_set_clock(Box::new(|| Some(1000)));
            }
            _ => {
                e.test_set_signer(Box::new(Refusing));
                let answer = run(&mut e, req("K", 1), &edit(b, false, &[(0, 0, "x")]));
                assert!(
                    matches!(answer, CommandSettlement::SignerFailed(_)),
                    "{answer:?}"
                );
                e.test_set_signer(Box::new(Signer("K")));
            }
        }
        assert_eq!(materializations(&e) - before, 1, "{outcome}");
        assert_eq!(
            kept_heads(&e, MAIN, Scope::Document(doc())),
            Some([b].into()),
            "{outcome}"
        );
        let before = materializations(&e);
        success(&mut e, 2, &edit(b, false, &[(0, 0, "y")]), 1);
        assert_eq!(materializations(&e) - before, 0, "{outcome}");
        assert_eq!(read(&mut e).text, "yab");
    }
}

/// No `Err` keeps a view: a builder defect, and a commit that fails.
#[test]
fn kept_nothing_on_err() {
    for case in ["defect", "commit"] {
        let (db, b) = seed_db("ab");
        let mut e = engine_at(&db, UNBOUNDED);
        let session = e.open_session(key("K")).unwrap();
        let answer = if case == "defect" {
            e.test_fail_next_diff_check();
            e.command(&session, [1; 16], &whole(b, false, "abc"))
        } else {
            let r = edit(b, false, &[(0, 0, "x")]);
            deve_ledger::store::with_commit_failure(|| e.command(&session, [1; 16], &r))
        };
        match case {
            "defect" => assert!(matches!(answer, Err(CommandError::BuilderDefect(_)))),
            _ => assert!(matches!(answer, Err(CommandError::Store(_)))),
        }
        assert_eq!(kept_heads(&e, MAIN, Scope::Document(doc())), None, "{case}");
        assert_eq!(Engine::test_command_views_held(), 0, "{case}");
    }
}

/// A stale edit keeps the tip it compared against, never its base's view.
#[test]
fn kept_stale_edit_keeps_only_the_tip() {
    let (db, b) = seed_db("ab");
    let mut e = engine_at(&db, UNBOUNDED);
    // The count is the new comparison's alone.
    e.test_comparison(false, false);
    admit(&mut e, &peer(b, 20, ins(2, "!")));
    let before = materializations(&e);
    success(&mut e, 1, &edit(b, false, &[(0, 0, "x")]), 1);
    // B comes from the tip's replica (D93): one view, not two.
    assert_eq!(materializations(&e) - before, 1, "the tip");
    assert_eq!(
        kept_heads(&e, MAIN, Scope::Document(doc())),
        Some(text_heads(&e))
    );
    assert_eq!(read(&mut e).text, "xab!");
    assert_eq!(cold_text(&e), "xab!");
}

/// A delivery after the command advances the kept view with the commits
/// it has not seen, and only those.
#[test]
fn kept_view_then_delivery() {
    let (db, b) = seed_db("ab");
    let mut e = engine_at(&db, UNBOUNDED);
    let got = success(&mut e, 1, &edit(b, false, &[(0, 0, "x")]), 1);
    admit(&mut e, &peer(got.inline_ops[0].id, 20, ins(3, "!")));
    assert_eq!(read(&mut e).text, "xab!");
    assert_eq!(cold_text(&e), "xab!");
}

/// The edit's commit also wakes an op of another DAG that waited on it.
#[test]
fn kept_commit_that_wakes_other_ops() {
    let (db, b) = seed_db("ab");
    let r = edit(b, false, &[(0, 0, "x")]);
    let twin = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(db.0.path()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), twin.path().join(entry.file_name())).unwrap();
    }
    let predicted = {
        let twin = Db(twin);
        let mut e = engine_at(&twin, 0);
        success(&mut e, 1, &r, 1).inline_ops[0].id
    };
    let mut waiting = world().get("c0").op.clone();
    waiting.parents = [world().id("c0")].into();
    waiting.auth_deps = [predicted].into();
    waiting.intent = IntentId::from_u64(40);
    waiting.payload = Payload::Move(TreeMove {
        child: NodeRef::New(NodeKind::Dir),
        new_parent: NodeId::ROOT,
        name: "woken".into(),
    });
    let waiting = signed(&waiting, "D1");
    let mut e = engine_at(&db, UNBOUNDED);
    assert!(!matches!(
        deliver(&mut e, &waiting),
        Response::New(State::Admitted)
    ));
    e.take_view_work();
    assert_eq!(success(&mut e, 1, &r, 1).inline_ops[0].id, predicted);
    assert!(
        e.test_reader()
            .at_cut(|c| c.header(id(&waiting)))
            .unwrap()
            .is_some(),
        "the woken op is admitted"
    );
    assert_eq!(
        e.take_view_work().updates,
        2,
        "the kept text and the MAIN tree"
    );
    assert_eq!(
        kept_heads(&e, MAIN, Scope::Document(doc())),
        Some([predicted].into())
    );
    assert_eq!(read(&mut e).text, cold_text(&e));
    assert_eq!(root_named(&mut e, "woken").len(), 1);
}

/// A branch's tree, loaded by a tree command, serves the next one.
#[test]
fn kept_branch_tree() {
    let branch = BranchId([7; 16]);
    let (db, _) = seed_db("ab");
    let mut e = engine_at(&db, UNBOUNDED);
    let mut loads = vec![];
    for (n, name) in [(1, "one"), (2, "two")] {
        let before = materializations(&e);
        let r = request(Command::DirCreate {
            parent: NodeId::ROOT,
            base: CommandBase {
                branch,
                ..base(700 + u64::from(n))
            },
            name,
        });
        success(&mut e, n, &r, 1);
        loads.push(materializations(&e) - before);
    }
    assert_eq!(loads, [1, 0]);
    let heads = e
        .test_reader()
        .at_cut(|cut| cut.heads(Target::Tree, branch))
        .unwrap();
    assert_eq!(kept_heads(&e, branch, Scope::Tree), Some(heads));
    let names = |e: &mut Engine| -> Vec<String> {
        let page = e
            .tree_list(
                branch,
                &At::Tip,
                NodeId::ROOT,
                None,
                std::num::NonZeroUsize::MAX,
            )
            .unwrap();
        page.items.into_iter().map(|n| n.name).collect()
    };
    let warm = names(&mut e);
    let mut cold = names(&mut db.reopen(e));
    cold.sort();
    let mut warm = warm;
    warm.sort();
    assert_eq!(warm, cold);
    assert!(warm.contains(&"one".into()) && warm.contains(&"two".into()));
}

/// Whether a view outlives `prepare` is decided before the trial: a view
/// the cache will not keep is gone when the trial starts.
#[test]
fn kept_decided_before_the_trial() {
    let charge = {
        let (db, b) = seed_db("ab");
        let mut e = engine_at(&db, UNBOUNDED);
        failure(&mut e, 1, &edit(b, false, &[(9, 0, "x")]), Code::OutOfRange);
        let charges = e.test_cache_charges();
        charges
            .entries
            .iter()
            .find(|c| c.scope == Scope::Document(doc()))
            .and_then(|c| c.bytes)
            .unwrap()
    };
    for (budget, held) in [(0, 0), (charge - 1, 0), (charge, 1), (UNBOUNDED, 1)] {
        let (db, b) = seed_db("ab");
        let mut e = engine_at(&db, budget);
        let seen = Rc::new(RefCell::new(vec![]));
        let record = seen.clone();
        with_point_observer(
            move |point, _| {
                if point == Point::TrialBegin {
                    record.borrow_mut().push(Engine::test_command_views_held());
                }
            },
            || success(&mut e, 1, &edit(b, false, &[(0, 0, "x")]), 1),
        );
        assert_eq!(*seen.borrow(), [held], "budget {budget}");
        assert_eq!(Engine::test_command_views_held(), 0);
    }
}

/// A view kept before a commit the cache missed is not lent afterwards.
#[test]
fn kept_then_missed_commit() {
    let (db, b) = seed_db("ab");
    let mut e = engine_at(&db, UNBOUNDED);
    let got = success(&mut e, 1, &edit(b, false, &[(0, 0, "x")]), 1);
    e.test_skip_next_commit_info();
    admit(&mut e, &peer(got.inline_ops[0].id, 20, ins(3, "!")));
    let tip: Frontier = text_heads(&e);
    let before = materializations(&e);
    success(&mut e, 2, &edit_on(&tip, 601, &[(0, 0, "y")]), 1);
    // Nothing is lent or kept while the cache lags: the tree and the text.
    assert_eq!(materializations(&e) - before, 2);
    assert_eq!(kept_heads(&e, MAIN, Scope::Document(doc())), None);
    assert_eq!(read(&mut e).text, "yxab!");
    assert_eq!(cold_text(&e), "yxab!");
}
const BRANCH: BranchId = BranchId([7; 16]);

fn edit_in<'a>(branch: BranchId, base: &Frontier, n: u64, input: EditInput<'a>) -> RequestV1<'a> {
    request(Command::DocEdit {
        doc: doc(),
        base: CommandBase {
            branch,
            base: base.clone(),
            ..super::base(n)
        },
        merge: false,
        input,
    })
}

fn heads_in(e: &Engine, target: Target, branch: BranchId) -> Frontier {
    e.test_reader()
        .at_cut(|cut| cut.heads(target, branch))
        .unwrap()
}

/// The text of `doc` on `branch` at the tip, by a trusted replay.
fn cold_text_of(e: &Engine, doc: DocId, branch: BranchId) -> String {
    e.test_reader()
        .at_cut(|cut| {
            let heads = cut.heads(Target::Doc(doc), branch)?;
            Ok(cut.text_view(doc, &heads, branch)?.unwrap().0.text())
        })
        .unwrap()
}

/// The ID `r` builds as K's request `n`, from a copy of `db`.
fn predict(db: &Db, n: u8, r: &RequestV1<'_>) -> OpId {
    let twin = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(db.0.path()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), twin.path().join(entry.file_name())).unwrap();
    }
    let twin = Db(twin);
    let mut e = engine_at(&twin, 0);
    success(&mut e, n, r, 1).inline_ops[0].id
}

/// Views alive outside the cache when the trial of `r` begins.
fn held_at_trial(e: &mut Engine, n: u8, r: &RequestV1<'_>) -> Vec<usize> {
    let seen = Rc::new(RefCell::new(vec![]));
    let record = seen.clone();
    with_point_observer(
        move |point, _| {
            if point == Point::TrialBegin {
                record.borrow_mut().push(Engine::test_command_views_held());
            }
        },
        || success(e, n, r, 1),
    );
    seen.take()
}

/// An edit on a branch loads that branch's tree and the text. Each fits the
/// budget, both do not: only the first loaded, the tree, lives into the trial.
#[test]
fn kept_two_views_fit_together_or_the_first_alone() {
    let (tree, text) = {
        let (db, b) = seed_db("ab");
        let mut e = engine_at(&db, UNBOUNDED);
        let r = edit_in(BRANCH, &[b].into(), 610, list(&[(9, 0, "x")]));
        failure(&mut e, 1, &r, Code::OutOfRange);
        let charges = e.test_cache_charges();
        let bytes = |scope| {
            charges
                .entries
                .iter()
                .find(|c| c.branch == BRANCH && c.scope == scope)
                .and_then(|c| c.bytes)
                .unwrap()
        };
        (bytes(Scope::Tree), bytes(Scope::Document(doc())))
    };
    for (budget, held, text_kept) in [(tree + text - 1, 1, false), (tree + text, 2, true)] {
        let (db, b) = seed_db("ab");
        let mut e = engine_at(&db, budget);
        let r = edit_in(BRANCH, &[b].into(), 611, list(&[(9, 0, "x")]));
        failure(&mut e, 1, &r, Code::OutOfRange);
        assert!(
            kept_heads(&e, BRANCH, Scope::Tree).is_some(),
            "budget {budget}"
        );
        assert_eq!(
            kept_heads(&e, BRANCH, Scope::Document(doc())).is_some(),
            text_kept,
            "budget {budget}"
        );
        let (db, b) = seed_db("ab");
        let mut e = engine_at(&db, budget);
        let r = edit_in(BRANCH, &[b].into(), 612, list(&[(0, 0, "x")]));
        assert_eq!(held_at_trial(&mut e, 1, &r), [held], "budget {budget}");
        // At the sum, the commit grows the text and the trim then evicts the
        // older tree, as for a read.
        if !text_kept {
            assert_eq!(
                kept_heads(&e, BRANCH, Scope::Tree),
                Some(heads_in(&e, Target::Tree, BRANCH)),
                "budget {budget}"
            );
        }
        assert_eq!(Engine::test_command_views_held(), 0);
        assert_eq!(cold_text_of(&e, doc(), BRANCH), "xab");
    }
}

/// A control that only reads the tree keeps it; the text it previews is
/// changed by the preview and is not kept.
#[test]
fn kept_control_tree() {
    let (db, b) = seed_db("ab");
    let mut e = engine_at(&db, 0);
    let first = edit_in(BRANCH, &[b].into(), 620, list(&[(0, 0, "x")]));
    let got = success(&mut e, 1, &first, 1);
    let tip = next(&e, &first, &got);
    let mut e = {
        e.close().unwrap();
        engine_at(&db, UNBOUNDED)
    };
    let undo = request(Command::UndoIntent {
        base: CommandBase {
            branch: BRANCH,
            base: tip,
            ..base(621)
        },
        target_author: actor("P"),
        target_intent: IntentId::from_u64(620),
    });
    let before = materializations(&e);
    success(&mut e, 2, &undo, 1);
    assert_eq!(
        materializations(&e) - before,
        2,
        "the tree and the previewed text"
    );
    assert_eq!(
        kept_heads(&e, BRANCH, Scope::Tree),
        Some(heads_in(&e, Target::Tree, BRANCH))
    );
    assert_eq!(kept_heads(&e, BRANCH, Scope::Document(doc())), None);
    let before = materializations(&e);
    let r = request(Command::DirCreate {
        parent: NodeId::ROOT,
        base: CommandBase {
            branch: BRANCH,
            ..base(622)
        },
        name: "after",
    });
    success(&mut e, 3, &r, 1);
    assert_eq!(materializations(&e) - before, 0);
    assert_eq!(cold_text_of(&e, doc(), BRANCH), "ab");
}

/// The edit's commit wakes an op of its own document and one of another.
#[test]
fn kept_commit_that_wakes_text_ops() {
    let (db, b) = seed_db("ab");
    let mut e = engine_at(&db, UNBOUNDED);
    let created = success(&mut e, 1, &create("other.md"), 1).inline_ops[0].id;
    let other = NodeId(created.0);
    e.close().unwrap();
    let r = edit(b, false, &[(0, 0, "x")]);
    let predicted = predict(&db, 2, &r);
    let same = peer(predicted, 41, ins(3, "!"));
    let mut far = world().get("tX").op.clone();
    far.target = Target::Doc(other);
    far.parents = Frontier::root();
    far.auth_deps = far
        .auth_deps
        .iter()
        .copied()
        .chain([created, predicted])
        .collect();
    far.intent = IntentId::from_u64(42);
    far.payload = ins(0, "z");
    let far = signed(&far, "D1");
    let mut e = engine_at(&db, UNBOUNDED);
    for frame in [&same, &far] {
        assert!(!matches!(
            deliver(&mut e, frame),
            Response::New(State::Admitted)
        ));
    }
    e.take_view_work();
    let before = materializations(&e);
    assert_eq!(success(&mut e, 2, &r, 1).inline_ops[0].id, predicted);
    assert_eq!(materializations(&e) - before, 1);
    for frame in [&same, &far] {
        assert!(
            e.test_reader()
                .at_cut(|c| c.header(id(frame)))
                .unwrap()
                .is_some()
        );
    }
    let work = e.take_view_work();
    assert_eq!((work.loads, work.updates), (0, 1), "only the kept text");
    assert_eq!(
        kept_heads(&e, MAIN, Scope::Document(doc())),
        Some(text_heads(&e))
    );
    assert_eq!(read(&mut e).text, "xab!");
    assert_eq!(cold_text(&e), "xab!");
    assert_eq!(cold_text_of(&e, other, MAIN), "z");
}

/// On a branch's text: a refusal keeps both views, a builder defect neither.
#[test]
fn kept_branch_text_refused_and_err() {
    let (db, b) = seed_db("ab");
    let mut e = engine_at(&db, UNBOUNDED);
    let before = materializations(&e);
    let r = edit_in(BRANCH, &[b].into(), 630, list(&[(9, 0, "x")]));
    failure(&mut e, 1, &r, Code::OutOfRange);
    assert_eq!(materializations(&e) - before, 2);
    let text = heads_in(&e, Target::Doc(doc()), BRANCH);
    assert_eq!(kept_heads(&e, BRANCH, Scope::Document(doc())), Some(text));
    assert_eq!(
        kept_heads(&e, BRANCH, Scope::Tree),
        Some(heads_in(&e, Target::Tree, BRANCH))
    );
    let before = materializations(&e);
    let r = edit_in(BRANCH, &[b].into(), 631, list(&[(0, 0, "y")]));
    success(&mut e, 2, &r, 1);
    assert_eq!(materializations(&e) - before, 0);
    assert_eq!(cold_text_of(&e, doc(), BRANCH), "yab");

    let (db, b) = seed_db("ab");
    let mut e = engine_at(&db, UNBOUNDED);
    let session = e.open_session(key("K")).unwrap();
    e.test_fail_next_diff_check();
    let r = edit_in(BRANCH, &[b].into(), 632, EditInput::Whole("abc"));
    let before = materializations(&e);
    assert!(matches!(
        e.command(&session, [1; 16], &r),
        Err(CommandError::BuilderDefect(_))
    ));
    assert_eq!(materializations(&e) - before, 2, "both views loaded");
    assert_eq!(kept_heads(&e, BRANCH, Scope::Document(doc())), None);
    assert_eq!(kept_heads(&e, BRANCH, Scope::Tree), None);
    assert_eq!(Engine::test_command_views_held(), 0);
}
