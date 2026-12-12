mod queries;
mod recovery;

use crate::harness::{Rng, descriptor, frame, insert, signed, text_op};
use crate::persistent::{Directory, NO_TIME};
use crate::reference_crate::Ledger as Reference;
use crate::support::{Signed, World, key, repo};
use deve_ledger::store::codec::RequestKey;
use deve_ledger::store::{Limits, Options, ReadView, Settlement, Store};
use deve_ledger::{Response, State};
use deve_model::{BranchId, Frontier, Op, OpId, Payload, Target};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const INDEX: [&str; 7] = [
    "reach_L_op",
    "reach_R_op",
    "reach_L_node",
    "reach_R_node",
    "reach_L_chain",
    "reach_R_chain",
    "reach_L_revoke",
];

fn store(dir: &Directory, options: Options<'_>) -> Store {
    let options = Options {
        replica_budget: crate::persistent::replica_budget(),
        ..options
    };
    Store::create(&dir.0, &descriptor(), repo("R1"), options, NO_TIME).unwrap()
}

fn open(dir: &Directory, options: Options<'_>) -> Store {
    let options = Options {
        replica_budget: crate::persistent::replica_budget(),
        ..options
    };
    Store::open(&dir.0, repo("R1"), options, NO_TIME).unwrap()
}

fn admit(store: &mut Store, signed: &Signed) {
    assert_eq!(
        store.deliver(&frame(signed), NO_TIME).unwrap(),
        Response::New(State::Admitted),
        "{:?}",
        signed.op
    );
}

fn setup(store: &mut Store, world: &World) {
    for name in ["g1", "c0"] {
        admit(store, world.get(name));
    }
}

fn edit(world: &World, serial: u64, parents: &[OpId], auth: &[OpId]) -> Signed {
    text_op(world, "c0", insert(0, "x"), parents, auth, serial)
}

fn request(n: u64) -> (RequestKey, [u8; 32]) {
    let mut id = [0; 16];
    id[8..].copy_from_slice(&n.to_be_bytes());
    (
        RequestKey {
            creating_key: key("D1"),
            request_id: id,
        },
        [n as u8; 32],
    )
}

fn settle(store: &mut Store, n: u64, frames: &[&[u8]]) -> Settlement {
    let (key, digest) = request(n);
    store
        .settle_signed_entry(key, repo("R1"), digest, frames, &|| Some(n))
        .unwrap()
}

