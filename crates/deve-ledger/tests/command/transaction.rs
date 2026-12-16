use super::harness::{forged, frame, insert, node, signed, text_op};
use super::support::{Signed, World};
use super::*;
use deve_ledger::store::codec::{Detail, Failing};
use deve_ledger::store::{
    AdmittedKind, AliasChange, CommandSettlement, CrashEvent, DeviceSignError, FramePlan, Limits,
    Prepared, Result, StoreError, with_command_parked, with_commit_failure, with_crash_observer,
};
use deve_ledger::{Response, State};
use deve_model::{BranchId, IntentId, Op, RepoId, Target, code::Code};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Plan<'a> {
    frames: &'a [&'a Signed],
    fail: Option<(usize, DeviceSignError)>,
    forge: Option<usize>,
    count: &'a Cell<usize>,
}

impl FramePlan for Plan<'_> {
    fn frame_count(&self) -> usize {
        self.frames.len()
    }

    fn body(&self, index: usize) -> Result<Op> {
        Ok(self.frames[index].op.clone())
    }

    fn sign(
        &mut self,
        index: usize,
        body: &[u8],
    ) -> std::result::Result<[u8; 64], DeviceSignError> {
        self.count.set(self.count.get() + 1);
        assert_eq!(body, self.frames[index].body);
        if let Some((at, err)) = self.fail
            && at == index
        {
            return Err(err);
        }
        Ok(if self.forge == Some(index) {
            forged(self.frames[index])
        } else {
            self.frames[index].signature
        })
    }
}

fn prepare_plan<'a>(frames: &'a [&'a Signed], count: &'a Cell<usize>) -> Prepared<'a, Plan<'a>> {
    Prepared::Plan {
        plan: Plan {
            frames,
            fail: None,
            forge: None,
            count,
        },
        detail: Detail::None.into(),
    }
}

fn command(store: &mut Store, id: u8, prepared: Prepared<Plan<'_>>) -> Result<CommandSettlement> {
    store.settle_command(request("D1", id), repo("R1"), [id; 32], CLOCK, |_| {
        Ok(prepared)
    })
}

fn settled(settlement: Settlement) -> CommandSettlement {
    CommandSettlement::Settled {
        settlement,
        commit: None,
    }
}

fn command_receipt(answer: CommandSettlement) -> Receipt {
    let CommandSettlement::Settled { settlement, .. } = answer else {
        panic!("expected settlement, got {answer:?}");
    };
    receipt(settlement)
}

fn verify_rejection(answer: CommandSettlement, code: &str, failing: Option<Failing>) {
    assert_eq!(
        command_receipt(answer).state,
        ReceiptState::Rejected {
            code: code.into(),
            failing
        }
    );
}

fn assert_only_requests(before: &TableSnapshot, after: &TableSnapshot) {
    for ((name, before), (_, after)) in before.iter().zip(after) {
        if !["requests", "request_chunks"].contains(name) {
            assert_eq!(before, after, "{name}");
        }
    }
}

fn deliver(store: &mut Store, world: &World, names: &[&str]) {
    for name in names {
        let response = store.deliver(&frame(world.get(name)), CLOCK).unwrap();
        assert!(
            matches!(response, Response::New(State::Admitted)),
            "{name}: {response:?}"
        );
    }
}

#[test]
fn command_rows_fresh_and_claim_conflict_precede_prepare() {
    let world = World::build();
    let (db, mut store) = Database::create();
    let request_key = request("D1", 2);
    let before = tables(&store);
    let run = |store: &mut Store, pin: RepoId, digest| {
        store
            .settle_command(
                request_key,
                pin,
                digest,
                CLOCK,
                |_| -> Result<Prepared<Plan<'_>>> { panic!("prepare must not run") },
            )
            .unwrap()
    };
    assert_eq!(
        run(&mut store, repo("R2"), [2; 32]),
        settled(Settlement::RepositoryMismatch)
    );
    assert_eq!(
        run(&mut store, repo("R1"), [2; 32]),
        settled(Settlement::NotInitialized)
    );
    assert_eq!(tables(&store), before);
    store = db.restart(store);
    let frame = frame(world.get("t0"));
    let frames: &[&[u8]] = &[&frame];
    let digest = digest(frames);
    assert!(matches!(
        store
            .settle_signed_entry(request_key, repo("R1"), digest, frames, CLOCK)
            .unwrap(),
        Settlement::Waiting { .. }
    ));
    store = db.restart(store);
    let before = tables(&store);
    assert_eq!(
        run(&mut store, repo("R1"), digest),
        settled(Settlement::RequestConflict)
    );
    assert_eq!(
        run(&mut store, repo("R1"), [2; 32]),
        settled(Settlement::RequestConflict)
    );
    assert_eq!(tables(&store), before);
}

