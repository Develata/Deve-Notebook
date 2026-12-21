use super::*;
use deve_ledger::store::{ReadCut, test_set_frontier_budget, with_hook_counts};
use proptest::prelude::*;

const LIMITS: [usize; 3] = [0, 4096, usize::MAX];

fn admit(store: &mut Store, s: &Signed) {
    assert_eq!(
        store.deliver(&frame(s), CLOCK).unwrap(),
        Response::New(State::Admitted)
    );
}

// Independent reflexive closure, using only signed operation bodies.
fn closure(cut: &ReadCut<'_>, f: &Frontier, replay: bool) -> BTreeSet<OpId> {
    let mut seen = BTreeSet::new();
    let mut work: Vec<_> = f.iter().copied().collect();
    while let Some(id) = work.pop() {
        if seen.insert(id) {
            let op = cut.op(id).unwrap().unwrap();
            work.extend(op.parents.iter().copied());
            if !replay {
                work.extend(op.auth_deps.iter().copied());
            }
        }
    }
    seen
}

fn nodes(store: &Store, base: &Frontier, replay: bool) -> usize {
    use std::collections::HashMap;
    let prefix = if replay { "reach_R" } else { "reach_L" };
    let number = |v: &[u8], i: usize| u64::from_be_bytes(v[i..i + 8].try_into().unwrap());
    let mut pending: Vec<_> = store
        .table_rows(&format!("{prefix}_op"))
        .unwrap()
        .into_iter()
        .filter(|(k, v)| base.contains(&OpId(k.as_slice().try_into().unwrap())) && v[17] == 1)
        .map(|(_, v)| number(&v, 18))
        .collect();
    let table: HashMap<_, _> = store
        .table_rows(&format!("{prefix}_node"))
        .unwrap()
        .into_iter()
        .map(|(k, v)| (number(&k, 0), v))
        .collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        let v = &table[&id];
        if seen.insert(id) && v[1] == 2 {
            pending.extend([number(v, 11), number(v, 19)]);
        }
    }
    seen.len()
}

fn check(store: &Store, w: &World, f: &Frontier, ids: &[OpId]) {
    let counts = [nodes(store, f, false), nodes(store, f, true)];
    store
        .reader()
        .at_cut(|cut| {
            let mut event = w.get("tX").op.clone();
            event.parents = f.clone();
            let l = closure(&cut, f, false);
            let r = closure(&cut, f, true);
            for budget in LIMITS {
                test_set_frontier_budget(budget);
                let mut lazy = cut.frontier_l(f);
                for (replay, expected) in [(false, &l), (true, &r)] {
                    let mut q = cut.test_frontier(f, replay)?;
                    let work = q.work();
                    if budget == usize::MAX {
                        assert_eq!(
                            (work.map_op_rows, work.map_node_rows),
                            (f.len() as u64, counts[usize::from(replay)] as u64)
                        );
                    }
                    for &id in ids {
                        let old = f.iter().any(|&head| {
                            if replay {
                                cut.covers_r(head, id)
                            } else {
                                cut.covers_l(head, id)
                            }
                            .unwrap()
                                == Some(true)
                        });
                        assert_eq!(old, expected.contains(&id));
                        assert_eq!(q.contains(id)?, Some(old));
                        if !replay {
                            assert_eq!(lazy.contains(id)?, Some(old));
                        }
                    }
                    assert_eq!(q.contains(OpId([255; 32]))?, None);
                }
                assert_eq!(
                    cut.test_replay(OpId([1; 32]), &event, ids)?,
                    ids.iter().map(|id| r.contains(id)).collect::<Vec<_>>()
                );
                assert!(matches!(
                    cut.test_replay(OpId([1; 32]), &event, &[OpId([255; 32])]),
                    Err(StoreError::StoreCorrupt("replay candidate"))
                ));
            }
            Ok(())
        })
        .unwrap();
}

fn shuffled(w: &World, store: &mut Store, seed: &[u8]) -> (Vec<OpId>, Frontier) {
    deliver(store, w, &["g1", "c0", "t0"]);
    let mut ids = vec![w.id("t0")];
    for (i, &n) in seed.iter().enumerate() {
        let parent = ids[n as usize % ids.len()];
        let other = ids[(n as usize / 8) % ids.len()];
        let mut parents = vec![parent];
        let mut auth = Vec::new();
        if other != parent {
            if n & 1 == 0 {
                parents.push(other);
            } else {
                auth.push(other);
            }
        }
        let op = text_op(w, "c0", insert(0, "x"), &parents, &auth, 7900 + i as u64);
        admit(store, &op);
        ids.push(op.id);
    }
    let f = ids.iter().rev().take(4).copied().collect();
    (ids, f)
}

