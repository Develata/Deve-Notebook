#[path = "frontier.rs"]
mod frontier;

mod folder;
mod pool;

use super::harness::{Rng, forged, frame, insert, node, signed, text_op};
use super::support::{Signed, World, branch};
use super::*;
use deve_ledger::store::codec::{Detail, Failing};
use deve_ledger::store::{
    AdmittedKind, AliasChange, CommandSettlement, CrashEvent, DeviceSignError, ErrorClass,
    FramePlan, Limits, Prepared, Result, SettlementFault, StoreError, with_command_parked,
    with_commit_failure, with_crash_observer, with_hook_counts,
};
use deve_ledger::{Hold, Response, State};
use deve_model::{
    BranchId, Frontier, IntentId, IntentKey, NodeId, NodeRef, Op, OpId, Payload, RepoId, Target,
    TreeMove, code::Code,
};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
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

fn count_capacity_holds<T>(run: impl FnOnce() -> T) -> (T, usize) {
    let holds = Rc::new(Cell::new(0));
    let observed = Rc::clone(&holds);
    let answer = with_crash_observer(
        move |event| {
            if matches!(
                event,
                CrashEvent::Barrier {
                    site: "text_hold",
                    phase: "after",
                    ..
                }
            ) {
                observed.set(observed.get() + 1);
            }
        },
        false,
        run,
    );
    (answer, holds.get())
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
            CommandSettlement::Unrecorded(code)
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
            assert_eq!(cut.covers_l(t, g)?, Some(true));
            assert_eq!(cut.covers_l(t, t)?, Some(true));
            assert_eq!(cut.covers_r(t, g)?, Some(false));
            assert_eq!(cut.covers_r(t, t)?, Some(true));
            assert_eq!(
                cut.maximal_l(&[g, t].into_iter().collect())?,
                Some([t].into_iter().collect())
            );
            assert_eq!(cut.heads(doc, BranchId::MAIN)?, [t].into_iter().collect());
            let op = &world.get("t0").op;
            let mut members = Vec::new();
            cut.intents(op.author, op.intent, |target, id| {
                members.push((target, id));
                Ok(false)
            })?;
            assert_eq!(members, [(doc, t)]);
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
fn intent_members_in_key_order_and_skip_to_next_dag() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "c0", "m1"]);
    let mut tree = world.get("m2").op.clone();
    tree.intent = IntentId::from_u64(2290);
    let first = signed(tree, "D1");
    let mut expected = vec![(Target::Tree, first.id)];
    assert_eq!(
        store.deliver(&frame(&first), CLOCK).unwrap(),
        Response::New(State::Admitted)
    );
    let mut docs = ["m1", "c0"];
    docs.sort_by_key(|name| node(&world, name));
    for doc in docs {
        let mut ids = Vec::new();
        for letter in ["b", "a", "z"] {
            let text = text_op(&world, doc, insert(0, letter), &[], &[world.id(doc)], 2290);
            assert_eq!(
                store.deliver(&frame(&text), CLOCK).unwrap(),
                Response::New(State::Admitted)
            );
            ids.push(text.id);
        }
        ids.sort();
        expected.extend(
            ids.into_iter()
                .map(|id| (Target::Doc(node(&world, doc)), id)),
        );
    }
    store
        .settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
            for skip in [false, true] {
                let mut seen = Vec::new();
                cut.intents(first.op.author, first.op.intent, |dag, id| {
                    seen.push((dag, id));
                    Ok(skip)
                })?;
                assert_eq!(seen, expected);
                expected.dedup_by_key(|(dag, _)| *dag);
            }
            Ok(Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
        })
        .unwrap();
}