#[test]
fn command_rows_commit_refuse_retry_already_achieved_and_alias() {
    let world = World::build();
    let (db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "c0"]);
    let before = tables(&store);
    for (id, code) in [
        (2, Code::CommandNeedsHostSession),
        (3, Code::AuthorNotBound),
        (4, Code::ClockUnavailable),
    ] {
        assert_eq!(
            command(&mut store, id, Prepared::Unrecorded(code)).unwrap(),
            settled(Settlement::Unrecorded(code))
        );
        assert_eq!(tables(&store), before);
    }
    verify_rejection(
        command(
            &mut store,
            4,
            Prepared::Refused {
                code: Code::OutOfRange,
                detail: Detail::None.into(),
            },
        )
        .unwrap(),
        "OutOfRange",
        None,
    );
    assert_only_requests(&before, &tables(&store));
    let count = Cell::new(0);
    let t0 = world.get("t0");
    let bound = [t0, t0];
    let result = command(&mut store, 5, prepare_plan(&bound, &count)).unwrap();
    assert_eq!(count.get(), 2);
    let CommandSettlement::Settled {
        settlement,
        commit: Some(info),
    } = result
    else {
        panic!("{result:?}")
    };
    let result = committed(settlement);
    assert_eq!(
        info.admissions.iter().map(|a| a.id).collect::<Vec<_>>(),
        [t0.id]
    );
    assert_eq!(
        result
            .inline_ops
            .iter()
            .map(|op| op.new)
            .collect::<Vec<_>>(),
        [true, false]
    );
    store = db.restart(store);
    let before = tables(&store);
    let resend = |store: &mut Store, digest| {
        store
            .settle_command(
                request("D1", 5),
                repo("R1"),
                digest,
                CLOCK,
                |_| -> Result<Prepared<Plan<'_>>> { panic!("prepare must not run") },
            )
            .unwrap()
    };
    assert_eq!(
        resend(&mut store, [5; 32]),
        settled(Settlement::Receipt(result))
    );
    assert_eq!(
        resend(&mut store, [0; 32]),
        settled(Settlement::RequestConflict)
    );
    assert_eq!(tables(&store), before);
    let done = command_receipt(command(&mut store, 6, Prepared::AlreadyAchieved).unwrap());
    assert_eq!((done.detail_tag, done.op_count), (1, 0));
    assert_only_requests(&before, &tables(&store));
    let branch = BranchId([0x42; 16]);
    let before = tables(&store);
    let alias = command_receipt(
        command(
            &mut store,
            7,
            Prepared::Alias(AliasChange::Put {
                name: "topic".into(),
                branch,
            }),
        )
        .unwrap(),
    );
    assert_eq!((alias.detail_tag, alias.op_count), (0, 0));
    store = db.restart(store);
    for ((name, old), (_, new)) in before.iter().zip(tables(&store)) {
        if !["requests", "aliases"].contains(name) {
            assert_eq!(*old, new, "{name}");
        }
    }
    store.rebuild_derived().unwrap();
    store
        .settle_command(request("D1", 8), repo("R1"), [8; 32], CLOCK, |cut| {
            assert_eq!(cut.alias("topic")?, Some(branch));
            Ok::<_, StoreError>(Prepared::<Plan<'_>>::Alias(AliasChange::Remove(
                "topic".into(),
            )))
        })
        .unwrap();
    store = db.restart(store);
    assert!(store.table_rows("aliases").unwrap().is_empty());
}