fn u64_at(value: &[u8], i: usize) -> u64 {
    u64::from_be_bytes(value[i..i + 8].try_into().unwrap())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Reach {
    chain: u64,
    pos: u64,
    root: Option<u64>,
    leaf: Option<u64>,
}

fn reach_row(value: &[u8]) -> Reach {
    assert_eq!(value[0], 1);
    let mut start = 17;
    let mut optional = || {
        let flag = value[start];
        start += 1;
        match flag {
            0 => None,
            1 => {
                let n = u64_at(value, start);
                start += 8;
                Some(n)
            }
            _ => panic!("invalid optional node"),
        }
    };
    Reach {
        chain: u64_at(value, 1),
        pos: u64_at(value, 9),
        root: optional(),
        leaf: optional(),
    }
}

fn rows(store: &Store, side: usize) -> BTreeMap<OpId, Reach> {
    store
        .table_rows(INDEX[side])
        .unwrap()
        .into_iter()
        .map(|(key, value)| (OpId(key.try_into().unwrap()), reach_row(&value)))
        .collect()
}

fn node_rows(store: &Store, side: usize) -> BTreeMap<u64, Vec<u8>> {
    store
        .table_rows(INDEX[side + 2])
        .unwrap()
        .into_iter()
        .map(|(key, value)| (u64_at(&key, 0), value))
        .collect()
}

fn reachable(
    nodes: &BTreeMap<u64, Vec<u8>>,
    roots: impl IntoIterator<Item = u64>,
) -> BTreeSet<u64> {
    let mut seen = BTreeSet::new();
    let mut work = roots.into_iter().collect::<Vec<_>>();
    while let Some(id) = work.pop() {
        if seen.insert(id) {
            let row = &nodes[&id];
            assert_eq!(row[0], 1);
            match row[1] {
                1 => assert_eq!(row.len(), 18),
                2 => work.extend([u64_at(row, 11), u64_at(row, 19)]),
                _ => panic!("invalid node"),
            }
        }
    }
    seen
}

fn invariants(store: &Store) {
    for side in [0, 1] {
        let rows = rows(store, side);
        let nodes = node_rows(store, side);
        let chains: BTreeMap<_, _> = store
            .table_rows(INDEX[side + 4])
            .unwrap()
            .into_iter()
            .map(|(k, v)| (u64_at(&k, 0), u64_at(&v, 1)))
            .collect();
        for r in rows.values() {
            assert!(r.pos < chains[&r.chain]);
            if let Some(id) = r.leaf {
                let v = &nodes[&id];
                assert_eq!((v[1], u64_at(v, 2), u64_at(v, 10)), (1, r.chain, r.pos));
            }
        }
        assert_eq!(
            reachable(&nodes, rows.values().filter_map(|r| r.root)),
            nodes.keys().copied().collect()
        );
        if side == 0 {
            let mut first = BTreeMap::<_, u64>::new();
            for (id, op) in admitted_ops(&store.test_read().unwrap()) {
                if let Payload::Revocation(revocation) = op.payload {
                    let Reach { chain, pos, .. } = rows[&id];
                    first
                        .entry((revocation.grant, chain))
                        .and_modify(|earliest| *earliest = (*earliest).min(pos))
                        .or_insert(pos);
                }
            }
            let expected: Vec<_> = first
                .into_iter()
                .map(|((grant, chain), pos)| revoke_row(grant, chain, pos))
                .collect();
            assert_eq!(store.table_rows("reach_L_revoke").unwrap(), expected);
        }
    }
}

fn revoke_row(grant: OpId, chain: u64, pos: u64) -> (Vec<u8>, Vec<u8>) {
    (
        [grant.0.as_slice(), &chain.to_be_bytes()].concat(),
        [&[1u8][..], &pos.to_be_bytes()].concat(),
    )
}

fn walk(ops: &BTreeMap<OpId, Op>, op: &Op, replay: bool) -> HashSet<OpId> {
    let deps = |op: &Op| -> Vec<OpId> {
        op.parents
            .iter()
            .chain(op.auth_deps.iter().filter(|_| !replay))
            .copied()
            .collect()
    };
    let mut work = deps(op);
    let mut past = HashSet::new();
    while let Some(id) = work.pop() {
        if past.insert(id) {
            work.extend(deps(&ops[&id]));
        }
    }
    past
}

fn admitted_ops(view: &ReadView<'_>) -> BTreeMap<OpId, Op> {
    view.ops()
        .unwrap()
        .into_iter()
        .filter(|&(_, state)| state == State::Admitted)
        .map(|(id, _)| (id, view.op(&id).unwrap().unwrap()))
        .collect()
}

fn answers(store: &Store, seed: u64) -> (Vec<bool>, usize) {
    let view = store.test_read().unwrap();
    let ops = admitted_ops(&view);
    let grants: Vec<_> = ops
        .iter()
        .filter(|(_, op)| matches!(op.payload, Payload::Grant(_)))
        .map(|(&id, _)| id)
        .collect();
    let mut pasts = HashMap::new();
    let mut results = Vec::new();
    let mut revoked = 0;
    for (&id, op) in &ops {
        for replay in [false, true] {
            let past = walk(&ops, op, replay);
            for &target in ops.keys() {
                let found = view.test_membership(id, op, target, replay).unwrap();
                assert_eq!(
                    found,
                    past.contains(&target),
                    "{id:?}, {target:?}, replay={replay}"
                );
                results.push(found);
            }
            if !replay {
                for &g in &grants {
                    let found = view.test_revoked(id, op, g).unwrap();
                    let want = past
                        .iter()
                        .any(|a| matches!(&ops[a].payload, Payload::Revocation(r) if r.grant == g));
                    assert_eq!(found, want, "revocation of {g:?} in the past of {id:?}");
                    revoked += usize::from(found);
                    results.push(found);
                }
                pasts.insert(id, past);
            }
        }
    }
    let mut rng = Rng::new(seed);
    let (&example, op) = ops.first_key_value().expect("non-empty history");
    for _ in 0..30 {
        let frontier: Frontier = ops.keys().copied().filter(|_| rng.below(5) == 0).collect();
        let want = frontier
            .iter()
            .all(|id| frontier.iter().all(|g| !pasts[id].contains(g)));
        let actual = view.test_antichain(example, op, &frontier).unwrap();
        assert_eq!(actual, want);
        for scan in [false, true] {
            assert_eq!(view.test_antichain_work(&frontier, scan).unwrap().0, want);
        }
        results.push(actual);
    }
    (results, revoked)
}

fn expected_heads(view: &ReadView<'_>, target: Target, branch: BranchId) -> Vec<OpId> {
    if target == Target::Repository {
        return Vec::new();
    }
    let mut heads = BTreeSet::new();
    let mut removed = BTreeSet::new();
    for (id, state) in view.ops().unwrap() {
        if state != State::Admitted {
            continue;
        }
        let op = view.op(&id).unwrap().unwrap();
        if op.target == target && deve_ledger::visible(&op, branch) {
            heads.insert(id);
            removed.extend(op.parents.iter().copied());
        }
    }
    heads.difference(&removed).copied().collect()
}

#[test]
fn group_b_random_deliveries_and_settlements_with_reopen() {
    random_deliveries_and_settlements(1);
}

#[test]
fn group_b_random_live_continuation_then_reopen() {
    random_deliveries_and_settlements(2);
}

fn random_deliveries_and_settlements(reopen_every: u64) {
    let w = World::build();
    let branches = [BranchId::MAIN, w.get("k1").op.branch].into();
    for seed in [5, 11, 19, 23, 47, 65] {
        let dir = Directory::new();
        let options = Options::default();
        let mut db = store(&dir, options);
        let mut reference = Reference::new(repo("R1"), &descriptor(), &[1]).unwrap();
        let mut rng = Rng::new(seed);
        let mut previous = vec![];
        let mut received = BTreeMap::new();
        for name in ["g1", "g2", "c0", "t0", "k1", "rv1", "r1"] {
            let f = w.get(name);
            admit(&mut db, f);
            assert_eq!(reference.deliver(&frame(f)), Response::New(State::Admitted));
        }
        for i in 0..20 {
            let parents = if previous.is_empty() || rng.below(5) == 0 {
                vec![]
            } else {
                previous
                    .iter()
                    .copied()
                    .filter(|_| rng.below(5) == 0)
                    .collect()
            };
            let mut auth = vec![w.id("c0")];
            let include_g2 = rng.below(2) == 0;
            if include_g2 {
                auth.push(w.id("g2"));
            }
            // The edits use g1 and can observe g2's revocation without losing authorization.
            if i == 0 || include_g2 {
                auth.push(w.id("r1"));
            }
            let op = edit(&w, 20_000 + i, &parents, &auth);
            let wire = frame(&op);
            assert_eq!(reference.deliver(&wire), Response::New(State::Admitted));
            if rng.below(2) == 0 {
                admit(&mut db, &op);
            } else {
                assert!(matches!(
                    settle(&mut db, i + 1, &[&wire]),
                    Settlement::Receipt(_)
                ));
                received.insert(op.id, Some(i + 1));
            }
            previous.push(op.id);
            db.test_check_hot().unwrap();
            // Exercise a live continuation before checking the same prefix after reopen.
            crate::persistent::compare_ledger(&db, &reference, &branches, &received);
            if (i + 1) % reopen_every == 0 {
                db.close().unwrap();
                db = open(&dir, options);
                crate::persistent::compare_ledger(&db, &reference, &branches, &received);
                db.test_check_hot().unwrap();
            }
        }
        crate::persistent::compare_ledger(&db, &reference, &branches, &received);
        let (_, revoked) = answers(&db, seed);
        assert!(revoked > 0, "no positive revocation answer for seed {seed}");
        invariants(&db);
    }
}

#[test]
fn group_b_seq_tie_size_and_own_dag_candidates() {
    let w = World::build();
    let dir = Directory::new();
    let mut db = store(&dir, Options::default());
    setup(&mut db, &w);
    let m = w.id("c0");
    let mut ab = [edit(&w, 3021, &[], &[m]), edit(&w, 3022, &[], &[m])];
    ab.sort_unstable_by_key(|x| std::cmp::Reverse(x.id));
    let [a, b] = ab;
    let c = edit(&w, 3023, &[a.id, b.id], &[]);
    let d = edit(&w, 3024, &[b.id], &[]);
    for op in [&a, &b, &c] {
        admit(&mut db, op);
    }
    for side in [0, 1] {
        let r = rows(&db, side);
        assert_eq!(r[&c.id].chain, r[&a.id].chain, "primary seq wins tie");
    }
    db.rebuild_derived().unwrap();
    admit(&mut db, &d);
    for side in [0, 1] {
        let r = rows(&db, side);
        assert!(r[&b.id].chain < r[&a.id].chain, "b replays before a");
        assert_eq!(
            r[&c.id].chain, r[&a.id].chain,
            "primary seq wins after replay"
        );
        assert_eq!(r[&d.id].chain, r[&b.id].chain);
    }
    let [a, x, y] = [3101, 3102, 3103].map(|i| edit(&w, i, &[], &[m]));
    let b = edit(&w, 3104, &[x.id, y.id], &[]);
    let c = edit(&w, 3105, &[a.id, b.id], &[]);
    let d = edit(&w, 3106, &[], &[c.id]);
    for op in [&a, &x, &y, &b, &c, &d] {
        admit(&mut db, op);
    }
    for side in [0, 1] {
        let r = rows(&db, side);
        assert_eq!(
            r[&c.id].chain, r[&b.id].chain,
            "largest root wins ahead of primary seq"
        );
        assert_ne!(
            r[&d.id].chain, r[&c.id].chain,
            "only own-DAG parents donate"
        );
    }
    invariants(&db);
}

#[test]
fn group_b_stale_own_entry_and_leaf_reused_after_reopen() {
    let w = World::build();
    let dir = Directory::new();
    let options = Options::default();
    let mut db = store(&dir, options);
    setup(&mut db, &w);
    let a = w.get("t0");
    let x = w.get("tX");
    let y = edit(&w, 3107, &[a.id], &[]);
    for op in [a, x, &y] {
        admit(&mut db, op);
    }
    let r = rows(&db, 0);
    let first = r[&a.id].leaf.unwrap();
    db.close().unwrap();
    let mut db = open(&dir, options);
    let another = edit(&w, 3108, &[a.id], &[]);
    let z = edit(&w, 3109, &[x.id], &[y.id]);
    admit(&mut db, &another);
    admit(&mut db, &z);
    let r = rows(&db, 0);
    let nodes = node_rows(&db, 0);
    assert_eq!(r[&a.id].leaf, Some(first));
    assert!(reachable(&nodes, r[&another.id].root).contains(&first));
    assert!(reachable(&nodes, r[&z.id].root).contains(&first));
    assert_eq!(r[&z.id].chain, r[&a.id].chain);
    assert!(r[&z.id].pos > r[&x.id].pos && r[&x.id].pos > r[&a.id].pos);
    let w1 = edit(&w, 3110, &[z.id], &[]);
    assert!(
        db.test_read()
            .unwrap()
            .test_membership(w1.id, &w1.op, x.id, false)
            .unwrap()
    );
    invariants(&db);
}

#[test]
fn group_b_rvl_rejected_with_an_r_probe() {
    let w = World::build();
    let dir = Directory::new();
    let mut db = store(&dir, Options::default());
    setup(&mut db, &w);
    for id in ["t0", "uP"] {
        admit(&mut db, w.get(id));
    }
    db.set_a3_counting(true);
    let rvl = w.get("rvL");
    assert_eq!(
        db.deliver(&frame(rvl), NO_TIME).unwrap(),
        Response::New(State::Rejected(deve_ledger::Rejection::InvalidRevert))
    );
    let cut = db.test_read().unwrap();
    assert!(
        cut.test_membership(rvl.id, &rvl.op, w.id("uP"), false)
            .unwrap()
    );
    assert!(
        !cut.test_membership(rvl.id, &rvl.op, w.id("uP"), true)
            .unwrap()
    );
    let c = db.take_a3_counters();
    assert_eq!(
        c.queries
            .iter()
            .filter(|q| q.kind == deve_ledger::store::QueryKind::ReplayPast)
            .count(),
        2
    );
    assert!(
        c.queries
            .iter()
            .filter(|q| q.kind == deve_ledger::store::QueryKind::ReplayPast)
            .all(|q| q.work.probes == 1)
    );
}

fn index_bytes(store: &Store) -> Vec<Vec<(Vec<u8>, Vec<u8>)>> {
    INDEX
        .into_iter()
        .map(|table| store.table_rows(table).unwrap())
        .chain(std::iter::once(
            store
                .table_rows("counters")
                .unwrap()
                .into_iter()
                .filter(|(key, _)| key.starts_with(b"reach_"))
                .collect(),
        ))
        .collect()
}

#[test]
fn group_d_rejected_and_waiting_trial_same_handle_and_control() {
    use deve_ledger::store::codec::ReceiptState;
    let w = World::build();
    for waiting in [false, true] {
        let home = Directory::new();
        let ctl = Directory::new();
        let options = Options::default();
        let mut db = store(&home, options);
        let mut control = store(&ctl, options);
        for dest in [&mut db, &mut control] {
            setup(dest, &w);
            admit(dest, w.get("t0"));
            admit(dest, w.get("tX"));
        }
        for side in [0, 1] {
            assert_eq!(rows(&db, side)[&w.id("t0")].leaf, None);
        }
        let ok = edit(&w, 9142, &[w.id("t0")], &[]);
        let last = if waiting {
            edit(&w, 9143, &[ok.id, OpId([0x55; 32])], &[])
        } else {
            text_op(&w, "c0", insert(50_000, "bad"), &[ok.id], &[], 9143)
        };
        let before = index_bytes(&db);
        let a = frame(&ok);
        let b = frame(&last);
        db.set_a3_counting(true);
        let answer = settle(&mut db, 50, &[&a, &b]);
        if waiting {
            assert!(matches!(answer, Settlement::Waiting { .. }));
        } else {
            assert!(
                matches!(answer, Settlement::Receipt(r) if matches!(r.state, ReceiptState::Rejected { .. }))
            );
        }
        assert_eq!(index_bytes(&db), before);
        assert!(
            db.take_a3_counters()
                .judgments
                .iter()
                .any(|j| j.op == ok.id)
        );
        assert!(
            matches!(settle(&mut db, 51, &[&a]), Settlement::Receipt(r) if r.state == ReceiptState::Committed)
        );
        admit(&mut control, &ok);
        assert_ne!(index_bytes(&db), before);
        assert_eq!(index_bytes(&db), index_bytes(&control));
        for side in [0, 1] {
            let r = rows(&db, side);
            assert_eq!(r[&ok.id].pos, 0);
            assert!(r[&w.id("t0")].leaf.is_some());
        }
        let later = edit(&w, 9144, &[ok.id], &[]);
        admit(&mut db, &later);
        invariants(&db);
    }
}

#[test]
fn group_d_limit_raise_indexes_held_ops() {
    let w = World::build();
    let home = Directory::new();
    let mut db = store(
        &home,
        Options {
            limits: Limits::uniform(2),
            ..Options::default()
        },
    );
    setup(&mut db, &w);
    let f = frame(w.get("t0"));
    assert!(matches!(
        db.deliver(&f, NO_TIME).unwrap(),
        Response::New(State::Held(_))
    ));
    assert!(!rows(&db, 0).contains_key(&w.id("t0")));
    db.close().unwrap();
    let db = open(&home, Options::default());
    let mut reference = Reference::new(repo("R1"), &descriptor(), &[1]).unwrap();
    reference.set_capacity_limit(2);
    for op in ["g1", "c0", "t0"] {
        reference.deliver(&frame(w.get(op)));
    }
    reference.set_capacity_limit(3);
    reference.raise_limits();
    crate::persistent::compare_ledger(&db, &reference, &[BranchId::MAIN].into(), &BTreeMap::new());
    assert!(rows(&db, 0).contains_key(&w.id("t0")));
    assert!(rows(&db, 1).contains_key(&w.id("t0")));
    answers(&db, 55);
}

#[test]
fn group_c_shadow_has_no_effect_on_a3_counters() {
    let w = World::build();
    // Always retain the original cold assertion, even in a warm suite.
    let configured = crate::persistent::replica_budget();
    for budget in [0, configured]
        .into_iter()
        .take(1 + usize::from(configured != 0))
    {
        let results = [true, false].map(|shadow| {
            let dir = Directory::new();
            let options = Options {
                replica_budget: budget,
                ..Options::default()
            };
            let mut db =
                Store::create(&dir.0, &descriptor(), repo("R1"), options, NO_TIME).unwrap();
            setup(&mut db, &w);
            admit(&mut db, w.get("t0"));
            db.set_shadow_oracle(shadow);
            db.set_a3_counting(true);
            admit(&mut db, w.get("tX"));
            db.take_a3_counters()
        });
        let [measured, shadow] = results;
        assert_eq!(measured, shadow);
        assert_eq!(measured.walk_visits, 0);
        assert_eq!(measured.judgments[0].dependency_frames, [w.id("g1")]);
        // The first document state has one event and two characters.
        let warm = budget >= 4_712;
        assert_eq!(measured.replica_load_frames, u64::from(!warm));
        assert_eq!(measured.kernel_replay, 0);
        assert_eq!(measured.trusted_replay, u64::from(!warm));
        assert_eq!(measured.hot_hits, u64::from(warm));
    }
}