#[test]
fn command_cuts_return_none_for_non_admitted_reach_inputs() {
    let world = World::build();
    let (_db, mut store) = Database::with(Options {
        limits: Limits::uniform(6),
        ..Options::default()
    });
    deliver(&mut store, &world, &["g1", "c0"]);
    let c = world.id("c0");
    let parked = world.get("tX");
    assert_eq!(
        store.deliver(&frame(parked), CLOCK).unwrap(),
        Response::New(State::Parked)
    );
    let rejected = text_op(&world, "c0", insert(99, "x"), &[], &[c], 2207);
    assert_eq!(
        store.deliver(&frame(&rejected), CLOCK).unwrap(),
        Response::New(State::Rejected(deve_ledger::Rejection::OutOfRange))
    );
    let held = text_op(&world, "c0", insert(0, "123456"), &[], &[c], 2208);
    assert_eq!(
        store.deliver(&frame(&held), CLOCK).unwrap(),
        Response::New(State::Held(Hold::CapacityExceeded))
    );
    let unknown = OpId([0xff; 32]);
    assert_eq!(store.state(&unknown).unwrap(), None);
    let missing = [unknown, parked.id, rejected.id, held.id];

    let reader = store.reader();
    reader
        .at_cut(|cut| {
            for id in missing {
                for (head, member) in [(c, id), (id, c)] {
                    assert_eq!(cut.covers_l(head, member)?, None);
                    assert_eq!(cut.covers_r(head, member)?, None);
                }
                assert_eq!(cut.maximal_l(&[c, id].into_iter().collect())?, None);
            }
            assert_eq!(
                cut.maximal_l(&Frontier::default())?,
                Some(Frontier::default())
            );
            Ok(())
        })
        .unwrap();
    assert!(reader.initialized().unwrap());
    assert!(reader.at_cut(|cut| cut.header(c)).unwrap().is_some());

    let calls = Cell::new(0);
    let frames = [world.get("m1")];
    let answer = store
        .settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
            for id in missing {
                for (head, member) in [(c, id), (id, c)] {
                    assert_eq!(cut.covers_l(head, member)?, None);
                    assert_eq!(cut.covers_r(head, member)?, None);
                }
                assert_eq!(cut.maximal_l(&[c, id].into_iter().collect())?, None);
            }
            assert_eq!(cut.reads().membership, 16);
            assert_eq!(cut.reads().maxima, 4);
            assert_eq!(cut.reads().headers, 0);
            Ok(prepare_plan(&frames, &calls))
        })
        .unwrap();
    assert_eq!(command_receipt(answer).state, ReceiptState::Committed);
    assert!(store.initialized().unwrap());
    assert!(reader.at_cut(|cut| cut.op(frames[0].id)).unwrap().is_some());
}