#[test]
fn command_cut_reads_are_counted_apart_from_judgment() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "c0", "t0"]);
    let g = world.id("g1");
    let t = world.id("t0");
    let doc = Target::Doc(node(&world, "c0"));
    store.set_a3_counting(true);
    let original = tables(&store);
    store
        .settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
            assert_eq!(cut.header(t)?.unwrap().kind, AdmittedKind::Insert);
            assert_eq!(cut.op(t)?, Some(world.get("t0").op.clone()));
            assert!(cut.covers_l(t, g)?);
            assert!(cut.covers_l(t, t)?);
            assert!(!cut.covers_r(t, g)?);
            assert!(cut.covers_r(t, t)?);
            assert_eq!(
                cut.maximal_l(&[g, t].into_iter().collect())?,
                [t].into_iter().collect()
            );
            assert_eq!(cut.heads(doc, BranchId::MAIN)?, [t].into_iter().collect());
            let op = &world.get("t0").op;
            assert_eq!(cut.intents(op.author, op.intent)?, [t]);
            assert_eq!(cut.control_level(t)?, None);
            let grants = cut.grants(key("D1"))?;
            assert_eq!(grants.len(), 1);
            assert_eq!(grants[0].id, g);
            assert!(grants[0].revocations.is_empty());
            assert_eq!(cut.alias("no such alias")?, None);
            assert_eq!(cut.reads().membership, 5);
            Ok(Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
        })
        .unwrap();
    let reads = store.command_reads();
    assert_eq!(
        (reads.headers, reads.bodies, reads.membership, reads.maxima),
        (1, 2, 5, 1)
    );
    assert_eq!(
        (reads.heads, reads.intents, reads.levels, reads.aliases),
        (1, 1, 1, 1)
    );
    assert_eq!(
        (reads.grants, reads.grant_candidates, reads.revocations),
        (1, 1, 1)
    );
    assert_eq!(store.take_a3_counters(), Default::default());
    assert_eq!(tables(&store), original);
}

#[test]
fn command_refusal_record_is_after_restore() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1"]);
    let trace = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::clone(&trace);
    let before = tables(&store);
    let answer = with_crash_observer(
        move |event| {
            if let CrashEvent::Barrier { site, phase, .. } = event {
                events.borrow_mut().push((site, phase));
            }
        },
        false,
        || {
            command(
                &mut store,
                9,
                Prepared::Refused {
                    code: Code::OutOfRange,
                    detail: Detail::None.into(),
                },
            )
        },
    )
    .unwrap();
    verify_rejection(answer, "OutOfRange", None);
    let trace = trace.borrow();
    let index = |item| trace.iter().position(|v| *v == item).unwrap();
    assert!(index(("restore", "after")) < index(("record", "after")));
    assert!(index(("record", "after")) < index(("commit", "before")));
    assert_only_requests(&before, &tables(&store));
}

#[test]
fn command_missing_dependency_stops_before_signing() {
    let world = World::build();
    let (db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1"]);
    let before = tables(&store);
    let calls = Cell::new(0);
    let frames = [world.get("c0"), world.get("tX")];
    assert!(matches!(
        command(&mut store, 1, prepare_plan(&frames, &calls)),
        Err(StoreError::StoreCorrupt("command plan dependency"))
    ));
    assert_eq!(calls.get(), 0);
    assert!(matches!(store.initialized(), Err(StoreError::StoreStopped)));
    store = db.restart(store);
    assert_eq!(tables(&store), before);
}

#[test]
fn command_parked_descendants_explained_by_direct_rejection() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "c0"]);
    let mut op = world.get("t0").op.clone();
    op.repo = repo("R2");
    let bad = signed(op, "D1");
    let child = text_op(&world, "c0", insert(0, "a"), &[bad.id], &[], 2200);
    let grandchild = text_op(&world, "c0", insert(0, "b"), &[child.id], &[], 2201);
    let frames = [&bad, &child, &grandchild];
    let before = tables(&store);
    verify_rejection(
        command(&mut store, 1, prepare_plan(&frames, &Cell::new(0))).unwrap(),
        "WrongRepository",
        Some(Failing {
            index: 0,
            op: Some(bad.id),
        }),
    );
    assert_only_requests(&before, &tables(&store));
}

#[test]
fn command_parked_alone_stops() {
    parking_defect("alone");
}

#[test]
fn command_parked_beside_unrelated_rejection_stops() {
    parking_defect("unrelated");
}

#[test]
fn command_parked_beside_refused_copy_of_admitted_op_stops() {
    parking_defect("copy");
}

#[test]
fn command_parked_behind_hold_stops() {
    parking_defect("hold");
}