#[test]
fn both_indexes_and_lifetime() {
    let (db, mut store) = Database::create();
    let w = World::build();
    let (ids, f) = shuffled(
        &w,
        &mut store,
        &[0, 0, 0, 0, 4, 12, 18, 39, 44, 25, 34, 55, 76, 80, 37, 48],
    );
    check(&store, &w, &f, &ids);
    let mut store = db.restart(store);
    check(&store, &w, &f, &ids);
    store.rebuild_derived().unwrap();
    check(&store, &w, &f, &ids);
    store.test_rebuild_derived_reverse_ready().unwrap();
    check(&store, &w, &f, &ids);
    store.close().unwrap();
    Store::recover_derived(&db.0, repo("R1"), Options::default()).unwrap();
    let store = Store::open(&db.0, repo("R1"), Options::default(), CLOCK).unwrap();
    check(&store, &w, &f, &ids);
}

#[test]
fn wide_strict_l_and_r() {
    let (_db, mut store) = Database::create();
    let w = World::build();
    deliver(&mut store, &w, &["g1", "c0", "t0"]);
    let mut peers = Vec::new();
    for i in 0..66 {
        let op = text_op(&w, "c0", insert(0, "x"), &[w.id("t0")], &[], 8900 + i);
        admit(&mut store, &op);
        peers.push(op.id);
    }
    let merge = text_op(&w, "c0", insert(0, "x"), &peers[..2], &peers[2..4], 9001);
    admit(&mut store, &merge);
    let level: Frontier = peers.iter().copied().collect();
    let f: Frontier = peers
        .iter()
        .copied()
        .chain([merge.id, w.id("t0")])
        .collect();
    let want = |n: usize| {
        peers[n..]
            .iter()
            .copied()
            .chain([merge.id])
            .collect::<Frontier>()
    };
    let count = nodes(&store, &f, false);
    for budget in [0, 8192, usize::MAX] {
        test_set_frontier_budget(budget);
        store
            .reader()
            .at_cut(|cut| {
                let (answer, c) = with_hook_counts(|| cut.maximal_l(&level));
                assert_eq!(answer?, Some(level.clone()));
                assert_eq!((c.reach_rows, c.reach_nodes), (0, 0));
                let (answer, c) = with_hook_counts(|| cut.maximal_l(&f));
                assert_eq!(answer?, Some(want(4)));
                if budget == usize::MAX {
                    assert_eq!((c.reach_rows, c.reach_nodes), (68, count as u64));
                }
                Ok(())
            })
            .unwrap();
        store
            .settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
                assert_eq!(cut.maximal_r(&f)?, Some(want(2)));
                assert_eq!(cut.maximal_l(&f)?, Some(want(4)));
                Ok(Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
            })
            .unwrap();
    }
    let mut rng = super::Rng::new(0xd78);
    for table in [
        "heights",
        "reach_L_op",
        "reach_R_op",
        "reach_L_node",
        "reach_R_node",
    ] {
        let rows = store.table_rows(table).unwrap();
        let (key, value) = &rows[rng.below(rows.len())];
        store.test_edit_raw_row(table, key, None).unwrap();
        store
            .settle_command(request("D1", 1), repo("R1"), [1; 32], CLOCK, |cut| {
                test_set_frontier_budget(0);
                let old_l = cut.maximal_l(&f);
                let old_r = cut.maximal_r(&f);
                let old_control = cut.control_membership_l(&level, 0)(w.id("t0"));
                let old_member = cut.frontier_l(&level).contains(w.id("t0"));
                for budget in [0, 8192, usize::MAX] {
                    test_set_frontier_budget(budget);
                    allowed(&Some(want(4)), &old_l, cut.maximal_l(&f));
                    allowed(&Some(want(2)), &old_r, cut.maximal_r(&f));
                    allowed(
                        &true,
                        &old_control,
                        cut.control_membership_l(&level, 0)(w.id("t0")),
                    );
                    allowed(
                        &Some(true),
                        &old_member,
                        cut.frontier_l(&level).contains(w.id("t0")),
                    );
                }
                Ok(Prepared::<Plan<'_>>::Unrecorded(Code::ClockUnavailable))
            })
            .unwrap();
        store.test_edit_raw_row(table, key, Some(value)).unwrap();
    }
}