#[test]
fn proposal_heads_charge_the_attempt_even_when_the_index_read_fails() {
    use deve_ledger::store::{CommandReads, RequestStatus};

    let world = World::build();
    let first = world.get("tX");
    let other = signed(
        Op {
            intent: IntentId::from_u64(3001),
            ..first.op.clone()
        },
        "D1",
    );
    let (lo, hi) = (first.id.min(other.id), first.id.max(other.id));
    let b = branch("B");
    // Both proposal heads cover the smaller MAIN head. Only one probe
    // should reach it. Neither covers the larger one through parents.
    let [q, r] = [3002, 3003].map(|n| {
        signed(
            Op {
                branch: b,
                intent: IntentId::from_u64(n),
                parents: [lo].into(),
                auth_deps: [hi].into(),
                ..first.op.clone()
            },
            "D1",
        )
    });
    for missing_index in [false, true] {
        let (_db, mut store) = Database::create();
        deliver(&mut store, &world, &["g1", "c0", "t0", "tX"]);
        for op in [&other, &q, &r] {
            assert_eq!(
                store.deliver(&frame(op), CLOCK).unwrap(),
                Response::New(State::Admitted)
            );
        }
        // Looking up known heads uses R directly. The public covers_r checks
        // admission first and would miss the index error in the second case.
        store
            .test_edit_raw_row("ops", &q.id.min(r.id).0, None)
            .unwrap();
        if missing_index {
            store.test_remove_replay_row(hi).unwrap();
        }
        let reader = store.reader();
        let key = request("D1", 1);
        let probes = if missing_index { 2 } else { 3 };
        let mut totals = store.command_reads();
        totals.heads += 1;
        totals.membership += probes;
        let (answer, counts) = with_hook_counts(|| {
            store.settle_command(key, repo("R1"), [1; 32], CLOCK, |cut| {
                let heads = cut.heads(first.op.target, b);
                assert_eq!(
                    cut.reads(),
                    CommandReads {
                        heads: 1,
                        membership: probes,
                        ..Default::default()
                    }
                );
                assert_eq!(heads?, [q.id, r.id, hi].into());
                Ok(Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
            })
        });
        assert_eq!(store.command_reads(), totals);
        if missing_index {
            assert_eq!(counts.reach_rows, 3);
            assert!(matches!(
                answer,
                Err(StoreError::StoreCorrupt("reach_R_op"))
            ));
            assert!(matches!(
                reader.at_cut(|_| Ok(())),
                Err(StoreError::StoreStopped)
            ));
        } else {
            assert_eq!(counts.reach_rows, 6);
            assert!(matches!(
                answer.unwrap(),
                CommandSettlement::Unrecorded(Code::ClockUnavailable)
            ));
            assert_eq!(
                store.request_status(key, [1; 32]).unwrap(),
                RequestStatus::Unknown
            );
        }
    }
}

#[test]
fn command_cuts_keep_missing_admitted_rows_as_corruption() {
    let world = World::build();
    // For `heights`, one member, then two of which neither covers the other and
    // two of which one does, with either row missing.
    let maxima = |of: &[&'static str]| ("heights", of[0], of.to_vec());
    let cases = [
        ("reach_L_op", "g1", vec![]),
        ("reach_R_op", "g1", vec![]),
        maxima(&["g1"]),
        maxima(&["t0", "m1"]),
        maxima(&["m1", "t0"]),
        maxima(&["c0", "t0"]),
        maxima(&["t0", "c0"]),
    ];
    for ((table, id, members), command_cut) in cases
        .iter()
        .flat_map(|case| [(case.clone(), false), (case.clone(), true)])
    {
        let id = world.id(id);
        let (_db, mut store) = Database::create();
        deliver(&mut store, &world, &["g1", "c0", "t0", "m1"]);
        store.test_edit_raw_row(table, &id.0, None).unwrap();
        let frontier = members.iter().map(|name| world.id(name)).collect();
        let result = if command_cut {
            store
                .settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
                    match table {
                        "reach_L_op" => {
                            cut.covers_l(id, id)?;
                        }
                        "reach_R_op" => {
                            cut.covers_r(id, id)?;
                        }
                        _ => {
                            cut.maximal_l(&frontier)?;
                        }
                    }
                    Ok(Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
                })
                .map(|_| ())
        } else {
            store.reader().at_cut(|cut| {
                match table {
                    "reach_L_op" => {
                        cut.covers_l(id, id)?;
                    }
                    "reach_R_op" => {
                        cut.covers_r(id, id)?;
                    }
                    _ => {
                        cut.maximal_l(&frontier)?;
                    }
                }
                Ok(())
            })
        };
        assert!(
            matches!(result, Err(StoreError::StoreCorrupt(reason)) if reason == table),
            "{table}, CommandCut={command_cut}: {result:?}"
        );
        assert!(matches!(store.initialized(), Err(StoreError::StoreStopped)));
    }
}

#[test]
fn command_cut_materializations_and_previews_count_separately() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "g2", "c0", "t0", "k1", "m1"]);
    let text_undo = undo(world.get("t0"), 2211);
    let tree_undo = undo(world.get("m1"), 2212);
    let refused_undo = {
        let mut op = undo(world.get("t0"), 2218).op;
        op.payload = Payload::Undo {
            target: IntentKey {
                author: op.author,
                intent: IntentId::from_u64(2219),
            },
        };
        signed(op, "D1")
    };
    let doc = node(&world, "c0");
    store.set_a3_counting(true);
    let before = tables(&store);
    store
        .settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
            let mut text = cut
                .text_view(doc, &[world.id("k1")].into_iter().collect(), BranchId::MAIN)?
                .unwrap();
            let mut tree = cut
                .tree_view(&[world.id("m1")].into_iter().collect(), BranchId::MAIN)?
                .unwrap();
            assert_eq!(text.text(), "ab");
            assert_eq!(tree.nodes().len(), 2);
            let replay = cut.reads();
            assert_eq!(
                (
                    replay.materializations,
                    replay.previews,
                    replay.scanned,
                    replay.fed,
                    replay.membership
                ),
                (2, 0, 4, 3, 4)
            );
            assert!(
                cut.preview_text(&mut text, refused_undo.id, &refused_undo.op)?
                    .is_err()
            );
            assert_eq!(text.text(), "ab");
            assert_eq!(
                cut.preview_text(&mut text, text_undo.id, &text_undo.op)?,
                Ok(())
            );
            assert_eq!(
                cut.preview_tree(&mut tree, tree_undo.id, &tree_undo.op)?,
                Ok(())
            );
            assert_eq!(text.text(), "");
            assert_eq!(tree.nodes().keys().copied().collect::<Vec<_>>(), [doc]);
            let reads = cut.reads();
            assert_eq!(reads.previews, 3);
            assert_eq!(
                reads,
                deve_ledger::store::CommandReads {
                    previews: 3,
                    ..replay
                }
            );
            Ok(Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
        })
        .unwrap();
    let reads = store.command_reads();
    assert_eq!(
        (
            reads.materializations,
            reads.previews,
            reads.scanned,
            reads.fed,
            reads.membership
        ),
        (2, 3, 4, 3, 4)
    );
    // Only the two historical loads belong here. All three previews judge
    // candidates, including the one refused before the successful edits.
    let mut counted = store.take_a3_counters();
    let loads = std::mem::take(&mut counted.view_replay.command_load);
    assert_eq!(
        loads,
        deve_ledger::store::ViewBatchCounts {
            completed: 2,
            fed: 3,
            ..Default::default()
        }
    );
    assert_eq!(counted, Default::default());
    assert_eq!(tables(&store), before);
}