fn parking_defect(case: &str) {
    let world = World::build();
    let (db, mut store) = Database::with(Options {
        limits: Limits::uniform(6),
        ..Options::default()
    });
    deliver(&mut store, &world, &["g1", "c0", "t0"]);
    let t = world.get("t0");
    let mut bad = t.op.clone();
    bad.repo = repo("R2");
    let bad = signed(bad, "D1");
    let big = text_op(&world, "c0", insert(0, "123456"), &[t.id], &[], 2202);
    let dep = if case == "hold" { big.id } else { t.id };
    let parked = text_op(&world, "c0", insert(0, "p"), &[dep], &[], 2203);
    let frames: &[&Signed] = match case {
        "alone" => &[&parked],
        "unrelated" => &[&bad, &parked],
        "copy" => &[t, &parked],
        "hold" => &[&big, &parked],
        _ => unreachable!(),
    };
    let calls = Cell::new(0);
    let Prepared::Plan { mut plan, detail } = prepare_plan(frames, &calls) else {
        unreachable!()
    };
    plan.forge = (case == "copy").then_some(0);
    let before = tables(&store);
    let result = with_command_parked(parked.id, || {
        command(&mut store, 1, Prepared::Plan { plan, detail })
    });
    assert!(
        matches!(result, Err(StoreError::StoreCorrupt(_))),
        "{result:?}"
    );
    assert_eq!(calls.get(), frames.len());
    assert!(matches!(store.initialized(), Err(StoreError::StoreStopped)));
    // Reopen at the same limits, so an unrelated capacity raise cannot change the snapshot.
    store.close().unwrap();
    let store = Store::open(
        &db.0,
        repo("R1"),
        Options {
            limits: Limits::uniform(6),
            ..Options::default()
        },
        CLOCK,
    )
    .unwrap();
    assert_eq!(tables(&store), before);
}

#[test]
fn command_later_direct_rejection_beats_hold_and_restores() {
    let world = World::build();
    let (_db, mut store) = Database::with(Options {
        limits: Limits::uniform(6),
        ..Options::default()
    });
    deliver(&mut store, &world, &["g1", "c0"]);
    let big = text_op(
        &world,
        "c0",
        insert(0, "123456"),
        &[],
        &[world.id("c0")],
        2202,
    );
    let mut bad = world.get("t0").op.clone();
    bad.repo = repo("R2");
    let bad = signed(bad, "D1");
    let frames = [&big, &bad];
    let before = tables(&store);
    verify_rejection(
        command(&mut store, 1, prepare_plan(&frames, &Cell::new(0))).unwrap(),
        "WrongRepository",
        Some(Failing {
            index: 1,
            op: Some(bad.id),
        }),
    );
    assert_only_requests(&before, &tables(&store));
    store.test_check_hot().unwrap();
    deliver(&mut store, &world, &["t0"]);
}

#[test]
fn command_copy_refused_occurrence_keeps_its_failure() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "c0"]);
    let t = world.get("t0");
    let calls = Cell::new(0);
    let frames = [t, t];
    let Prepared::Plan { mut plan, detail } = prepare_plan(&frames, &calls) else {
        unreachable!()
    };
    plan.forge = Some(1);
    let before = tables(&store);
    verify_rejection(
        command(&mut store, 1, Prepared::Plan { plan, detail }).unwrap(),
        "BadSignature",
        Some(Failing {
            index: 1,
            op: Some(t.id),
        }),
    );
    assert_only_requests(&before, &tables(&store));
}

#[test]
fn command_late_range_error_rolls_back_wakes_and_parent() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "c0"]);
    let t0 = world.get("t0");
    let wake = text_op(&world, "c0", insert(0, "W"), &[t0.id], &[], 2605);
    let bad = text_op(&world, "c0", insert(99, "late"), &[t0.id], &[], 2606);
    assert_eq!(
        store.deliver(&frame(&wake), CLOCK).unwrap(),
        Response::New(State::Parked)
    );
    let before = tables(&store);
    verify_rejection(
        command(&mut store, 1, prepare_plan(&[t0, &bad], &Cell::new(0))).unwrap(),
        "OutOfRange",
        Some(Failing {
            index: 1,
            op: Some(bad.id),
        }),
    );
    assert_only_requests(&before, &tables(&store));
    store.test_check_hot().unwrap();
    let CommandSettlement::Settled {
        commit: Some(info), ..
    } = command(&mut store, 2, prepare_plan(&[t0], &Cell::new(0))).unwrap()
    else {
        panic!("next command should admit the rolled back parent and wake")
    };
    assert_eq!(
        info.admissions.iter().map(|a| a.id).collect::<Vec<_>>(),
        [t0.id, wake.id]
    );
}

#[test]
fn command_signer_failure_second_frame_restores_live_state() {
    signer_failure(1, DeviceSignError::SignRefused);
}

#[test]
fn command_signer_failure_last_frame_restores_live_state() {
    signer_failure(2, DeviceSignError::DeviceKeyUnavailable);
}