#[test]
fn empty_root_and_build_only_fault() {
    let (_db, mut store) = Database::create();
    let w = World::build();
    deliver(&mut store, &w, &["g1", "c0", "t0"]);
    let g = w.id("g1");
    let c = w.id("c0");
    let t = w.id("t0");
    store
        .reader()
        .at_cut(|cut| {
            let empty = cut.test_frontier(&Frontier::root(), false)?.work();
            assert_eq!((empty.op_rows, empty.node_rows), (0, 0));
            let single = [g].into();
            let selection = cut.for_frontier_l(&single);
            assert_eq!(selection.contains_l(&single, c)?, Some(false));
            let (result, reads) = with_hook_counts(|| selection.contains_l(&single, c));
            assert_eq!(result?, Some(false));
            assert_eq!((reads.reach_rows, reads.reach_nodes), (1, 0));
            assert_eq!(selection.contains_l(&[t].into(), c)?, Some(true));
            let mut q = cut.frontier_l(&single);
            assert_eq!(q.contains(c)?, Some(false));
            let w = q.work();
            assert_eq!(
                (w.op_rows, w.node_rows, w.map_op_rows, w.size_rows),
                (3, 0, 1, 0)
            );
            Ok(())
        })
        .unwrap();
    let (_, v) = store
        .table_rows("reach_L_op")
        .unwrap()
        .into_iter()
        .find(|(k, _)| k == &t.0)
        .unwrap();
    assert_eq!(v[17], 1);
    store
        .test_edit_raw_row("reach_L_node", &v[18..26], None)
        .unwrap();
    store
        .reader()
        .at_cut(|cut| {
            let f = [t].into();
            test_set_frontier_budget(0);
            assert_eq!(
                cut.text_view(node(&w, "c0"), &f, BranchId::MAIN)?
                    .unwrap()
                    .0
                    .text(),
                "ab"
            );
            assert_eq!(cut.test_frontier(&f, false)?.contains(t)?, Some(true));
            test_set_frontier_budget(usize::MAX);
            assert!(matches!(
                cut.text_view(node(&w, "c0"), &f, BranchId::MAIN),
                Err(StoreError::StoreCorrupt("reach_L_node"))
            ));
            assert!(matches!(
                cut.test_frontier(&f, false),
                Err(StoreError::StoreCorrupt("reach_L_node"))
            ));
            Ok(())
        })
        .unwrap();
}

#[test]
fn cut_probe_order() {
    for budget in [0, 128, usize::MAX] {
        test_set_frontier_budget(budget);
        let (_db, mut store) = Database::create();
        let w = World::build();
        deliver(&mut store, &w, &["g1", "c0", "t0"]);
        let c = w.id("c0");
        let t = w.id("t0");
        let (_, v) = store
            .table_rows("reach_L_op")
            .unwrap()
            .into_iter()
            .find(|(k, _)| k == &c.0)
            .unwrap();
        store.test_edit_raw_row("reach_L_op", &t.0, None).unwrap();
        store
            .test_edit_raw_row("reach_L_node", &v[18..26], None)
            .unwrap();
        store
            .reader()
            .at_cut(|cut| {
                let f = [t].into();
                let mut q = cut.frontier_l(&f);
                assert_eq!(q.contains(OpId([255; 32]))?, None);
                assert_eq!(q.work().op_rows, 0);
                assert!(matches!(
                    q.contains(t),
                    Err(StoreError::StoreCorrupt("reach_L_op"))
                ));
                assert!(matches!(
                    cut.frontier_l(&[c].into()).contains(w.id("g1")),
                    Err(StoreError::StoreCorrupt("reach_L_node"))
                ));
                Ok(())
            })
            .unwrap();
    }
}

fn allowed<T: std::fmt::Debug + Eq>(intact: &T, old: &Result<T>, actual: Result<T>) {
    if let Ok(value) = actual {
        assert!(
            &value == intact || old.as_ref().ok() == Some(&value),
            "third answer {value:?}, intact {intact:?}, baseline {old:?}"
        );
    }
}

fn answers(cut: &ReadCut<'_>, w: &World, f: &Frontier, ids: &[OpId], budget: usize) -> Answers {
    test_set_frontier_budget(budget);
    let mut query = cut.frontier_l(f);
    let mut event = w.get("tX").op.clone();
    event.parents = f.clone();
    Answers {
        membership: ids.iter().map(|&id| query.contains(id)).collect(),
        replay: cut.test_replay(OpId([1; 32]), &event, ids),
        maxima: cut.maximal_l(f),
        text: cut
            .text_view(node(w, "c0"), f, BranchId::MAIN)
            .map(|v| v.map(|(t, _)| t.visible_runs().collect())),
        tree: cut
            .tree_view(f, BranchId::MAIN)
            .map(|v| v.map(|(t, _)| t.nodes().keys().copied().collect())),
    }
}