/// A preview judges, so it asks who created a move's nodes; a load does not.
/// Both charge the same.
#[test]
fn command_previewed_tree_charges_as_a_loaded_one() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "c0", "m1"]);
    let mut op = world.get("m1").op.clone();
    op.intent = IntentId::from_u64(2220);
    op.parents = [world.id("m1")].into_iter().collect();
    op.payload = Payload::Move(TreeMove {
        child: NodeRef::Existing(node(&world, "c0")),
        new_parent: NodeId::TRASH,
        name: "moved".into(),
    });
    let ops = [signed(op, "D1"), undo(world.get("m1"), 2221)];
    let mut previewed = vec![];
    store
        .settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
            for op in &ops {
                let mut tree = cut
                    .tree_view(&[world.id("m1")].into_iter().collect(), BranchId::MAIN)?
                    .unwrap();
                assert_eq!(cut.preview_tree(&mut tree, op.id, &op.op)?, Ok(()));
                previewed.push(tree.charge());
            }
            Ok(Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
        })
        .unwrap();
    for (op, previewed) in ops.iter().zip(previewed) {
        store.deliver(&frame(op), CLOCK).unwrap();
        let heads = [op.id].into_iter().collect();
        let view = store.reader().tree_view(&heads, BranchId::MAIN).unwrap();
        assert_eq!(view.unwrap().0.charge(), previewed);
    }
}

fn undo(source: &Signed, intent: u64) -> Signed {
    let mut op = source.op.clone();
    op.intent = IntentId::from_u64(intent);
    op.parents = [source.id].into_iter().collect();
    op.auth_deps = Frontier::default();
    op.payload = Payload::Undo {
        target: IntentKey {
            author: source.op.author,
            intent: source.op.intent,
        },
    };
    signed(op, "D1")
}