fn signer_failure(index: usize, error: DeviceSignError) {
    let world = World::build();
    let options = Options {
        limits: Limits::uniform(8),
        replica_budget: 100_000,
        a3_counting: true,
        ..Options::default()
    };
    let (db, mut store) = Database::with(options);
    let (control_db, mut control) = Database::with(options);
    let mut op = world.get("c0").op.clone();
    op.intent = IntentId::from_u64(2600);
    let stimulus = signed(op, "D1");
    let wake = text_op(
        &world,
        "c0",
        insert(0, "W"),
        &[world.id("t0")],
        &[stimulus.id],
        2601,
    );
    let mut huge = text_op(
        &world,
        "c0",
        insert(0, "12345678"),
        &[],
        &[stimulus.id],
        2602,
    )
    .op;
    huge.target = Target::Doc(deve_model::NodeId(stimulus.id.0));
    let huge = signed(huge, "D1");
    for store in [&mut store, &mut control] {
        deliver(store, &world, &["g1", "c0", "t0"]);
        assert_eq!(
            store.deliver(&frame(&wake), CLOCK).unwrap(),
            Response::New(State::Parked)
        );
        assert_eq!(
            store.deliver(&frame(&huge), CLOCK).unwrap(),
            Response::New(State::Parked)
        );
    }
    let before = tables(&store);
    let bytes = store.test_retained_delivery_bytes().unwrap();
    let subscription = store.reader();
    let before_tip = subscription.live_tip(&[]).unwrap();
    let doc = node(&world, "c0");
    assert!(store.test_hot().iter().any(|(d, _)| *d == doc));
    let calls = Cell::new(0);
    let frames = [&stimulus, &stimulus, &stimulus];
    let Prepared::Plan { mut plan, detail } = prepare_plan(&frames[..=index], &calls) else {
        unreachable!()
    };
    plan.fail = Some((index, error));
    assert_eq!(
        command(&mut store, 1, Prepared::Plan { plan, detail }).unwrap(),
        CommandSettlement::SignerFailed(error)
    );
    assert_eq!(calls.get(), index + 1);
    assert_eq!(tables(&store), before);
    assert_eq!(store.test_retained_delivery_bytes().unwrap(), bytes);
    assert_eq!(subscription.live_tip(&[]).unwrap(), before_tip);
    assert_eq!(
        subscription
            .request_status(request("D1", 1), [1; 32])
            .unwrap(),
        deve_ledger::store::RequestStatus::Unknown,
    );
    assert_eq!(store.test_tree(), control.test_tree());
    assert_eq!(store.text(&doc).unwrap(), control.text(&doc).unwrap());
    assert!(!store.test_hot().iter().any(|(d, _)| *d == doc));
    store.test_check_hot().unwrap();
    let _ = store.take_a3_counters();
    let response =
        |store: &mut Store| command(store, 1, prepare_plan(&[&stimulus], &Cell::new(0))).unwrap();
    let actual = response(&mut store);
    let expected = response(&mut control);
    assert_eq!(actual, expected);
    assert!(store.take_a3_counters().replica_load_frames > 0);
    let CommandSettlement::Settled {
        commit: Some(info), ..
    } = actual
    else {
        panic!("{actual:?}")
    };
    assert_eq!(
        info.admissions.iter().map(|a| a.id).collect::<Vec<_>>(),
        [stimulus.id, wake.id]
    );
    assert_eq!(
        subscription.live_tip(&[]).unwrap().position,
        info.position()
    );
    assert_eq!(
        store.state(&huge.id).unwrap(),
        Some(State::Held(deve_ledger::Hold::CapacityExceeded))
    );
    assert_eq!(tables(&store), tables(&control));
    store.test_check_hot().unwrap();
    store.close().unwrap();
    control.close().unwrap();
    let store = Store::open(&db.0, repo("R1"), options, CLOCK).unwrap();
    let control = Store::open(&control_db.0, repo("R1"), options, CLOCK).unwrap();
    assert_eq!(tables(&store), tables(&control));
    assert_eq!(store.text(&doc).unwrap(), control.text(&doc).unwrap());
}

#[test]
fn command_publishes_hot_only_after_successful_commit() {
    let world = World::build();
    let (db, mut store) = Database::with(Options {
        replica_budget: 100_000,
        ..Options::default()
    });
    deliver(&mut store, &world, &["g1", "c0"]);
    let before = tables(&store);
    let trace = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::clone(&trace);
    let answer = with_crash_observer(
        move |event| events.borrow_mut().push(event),
        false,
        || {
            with_commit_failure(|| {
                command(
                    &mut store,
                    5,
                    prepare_plan(&[world.get("t0")], &Cell::new(0)),
                )
            })
        },
    );
    assert!(matches!(answer, Err(StoreError::Commit(_))));
    assert!(!trace.borrow().iter().any(|e| matches!(
        e,
        CrashEvent::Barrier {
            site: "command_hot",
            ..
        }
    )));
    assert!(matches!(store.initialized(), Err(StoreError::StoreStopped)));
    store = db.restart(store);
    assert_eq!(tables(&store), before);
}