type Runs = Vec<(OpId, u32, u32)>;
struct Answers {
    membership: Result<Vec<Option<bool>>>,
    replay: Result<Vec<bool>>,
    maxima: Result<Option<Frontier>>,
    text: Result<Option<Runs>>,
    tree: Result<Option<Vec<deve_model::NodeId>>>,
}

impl Answers {
    fn check(&self, old: &Self, new: Self) {
        allowed(
            self.membership.as_ref().unwrap(),
            &old.membership,
            new.membership,
        );
        allowed(self.replay.as_ref().unwrap(), &old.replay, new.replay);
        allowed(self.maxima.as_ref().unwrap(), &old.maxima, new.maxima);
        allowed(self.text.as_ref().unwrap(), &old.text, new.text);
        allowed(self.tree.as_ref().unwrap(), &old.tree, new.tree);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]
    #[test]
    fn admitted_dags_and_deleted_rows(seed in prop::collection::vec(any::<u8>(),10..20),pick in any::<usize>()){
        let (_dir,mut store)=Database::create();
        let w=World::build();
        let (ids,f)=shuffled(&w,&mut store,&seed);
        check(&store,&w,&f,&ids);
        let intact=store.reader().at_cut(|cut|{
            let intact=answers(&cut,&w,&f,&ids,0);
            for budget in [320,usize::MAX]{
                let got=answers(&cut,&w,&f,&ids,budget);
                assert_eq!(got.membership.as_ref().unwrap(),intact.membership.as_ref().unwrap());
                assert_eq!(got.replay.as_ref().unwrap(),intact.replay.as_ref().unwrap());
                assert_eq!(got.maxima.as_ref().unwrap(),intact.maxima.as_ref().unwrap());
                assert_eq!(got.text.as_ref().unwrap(),intact.text.as_ref().unwrap());
                assert_eq!(got.tree.as_ref().unwrap(),intact.tree.as_ref().unwrap());
            }
            Ok(intact)
        }).unwrap();
        for table in ["ops","reach_L_op","reach_R_op","reach_L_node","reach_R_node","heights","dag_log"] {
            let rows=store.table_rows(table).unwrap();
            if rows.is_empty(){continue;}
            let (key,value)=&rows[pick%rows.len()];
            store.test_edit_raw_row(table,key,None).unwrap();
            store.reader().at_cut(|cut|{
                let old=answers(&cut,&w,&f,&ids,0);
                for budget in [0,320,usize::MAX]{
                    intact.check(&old,answers(&cut,&w,&f,&ids,budget));
                }
                Ok(())
            }).unwrap();
            store.test_edit_raw_row(table,key,Some(value)).unwrap();
        }
    }
}

#[test]
fn discarded_trial_and_next_request() {
    let (_db, mut store) = Database::create();
    let w = World::build();
    deliver(&mut store, &w, &["g1", "c0", "t0", "m1"]);
    let u = undo(w.get("m1"), 9950);
    let mut child = w.get("m1").op.clone();
    child.intent = IntentId::from_u64(9951);
    child.parents = [u.id].into();
    let child = signed(child, "D1");
    let mut revert = child.op.clone();
    revert.intent = IntentId::from_u64(9952);
    revert.parents = [child.id].into();
    revert.payload = Payload::Revert {
        targets: vec![u.id],
    };
    let revert = signed(revert, "D1");
    let bad = text_op(&w, "c0", insert(999, "bad"), &[w.id("t0")], &[], 9953);
    store.set_a3_counting(true);
    let before = tables(&store);
    let trial = command(
        &mut store,
        40,
        prepare_plan(&[&u, &child, &revert, &bad], &Cell::new(0)),
    )
    .unwrap();
    verify_rejection(
        trial,
        "OutOfRange",
        Some(Failing {
            index: 3,
            op: Some(bad.id),
        }),
    );
    assert_only_requests(&before, &tables(&store));
    let work = store.take_a3_counters();
    assert!(
        work.kernel_questions
            .iter()
            .any(|q| q.event == revert.id && q.work.map_op_rows == 1)
    );
    let next = undo(w.get("m1"), 9954);
    let receipt =
        command_receipt(command(&mut store, 41, prepare_plan(&[&next], &Cell::new(0))).unwrap());
    assert_eq!(receipt.state, ReceiptState::Committed);
    store
        .reader()
        .at_cut(|cut| {
            let f = [next.id].into();
            let mut query = cut.test_frontier(&f, true)?;
            assert_eq!(query.contains(w.id("m1"))?, Some(true));
            assert_eq!(query.contains(u.id)?, None);
            Ok(())
        })
        .unwrap();
}