#[test]
fn command_cut_previews_refuse_wrong_scope() {
    let world = World::build();
    let (db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "g2", "c0", "t0", "m1"]);
    let doc = node(&world, "c0");
    let before = tables(&store);
    let answer = store.settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
        let mut text = cut
            .text_view(doc, &[world.id("t0")].into_iter().collect(), BranchId::MAIN)?
            .unwrap();
        let mut tree = cut
            .tree_view(&[world.id("m1")].into_iter().collect(), BranchId::MAIN)?
            .unwrap();
        let other_doc = world.get("tm");
        assert!(
            matches!(
                cut.preview_text(&mut text, other_doc.id, &other_doc.op),
                Err(StoreError::StoreCorrupt("text preview scope"))
            ),
            "text preview must refuse another document"
        );
        let proposal = world.get("k1");
        let result = cut.preview_text(&mut text, proposal.id, &proposal.op);
        assert!(
            matches!(result, Err(StoreError::StoreCorrupt("text preview scope"))),
            "text preview must refuse an invisible branch: {result:?}"
        );
        let mut other_branch = undo(world.get("m1"), 2213).op;
        other_branch.branch = branch("B");
        let other_branch = signed(other_branch, "D1");
        let result = cut.preview_tree(&mut tree, other_branch.id, &other_branch.op);
        assert!(matches!(
            result,
            Err(StoreError::StoreCorrupt("tree preview scope"))
        ));
        assert_eq!(cut.reads().previews, 3);
        result.map(|_| Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
    });
    assert!(matches!(
        answer,
        Err(StoreError::StoreCorrupt("tree preview scope"))
    ));
    assert!(matches!(store.initialized(), Err(StoreError::StoreStopped)));
    store = db.restart(store);
    assert_eq!(tables(&store), before);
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
    let (result, holds) = count_capacity_holds(|| {
        with_command_parked(parked.id, || {
            command(&mut store, 1, Prepared::Plan { plan, detail })
        })
    });
    let reason = if case == "hold" {
        assert_eq!(holds, 1, "the parked dependency must be held in the trial");
        "command parked behind terminal judgment"
    } else {
        "command parked with admitted dependencies"
    };
    assert!(
        matches!(result, Err(StoreError::StoreCorrupt(actual)) if actual == reason),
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
fn command_prepared_codes_out_of_place_stop() {
    let world = World::build();
    for (prepared, reason) in [
        (
            Prepared::<Plan<'_>>::Unrecorded(Code::NotInitialized),
            "code outside command environment refusals",
        ),
        (
            Prepared::Unrecorded(Code::RequestConflict),
            "code outside command environment refusals",
        ),
        (
            Prepared::Unrecorded(Code::InitLedgerNotEmpty),
            "code outside command environment refusals",
        ),
        (
            Prepared::Unrecorded(Code::UnknownAnchor),
            "code outside command environment refusals",
        ),
        (
            Prepared::Unrecorded(Code::OutOfRange),
            "code outside command environment refusals",
        ),
        (
            Prepared::Refused {
                code: Code::ClockUnavailable,
                detail: Detail::None.into(),
            },
            "unrecorded code as command refusal",
        ),
    ] {
        let (db, mut store) = Database::create();
        deliver(&mut store, &world, &["g1", "c0"]);
        let before = tables(&store);
        let answer = command(&mut store, 1, prepared);
        assert!(
            matches!(answer, Err(StoreError::StoreCorrupt(got)) if got == reason),
            "{reason}: {answer:?}"
        );
        assert!(matches!(store.initialized(), Err(StoreError::StoreStopped)));
        store = db.restart(store);
        assert_eq!(tables(&store), before, "{reason}");
    }
}

#[test]
fn command_hold_without_rejection_is_reported() {
    hold_without_rejection(false);
}

#[test]
fn command_first_of_two_holds_is_reported() {
    hold_without_rejection(true);
}

#[test]
fn command_hold_after_admitted_op_is_reported_at_its_index() {
    let world = World::build();
    let (_db, mut store) = Database::with(Options {
        limits: Limits::uniform(6),
        ..Options::default()
    });
    deliver(&mut store, &world, &["g1", "c0", "m1"]);
    let small = text_op(&world, "c0", insert(0, "x"), &[], &[world.id("c0")], 2216);
    let big = text_op(
        &world,
        "m1",
        insert(0, "123456"),
        &[],
        &[world.id("m1")],
        2217,
    );
    let frames = [&small, &big];
    let before = tables(&store);
    let (answer, holds) =
        count_capacity_holds(|| command(&mut store, 1, prepare_plan(&frames, &Cell::new(0))));
    assert_eq!(holds, 1, "only the second built op is held");
    verify_rejection(
        answer.unwrap(),
        "CapacityExceeded",
        Some(Failing {
            index: 1,
            op: Some(big.id),
        }),
    );
    assert_only_requests(&before, &tables(&store));
}

fn hold_without_rejection(two: bool) {
    let world = World::build();
    let (_db, mut store) = Database::with(Options {
        limits: Limits::uniform(6),
        ..Options::default()
    });
    deliver(&mut store, &world, &["g1", "c0", "m1"]);
    let first = text_op(
        &world,
        "m1",
        insert(0, "123456"),
        &[],
        &[world.id("m1")],
        2214,
    );
    let second = text_op(
        &world,
        "c0",
        insert(0, "abcdef"),
        &[],
        &[world.id("c0")],
        2215,
    );
    let frames = [&first, &second];
    let frames = &frames[..if two { 2 } else { 1 }];
    let before = tables(&store);
    let (answer, holds) =
        count_capacity_holds(|| command(&mut store, 1, prepare_plan(frames, &Cell::new(0))));
    assert_eq!(
        holds,
        frames.len(),
        "each built op must be held in the trial"
    );
    verify_rejection(
        answer.unwrap(),
        "CapacityExceeded",
        Some(Failing {
            index: 0,
            op: Some(first.id),
        }),
    );
    assert_only_requests(&before, &tables(&store));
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
    let (answer, holds) =
        count_capacity_holds(|| command(&mut store, 1, prepare_plan(&frames, &Cell::new(0))));
    assert_eq!(holds, 1, "the earlier text op must be held in the trial");
    verify_rejection(
        answer.unwrap(),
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
fn command_rechecks_the_planned_id_before_signing() {
    struct Changing<'a>(&'a World, Cell<bool>);
    impl FramePlan for Changing<'_> {
        fn frame_count(&self) -> usize {
            1
        }
        fn body(&self, _: usize) -> Result<Op> {
            let mut op = self.0.get("c0").op.clone();
            if self.1.replace(true) {
                op.intent = IntentId::from_u64(999);
            }
            Ok(op)
        }
        fn sign(&mut self, _: usize, _: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError> {
            panic!("a changed body must never be signed")
        }
    }
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1"]);
    let result = store.settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |_| {
        Ok(Prepared::Plan {
            plan: Changing(&world, Cell::new(false)),
            detail: Detail::None.into(),
        })
    });
    assert!(matches!(
        result,
        Err(StoreError::StoreCorrupt("command plan changed body"))
    ));
}

#[test]
fn command_grant_reuse_is_local_to_the_trial_and_absent_for_signed_entries() {
    let world = World::build();
    let ops = [world.get("c0"), world.get("t0")];
    let (_db, mut store) = Database::create();
    let (_other, mut control) = Database::create();
    for s in [&mut store, &mut control] {
        s.set_shadow_oracle(false);
        deliver(s, &world, &["g1"]);
    }
    let (answer, trial) =
        with_hook_counts(|| command(&mut store, 1, prepare_plan(&ops, &Cell::new(0))).unwrap());
    let [a, b] = ops.map(frame);
    let (single, delivery) = with_hook_counts(|| entry(&mut control, request("D1", 1), &[&a, &b]));
    let receipt = command_receipt(answer);
    assert_eq!(receipt.state, ReceiptState::Committed);
    assert_eq!(receipt.inline_ops, committed(single).inline_ops);
    assert_eq!(trial.stored_grants, 1);
    assert_eq!(delivery.stored_grants, 2);
    let (next, fresh) = with_hook_counts(|| {
        command(
            &mut store,
            2,
            prepare_plan(&[world.get("tX")], &Cell::new(0)),
        )
        .unwrap()
    });
    assert_eq!(command_receipt(next).state, ReceiptState::Committed);
    assert_eq!(fresh.stored_grants, 1);
}

#[test]
fn command_grant_is_read_again_after_restore_and_checked_for_corruption() {
    let world = World::build();
    let mut truncated = frame(world.get("g1"));
    truncated.pop();
    for (wire, reason) in [
        (truncated, "kept frame"),
        (frame(world.get("g2")), "kept OpId"),
    ] {
        let (_db, mut store) = Database::create();
        store.set_shadow_oracle(false);
        deliver(&mut store, &world, &["g1"]);
        let frames = [world.get("c0"), world.get("t0")];
        let calls = Cell::new(0);
        let Prepared::Plan { mut plan, detail } = prepare_plan(&frames, &calls) else {
            unreachable!()
        };
        plan.fail = Some((1, DeviceSignError::SignRefused));
        assert_eq!(
            command(&mut store, 1, Prepared::Plan { plan, detail }).unwrap(),
            CommandSettlement::SignerFailed(DeviceSignError::SignRefused)
        );
        assert_eq!(store.state(&frames[0].id).unwrap(), None);
        // Same handle, request, grant ID and plan. The synthetic preparation
        // never reads the grant. Only stage 10 can detect this change.
        store.test_write_log(Target::Repository, 0, &wire).unwrap();
        let retry = command(&mut store, 1, prepare_plan(&frames, &calls));
        assert!(
            matches!(retry, Err(StoreError::StoreCorrupt(found)) if found == reason),
            "{retry:?}"
        );
        assert_eq!(calls.get(), 3);
    }
}

#[test]
fn command_grant_is_keyed_and_revocation_is_checked_again() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "g2", "c0", "t0"]);
    // Two distinct signers and grants in a synthetic plan.
    let mixed = [world.get("tX"), world.get("k1")];
    let got = command_receipt(command(&mut store, 1, prepare_plan(&mixed, &Cell::new(0))).unwrap());
    assert_eq!(got.state, ReceiptState::Committed);
    // First use of g2 succeeds, then the revocation enters the next op's past.
    let mut first = world.get("k1").op.clone();
    first.parents = [world.id("k1")].into();
    first.auth_deps = Frontier::root();
    let first = signed(first, "K");
    let mut last = first.op.clone();
    last.parents = [first.id].into();
    last.auth_deps = [world.id("r1")].into();
    let last = signed(last, "K");
    let frames = [&first, world.get("r1"), &last];
    verify_rejection(
        command(&mut store, 2, prepare_plan(&frames, &Cell::new(0))).unwrap(),
        Code::UnauthorizedRevoked.name(),
        Some(Failing {
            index: 2,
            op: Some(last.id),
        }),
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
    let options = Options {
        replica_budget: 100_000,
        ..Options::default()
    };
    let (db, mut store) = Database::with(options);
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
    store.close().unwrap();
    store = Store::open(&db.0, repo("R1"), options, CLOCK).unwrap();
    assert_eq!(tables(&store), before);
    let doc = node(&world, "c0");
    assert!(store.test_hot().is_empty());
    trace.borrow_mut().clear();
    let events = Rc::clone(&trace);
    let answer = with_crash_observer(
        move |event| events.borrow_mut().push(event),
        false,
        || {
            command(
                &mut store,
                5,
                prepare_plan(&[world.get("t0")], &Cell::new(0)),
            )
        },
    )
    .unwrap();
    assert_eq!(command_receipt(answer).state, ReceiptState::Committed);
    let trace = trace.borrow();
    let committed = trace
        .iter()
        .position(|e| matches!(e, CrashEvent::Committed(_)))
        .unwrap();
    let published = trace
        .iter()
        .position(|e| {
            matches!(
                e,
                CrashEvent::Barrier {
                    site: "command_hot",
                    phase: "publish",
                    ..
                }
            )
        })
        .unwrap();
    assert!(committed < published);
    assert!(store.test_hot().iter().any(|(id, _)| *id == doc));
    store.test_check_hot().unwrap();
}

/// The maxima against closures kept here, over random subsets of a history of
/// two documents whose ops also name each other's through `auth_deps`.
#[test]
fn maxima_of_random_sets_match_explicit_closures() {
    let world = World::build();
    let (_db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1", "c0", "m1"]);
    let docs = ["c0", "m1"];
    let mut rng = Rng::new(0x6d61_7869_6d61);
    // Every op with the indices of its closure; the two creations come first.
    let mut ids: Vec<OpId> = docs.map(|d| world.id(d)).to_vec();
    let m1 = &world.get("m1").op;
    let below = |of: &Op| of.parents.contains(&ids[0]) || of.auth_deps.contains(&ids[0]);
    let mut past: Vec<BTreeSet<usize>> = vec![[0].into(), [1].into()];
    if below(m1) {
        past[1].insert(0);
    }
    let mut of_doc: [Vec<usize>; 2] = Default::default();
    for n in 0..60 {
        let d = rng.below(2);
        let parent = (!of_doc[d].is_empty()).then(|| of_doc[d][rng.below(of_doc[d].len())]);
        let mut deps = BTreeSet::from([d]);
        if rng.below(2) == 0 && !of_doc[1 - d].is_empty() {
            deps.insert(of_doc[1 - d][rng.below(of_doc[1 - d].len())]);
        }
        let known = |i: usize| parent.is_some_and(|p| past[p].contains(&i));
        let above = |i: usize| deps.iter().any(|&j| j != i && past[j].contains(&i));
        let deps: Vec<usize> = deps
            .iter()
            .copied()
            .filter(|&i| !known(i) && !above(i))
            .collect();
        let op = text_op(
            &world,
            docs[d],
            insert(0, "x"),
            &parent.map(|p| ids[p]).into_iter().collect::<Vec<_>>(),
            &deps.iter().map(|&i| ids[i]).collect::<Vec<_>>(),
            3000 + n,
        );
        let answer = store.deliver(&frame(&op), CLOCK).unwrap();
        assert_eq!(answer, Response::New(State::Admitted), "op {n}");
        let mut closure = BTreeSet::from([ids.len()]);
        for i in deps.into_iter().chain(parent) {
            closure.extend(&past[i]);
        }
        of_doc[d].push(ids.len());
        ids.push(op.id);
        past.push(closure);
    }
    let sets: Vec<BTreeSet<usize>> = (0..600)
        .map(|i| {
            (0..1 + rng.below(if i % 3 == 0 { 60 } else { 9 }))
                .map(|_| rng.below(ids.len()))
                .collect()
        })
        .collect();
    let named = |set: &BTreeSet<usize>| set.iter().map(|&i| ids[i]).collect::<Frontier>();
    let maxima = |set: &BTreeSet<usize>| {
        let mut top = set.clone();
        top.retain(|&i| !set.iter().any(|&j| j != i && past[j].contains(&i)));
        top
    };
    store
        .reader()
        .at_cut(|cut| {
            for set in &sets {
                assert_eq!(cut.maximal_l(&named(set))?, Some(named(&maxima(set))));
            }
            Ok(())
        })
        .unwrap();
    store
        .settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
            for set in &sets {
                assert_eq!(cut.maximal_l(&named(set))?, Some(named(&maxima(set))));
            }
            Ok(Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
        })
        .unwrap();
}

/// The rows a stopped store left.
fn reopened(db: &Database, store: Store) -> TableSnapshot {
    drop(store);
    tables(&Store::open(&db.0, repo("R1"), Options::default(), CLOCK).unwrap())
}

/// A plan whose second body cannot be read once its first frame is in: a
/// storage error after the trial has written.
struct Torn<'a> {
    plan: Plan<'a>,
    reads: Cell<usize>,
}

impl FramePlan for Torn<'_> {
    fn frame_count(&self) -> usize {
        self.plan.frame_count()
    }

    fn body(&self, index: usize) -> Result<Op> {
        if index == 1 && self.reads.replace(self.reads.get() + 1) > 0 {
            return Err(StoreError::StoreCorrupt("torn plan"));
        }
        self.plan.body(index)
    }

    fn sign(
        &mut self,
        index: usize,
        body: &[u8],
    ) -> std::result::Result<[u8; 64], DeviceSignError> {
        self.plan.sign(index, body)
    }
}

/// How one settlement with a failing restoration ended: the answer, how many
/// fault points it passed, and how many ops its trial had applied. The handle
/// is stopped before it is dropped, and no row is left.
struct Settled {
    answer: Result<CommandSettlement>,
    checks: u64,
    applied: usize,
}

fn settle_with_restoration(
    delivered: &[&str],
    point: SettlementFault,
    corrupt_alias: bool,
    run: impl FnOnce(&mut Store) -> Result<CommandSettlement>,
) -> Settled {
    let world = World::build();
    let (db, mut store) = Database::create();
    deliver(&mut store, &world, delivered);
    if corrupt_alias {
        store
            .test_edit_raw_row("aliases", b"name", Some(&[0xff]))
            .unwrap();
    }
    let before = tables(&store);
    let reader = store.reader();
    store.fail_settlement_at(point);
    let applied = Rc::new(Cell::new(0));
    let seen = Rc::clone(&applied);
    let (answer, counts) = with_crash_observer(
        move |event| {
            if matches!(
                event,
                CrashEvent::Barrier {
                    site: "trial_apply",
                    phase: "after",
                    ..
                }
            ) {
                seen.set(seen.get() + 1);
            }
        },
        false,
        || with_hook_counts(|| run(&mut store)),
    );
    assert!(matches!(
        reader.initialized(),
        Err(StoreError::StoreStopped)
    ));
    let later = store.deliver(&frame(world.get("t0")), CLOCK);
    assert!(matches!(later, Err(StoreError::StoreStopped)), "{later:?}");
    drop(reader);
    assert_eq!(reopened(&db, store), before, "{point:?}");
    Settled {
        answer,
        checks: counts.fault_check,
        applied: applied.get(),
    }
}

/// A storage error of the preparation or of the trial is the one that stops the
/// host: the restoration is still tried, and its failure does not replace the
/// error. After an ordinary judgment, a signer's failure among them, the failed
/// restoration is the error. Neither leaves a row.
#[test]
fn a_failed_restoration_does_not_replace_the_storage_error_before_it() {
    let world = World::build();
    let t0 = world.get("t0");
    let frames = [t0, t0];
    let count = Cell::new(0);
    let plan = |fail| Plan {
        frames: &frames,
        fail,
        forge: None,
        count: &count,
    };
    // The restoration passes one fault point before it and one after it.
    for (point, checks) in [
        (SettlementFault::BeforeRestore, 1),
        (SettlementFault::AfterRestore, 2),
    ] {
        // Found while the command is prepared: by the store, and by the disk.
        let found = settle_with_restoration(&["g1"], point, true, |store| {
            store.settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
                cut.alias("name")?;
                Ok(Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
            })
        });
        assert!(
            matches!(
                found.answer,
                Err(StoreError::StoreCorrupt("record version"))
            ),
            "{point:?} {:?}",
            found.answer
        );
        assert_eq!(found.checks, checks, "{point:?}");

        let found = settle_with_restoration(&["g1"], point, false, |store| {
            store.settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |_| {
                Err::<Prepared<Plan<'_>>, _>(std::io::Error::other("the disk").into())
            })
        });
        assert!(
            matches!(&found.answer, Err(StoreError::Io(e)) if e.to_string() == "the disk"),
            "{point:?} {:?}",
            found.answer
        );
        assert_eq!(found.checks, checks, "{point:?}");

        // Found once the trial has written.
        let found = settle_with_restoration(&["g1", "c0"], point, false, |store| {
            let prepared = Prepared::Plan {
                plan: Torn {
                    plan: plan(None),
                    reads: Cell::new(0),
                },
                detail: Detail::None.into(),
            };
            store.settle_command(request("D1", 2), repo("R1"), [2; 32], CLOCK, |_| {
                Ok(prepared)
            })
        });
        assert!(
            matches!(found.answer, Err(StoreError::StoreCorrupt("torn plan"))),
            "{point:?} {:?}",
            found.answer
        );
        assert_eq!((found.checks, found.applied), (checks, 1), "{point:?}");

        // Ordinary judgments: the restoration's own failure is the error.
        let refused = settle_with_restoration(&["g1"], point, false, |store| {
            let refused = Prepared::Refused {
                code: Code::OutOfRange,
                detail: Detail::None.into(),
            };
            command(store, 3, refused)
        });
        let unsigned = settle_with_restoration(&["g1", "c0"], point, false, |store| {
            let prepared = Prepared::Plan {
                plan: plan(Some((0, DeviceSignError::SignRefused))),
                detail: Detail::None.into(),
            };
            command(store, 4, prepared)
        });
        for found in [refused, unsigned] {
            assert!(
                matches!(found.answer, Err(StoreError::InjectedSettlementFault(at)) if at == point),
                "{point:?} {:?}",
                found.answer
            );
            assert_eq!(found.checks, checks, "{point:?}");
        }
    }
}

/// Corruption that redb finds in a commit stops the store, as corruption this
/// crate finds does. Nothing of the command is kept.
#[test]
fn corruption_redb_finds_stops_a_commit() {
    let world = World::build();
    let (db, mut store) = Database::create();
    deliver(&mut store, &world, &["g1"]);
    let before = tables(&store);
    store.fail_settlement_at(SettlementFault::CorruptCommit);
    let refused = Prepared::Refused {
        code: Code::OutOfRange,
        detail: Detail::None.into(),
    };
    let found = command(&mut store, 1, refused).unwrap_err();
    assert!(matches!(found, StoreError::Commit(_)), "{found:?}");
    assert_eq!(found.class(), ErrorClass::Corrupt);
    let later = store.deliver(&frame(world.get("c0")), CLOCK);
    assert!(matches!(later, Err(StoreError::StoreStopped)), "{later:?}");
    assert_eq!(reopened(&db, store), before);
}
