//! P6 N1. Compare every prefix with raw cuts and with the signed input graph.
#![cfg(all(feature = "store", feature = "testkit"))]
#[path = "common/allocations.rs"]
mod allocations;
mod common;
mod harness;
mod support;

use deve_ledger as reference_crate;
#[allow(dead_code)]
#[path = "p2d_fixture/group_f.rs"]
mod group_f;

use deve_ledger::store::codec::RequestKey;
use deve_ledger::store::{
    Clock, CommitInfo, DeliveryBudget, DeliveryHeads, DeliveryPosition, DeliverySliceLimits,
    LiveCutInvalid, Options, Reader, Store, StoreError, frontier_heap_bytes,
};
use deve_ledger::{Response, State};
use deve_model::{BranchId, Frontier, IntentId, NodeId, Op, OpId, Target, request::RequestV1};
use group_f::Directory;
use harness::{Rng, descriptor, frame, signed};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use support::{Signed, World, branch, key, repo};

const MAIN: BranchId = BranchId::MAIN;
const CLOCK: Clock<'static> = &|| Some(42);
type Group = (Target, BranchId);

fn create(delivery: DeliveryBudget) -> (Directory, Store) {
    let dir = Directory::new();
    let options = Options {
        delivery,
        ..Options::default()
    };
    let store = Store::create(&dir.0, &descriptor(), repo("R1"), options, CLOCK).unwrap();
    (dir, store)
}

fn deliver(store: &mut Store, ops: &[&Signed]) -> CommitInfo {
    let frames: Vec<_> = ops.iter().map(|s| frame(s)).collect();
    let frames: Vec<_> = frames.iter().map(Vec::as_slice).collect();
    let limits = DeliverySliceLimits {
        time: Duration::MAX,
        ..Default::default()
    };
    let slice = store.deliver_product_slice(&frames, limits, CLOCK).unwrap();
    assert_eq!(
        slice.responses,
        vec![Response::New(State::Admitted); ops.len()]
    );
    slice.commit.unwrap()
}

fn entry(store: &mut Store, n: u8, ops: &[Signed]) -> CommitInfo {
    let frames: Vec<_> = ops.iter().map(frame).collect();
    let frames: Vec<_> = frames.iter().map(Vec::as_slice).collect();
    let digest = RequestV1::signed_entry(store.repo(), &frames)
        .unwrap()
        .digest();
    let request = RequestKey {
        creating_key: key("D1"),
        request_id: [n; 16],
    };
    let (answer, commit) = store
        .settle_entry_with_commit(request, store.repo(), digest, &frames, CLOCK)
        .unwrap();
    let commit = commit.unwrap_or_else(|| panic!("entry {n}: {answer:?}"));
    assert_eq!(commit.admissions.len(), ops.len());
    commit
}

fn make(w: &World, n: u64, (target, branch): Group, parents: &[OpId]) -> Signed {
    let mut op = match target {
        Target::Tree => w.get("c0").op.clone(),
        Target::Doc(_) => w.get("t0").op.clone(),
        Target::Repository => unreachable!(),
    };
    op.target = target;
    op.branch = branch;
    op.intent = IntentId::from_u64(1000 + n);
    op.parents = parents.iter().copied().collect();
    op.auth_deps = match target {
        Target::Doc(doc) if parents.is_empty() => [OpId(doc.0)].into(),
        Target::Tree if parents.is_empty() => [w.id("g1")].into(),
        _ => Frontier::root(),
    };
    signed(op, "D1")
}

fn open(reader: &Reader, at: DeliveryPosition, groups: &[Group]) -> DeliveryHeads {
    reader.delivery_heads(at, groups).unwrap().unwrap()
}

fn by_pairs(reader: &Reader, at: DeliveryPosition, groups: &[Group]) -> Vec<Frontier> {
    let raw: Vec<_> = groups
        .iter()
        .flat_map(|&(t, b)| [(t, b), (t, MAIN)])
        .collect();
    let cut = reader.live_cut(at, &raw).unwrap().unwrap();
    assert_eq!(cut.position, at);
    reader
        .at_cut(|snapshot| {
            Ok(groups
                .iter()
                .zip(cut.heads.chunks_exact(2))
                .map(|(&(_, b), pair)| {
                    let [own, main] = pair else { unreachable!() };
                    if b == MAIN {
                        return own.clone();
                    }
                    let extra = main.iter().filter(|&&m| {
                        !own.iter()
                            .any(|&p| snapshot.covers_r(p, m).unwrap().unwrap())
                    });
                    own.iter().chain(extra).copied().collect()
                })
                .collect())
        })
        .unwrap()
}

// No store calls or raw-head merge. Compute transitive ancestors from signed
// inputs in causal order, then take maxima over all visible vertices afresh.
#[derive(Default)]
struct Graph<'a> {
    ops: BTreeMap<OpId, &'a Op>,
    past: BTreeMap<OpId, BTreeSet<OpId>>,
}

impl<'a> Graph<'a> {
    fn add(&mut self, s: &'a Signed) {
        let mut ancestors = BTreeSet::new();
        for parent in s.op.parents.iter() {
            ancestors.insert(*parent);
            ancestors.extend(&self.past[parent]);
        }
        assert!(self.ops.insert(s.id, &s.op).is_none());
        self.past.insert(s.id, ancestors);
    }

    fn maxima(&self, (target, branch): Group, include_main: bool) -> Frontier {
        let ids: Vec<_> = self
            .ops
            .iter()
            .filter_map(|(&id, op)| {
                (target != Target::Repository
                    && op.target == target
                    && (op.branch == branch || (include_main && op.branch == MAIN)))
                    .then_some(id)
            })
            .collect();
        ids.iter()
            .copied()
            .filter(|id| !ids.iter().any(|other| self.past[other].contains(id)))
            .collect()
    }
}

#[derive(Debug, Default, PartialEq)]
struct Counts {
    main_below: usize,
    take_one: usize,
    take_many: usize,
    join: usize,
    same_commit: usize,
    woken: usize,
    entries: usize,
    reopened: usize,
}

impl Counts {
    fn observe(&mut self, g: &Graph<'_>, s: &Signed, batch: &BTreeSet<OpId>, parked: OpId) {
        let op = &s.op;
        let main = g.maxima((op.target, MAIN), false);
        let takes = |heads: &Frontier| op.parents.iter().filter(|p| heads.contains(p)).count();
        if op.branch == MAIN {
            let visible = g.maxima((op.target, branch("B")), true);
            if op
                .parents
                .iter()
                .any(|p| main.contains(p) && !visible.contains(p))
            {
                self.main_below += 1;
            }
        } else {
            let own = g.maxima((op.target, op.branch), false);
            self.take_one += usize::from(takes(&main) == 1);
            self.take_many += usize::from(takes(&main) > 1);
            self.join += usize::from(takes(&own) > 1);
        }
        if op.parents.iter().any(|p| batch.contains(p)) {
            self.same_commit += 1;
            self.woken += usize::from(s.id == parked);
        }
    }
}

fn history(
    w: &World,
    store: &mut Store,
    seed: u64,
    counts: &mut Counts,
) -> (Vec<Signed>, Vec<CommitInfo>, Vec<Group>) {
    let mut rng = Rng::new(seed);
    let b = branch("B");
    let c = branch("C");
    let second = make(w, 0, (Target::Tree, MAIN), &[w.id("c0")]);
    let doc = w.get("t0").op.target;
    let other = Target::Doc(NodeId(second.id.0));
    let groups = vec![
        (doc, b),
        (Target::Tree, c),
        (doc, MAIN),
        (other, c),
        (Target::Tree, MAIN),
        (other, MAIN),
        (doc, c),
        (other, b),
        (Target::Tree, b),
        (doc, b),
        (Target::Repository, MAIN),
    ];
    let mut ops = vec![
        w.get("g1").clone(),
        w.get("c0").clone(),
        second,
        w.get("t0").clone(),
    ];
    let reader = store.reader();
    let mut commits = Vec::new();
    // Capture the ordinary read while this commit is still the tip. Below,
    // reopen each of these positions with later commits already on disk.
    let mut record = |commit: CommitInfo, store: &Store| {
        let heads: Vec<_> = reader
            .at_cut(|cut| groups.iter().map(|&(t, b)| cut.heads(t, b)).collect())
            .unwrap();
        // Store::heads returns a sorted vector and has its own shadow checks.
        for (&(target, branch), expected) in groups.iter().zip(&heads) {
            assert_eq!(
                store.heads(target, branch).unwrap(),
                expected.iter().copied().collect::<Vec<_>>()
            );
        }
        assert_eq!(open(&reader, commit.position(), &groups).heads(), heads);
        commits.push(commit);
    };
    record(deliver(store, &[&ops[0]]), store);
    record(entry(store, 1, &ops[1..]), store);
    // B hides t0, then MAIN forks from it. A single merge takes
    // two B heads and both new MAIN heads.
    for branch in [b, MAIN, MAIN] {
        ops.push(make(w, ops.len() as u64, (doc, branch), &[ops[3].id]));
    }
    // B's independent root sees one MAIN head and a different document's
    // creation through auth_deps only. Neither is a replay parent.
    let root = Op {
        branch: b,
        intent: IntentId::from_u64(1007),
        auth_deps: [ops[5].id, ops[2].id].into(),
        ..ops[3].op.clone()
    };
    assert!(root.parents.is_empty());
    ops.push(signed(root, "D1"));
    ops.push(make(
        w,
        8,
        (doc, b),
        &[ops[4].id, ops[5].id, ops[6].id, ops[7].id],
    ));
    record(deliver(store, &[&ops[4]]), store);
    record(entry(store, 2, &ops[5..8]), store);
    counts.entries += 2;
    record(deliver(store, &[&ops[8]]), store);
    let parent = make(w, 9, (other, MAIN), &[]);
    let child = make(w, 10, (other, c), &[parent.id]);
    assert_eq!(
        store.deliver(&frame(&child), CLOCK).unwrap(),
        Response::New(State::Parked)
    );
    record(deliver(store, &[&parent]), store);
    ops.extend([parent, child]);

    for n in 3..=12 {
        let start = ops.len();
        for _ in 0..=rng.below(4) {
            let group = groups[rng.below(9)];
            let mut candidates: Vec<_> = ops
                .iter()
                .filter(|s| {
                    s.op.target == group.0 && (s.op.branch == MAIN || s.op.branch == group.1)
                })
                .map(|s| s.id)
                .collect();
            rng.shuffle(&mut candidates);
            candidates.truncate(rng.below(5));
            ops.push(make(w, ops.len() as u64, group, &candidates));
        }
        let batch = &ops[start..];
        let commit = if rng.below(2) == 0 {
            counts.entries += usize::from(batch.len() > 1);
            entry(store, n, batch)
        } else {
            deliver(store, &batch.iter().collect::<Vec<_>>())
        };
        record(commit, store);
    }
    (ops, commits, groups)
}

#[test]
fn every_prefix_matches_both_models() {
    let w = World::build();
    let mut counts = Counts::default();
    for seed in 0..8 {
        let (_dir, mut store) = create(DeliveryBudget::default());
        let reader = store.reader();
        let mut at = reader.live_tip(&[]).unwrap().position;
        let (ops, commits, groups) = history(&w, &mut store, seed, &mut counts);
        let inputs: BTreeMap<_, _> = ops.iter().map(|s| (s.id, s)).collect();
        let mut graph = Graph::default();
        let mut state = open(&reader, at, &groups);
        for next in commits.iter().map(Some).chain([None]) {
            let expected: Vec<_> = groups.iter().map(|&g| graph.maxima(g, true)).collect();
            assert_eq!(state.position(), at);
            assert_eq!(state.heads(), expected, "seed {seed} at {at:?}");
            assert_eq!(by_pairs(&reader, at, &groups), expected);
            let mut fresh = open(&reader, at, &groups);
            assert_eq!(fresh.position(), at);
            assert_eq!(fresh.heads(), expected, "reopened seed {seed} at {at:?}");
            counts.reopened += 1;

            // Read again from the rows: the proof the commit itself returned.
            assert_eq!(
                reader.delivery_commit(at).unwrap().unwrap().as_ref(),
                next,
                "seed {seed} at {at:?}"
            );
            let step = reader.advance_delivery(&mut state).unwrap().unwrap();
            let resumed = reader.advance_delivery(&mut fresh).unwrap().unwrap();
            assert_eq!(fresh.position(), state.position());
            assert_eq!(fresh.heads(), state.heads());
            drop(fresh); // Reopen at this same position on the next iteration.
            let Some(commit) = next else {
                // The read of the tip's position and heads in one.
                let tip = reader.delivery_tip_heads(&groups).unwrap();
                assert_eq!(tip.position(), at, "the tip of seed {seed}");
                assert_eq!(tip.heads(), expected, "the tip of seed {seed}");
                assert!(step.is_none() && resumed.is_none());
                assert_eq!(state.position(), at);
                assert_eq!(state.heads(), expected);
                break;
            };
            let step = step.unwrap();
            let resumed = resumed.unwrap();
            assert_eq!(resumed.position, step.position);
            assert_eq!(resumed.admissions, step.admissions);
            assert_eq!(resumed.before, step.before);
            assert_eq!(step.position, commit.position());
            assert_eq!(step.position.number, at.number + 1);
            assert_eq!(
                step.admissions,
                commit.admissions.iter().map(|a| a.id).collect::<Vec<_>>()
            );
            let mut batch = BTreeSet::new();
            for id in step.admissions {
                let s = inputs[&id];
                counts.observe(&graph, s, &batch, ops[10].id);
                graph.add(s);
                batch.insert(id);
            }
            let before: Vec<_> = expected
                .into_iter()
                .enumerate()
                .filter(|(slot, old)| *old != graph.maxima(groups[*slot], true))
                .collect();
            assert_eq!(step.before, before);
            at = commit.position();
        }
        assert_eq!(graph.ops.len(), ops.len());
    }
    eprintln!("{counts:?}");
    assert_eq!(
        counts,
        Counts {
            main_below: 27,
            take_one: 74,
            take_many: 17,
            join: 10,
            same_commit: 28,
            woken: 8,
            entries: 47,
            reopened: 8 * 17,
        }
    );
}

#[test]
fn tree_evidence_is_transitive_but_does_not_suppress_a_main_head() {
    let w = World::build();
    let main = (Target::Tree, MAIN);
    let proposal = (Target::Tree, branch("B"));
    let groups = [main, proposal, proposal];
    let m = make(&w, 40, main, &[w.id("c0")]);
    let bridge = signed(
        Op {
            branch: proposal.1,
            auth_deps: [m.id].into(),
            ..m.op.clone()
        },
        "D1",
    );
    let tip = make(&w, 41, proposal, &[bridge.id]);
    for delivery in [false, true] {
        let (_dir, mut store) = create(DeliveryBudget::default());
        let at = deliver(&mut store, &[w.get("g1"), w.get("c0"), &m, &bridge, &tip]).position();
        let reader = store.reader();
        let both = Frontier::from([m.id, tip.id]);
        reader
            .at_cut(|cut| {
                assert_eq!(cut.covers_l(tip.id, m.id)?, Some(true));
                assert_eq!(cut.covers_r(tip.id, m.id)?, Some(false));
                assert_eq!(cut.heads(proposal.0, proposal.1)?, both);
                Ok(())
            })
            .unwrap();
        let (fresh, work) = deve_ledger::store::with_hook_counts(|| open(&reader, at, &groups));
        assert_eq!(fresh.heads(), &[[m.id].into(), both.clone(), both]);
        assert_eq!(work.reach_rows, 2); // One probe for both proposal slots.

        // The MAIN slot succeeds before the proposal fails. No partial set
        // can escape, and a second attempt must observe the stopped store.
        store.test_remove_replay_row(m.id).unwrap();
        let result = if delivery {
            reader.delivery_heads(at, &groups).map(|_| ())
        } else {
            reader
                .at_cut(|cut| cut.heads(proposal.0, proposal.1))
                .map(|_| ())
        };
        assert!(matches!(
            result,
            Err(StoreError::StoreCorrupt("reach_R_op"))
        ));
        assert!(matches!(
            reader.delivery_tip_heads(&groups),
            Err(StoreError::StoreStopped)
        ));
    }
}

fn invalid(reader: &Reader, at: DeliveryPosition, reason: LiveCutInvalid) {
    assert_eq!(reader.live_cut(at, &[]).unwrap().err(), Some(reason));
    assert_eq!(reader.delivery_heads(at, &[]).unwrap().err(), Some(reason));
    assert_eq!(reader.delivery_commit(at).unwrap().err(), Some(reason));
}

#[test]
fn invalidation_between_steps() {
    use LiveCutInvalid::*;
    let w = World::build();
    let groups = [(Target::Tree, MAIN), (w.get("t0").op.target, branch("B"))];
    let mut reached = [0; 3];
    for (case, reason) in [Evicted, Evicted, NewGeneration].into_iter().enumerate() {
        // With the fixture clock a one-op row for an empty group takes 136
        // bytes. One previous head raises it to 168.
        let budget = match case {
            0 => DeliveryBudget {
                total_bytes: 180,
                ..Default::default()
            },
            1 => DeliveryBudget {
                row_bytes: 150,
                ..Default::default()
            },
            _ => DeliveryBudget::default(),
        };
        let (_dir, mut store) = create(budget);
        let reader = store.reader();
        let start = deliver(&mut store, &[w.get("g1")]).position();
        let mut state = open(&reader, start, &groups);
        let at = deliver(&mut store, &[w.get("c0")]).position();
        assert_eq!(
            reader
                .advance_delivery(&mut state)
                .unwrap()
                .unwrap()
                .unwrap()
                .position,
            at
        );
        let old = state.heads().to_vec();
        assert!(!old[0].is_empty());
        let middle = deliver(&mut store, &[w.get("t0")]).position();
        let tip = deliver(&mut store, &[w.get("tX")]).position();
        match case {
            0 => {
                let rows = store.table_rows("delivery").unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].1[1], 1);
                let mut boundary = open(&reader, middle, &groups);
                assert_eq!(
                    reader
                        .advance_delivery(&mut boundary)
                        .unwrap()
                        .unwrap()
                        .unwrap()
                        .position,
                    tip
                );
            }
            1 => {
                let rows = store.table_rows("delivery").unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].1[1], 2);
                invalid(&reader, middle, Evicted);
                assert_eq!(
                    open(&reader, tip, &groups).heads(),
                    by_pairs(&reader, tip, &groups)
                );
            }
            _ => {
                store.rebuild_derived().unwrap();
                let reset = reader.live_tip(&[]).unwrap().position;
                assert_eq!(reset.number, 0);
                assert_eq!(
                    open(&reader, reset, &groups).heads(),
                    by_pairs(&reader, reset, &groups)
                );
            }
        }
        invalid(&reader, at, reason);
        assert_eq!(
            reader.advance_delivery(&mut state).unwrap().err(),
            Some(reason)
        );
        assert_eq!(state.position(), at);
        assert_eq!(state.heads(), old);
        reached[case] += 1;
    }
    assert_eq!(reached, [1, 1, 1]);
}

#[test]
fn prefix_is_rechecked_even_at_tip() {
    let w = World::build();
    let (_dir, mut store) = create(DeliveryBudget::default());
    let reader = store.reader();
    let at = deliver(&mut store, &[w.get("g1"), w.get("c0")]).position();
    let mut state = open(&reader, at, &[(Target::Tree, MAIN)]);
    let mut bad = at;
    bad.fingerprint[0] ^= 1;
    invalid(&reader, bad, LiveCutInvalid::PrefixMismatch);
    bad.number += 1;
    invalid(&reader, bad, LiveCutInvalid::AheadOfHead);
    bad.generation[0] ^= 1;
    invalid(&reader, bad, LiveCutInvalid::NewGeneration);

    // Same number and generation, different stored prefix.
    let (key, mut value) = store.table_rows("delivery").unwrap().pop().unwrap();
    value[2] ^= 1;
    store
        .test_edit_raw_row("delivery", &key, Some(&value))
        .unwrap();
    invalid(&reader, at, LiveCutInvalid::PrefixMismatch);
    assert_eq!(
        reader.advance_delivery(&mut state).unwrap().err(),
        Some(LiveCutInvalid::PrefixMismatch)
    );
    assert_eq!(state.position(), at);
    assert_eq!(state.heads(), &[Frontier::from([w.id("c0")])]);
}

/// The sets the ledger makes, collected and cloned, hold no more than their
/// bound. The bound is for the emptiest a tree can be.
#[test]
fn a_frontiers_bound_covers_what_it_frees() {
    let name = |i: u64| {
        let mut id = [0; 32];
        id[..8].copy_from_slice(&i.to_be_bytes());
        OpId(id)
    };
    for n in 0..200 {
        let set: Frontier = (0..n).map(name).collect();
        for set in [set.clone(), set] {
            let bound = frontier_heap_bytes(&set);
            let before = allocations::snapshot().live;
            drop(set);
            let held = before.wrapping_sub(allocations::snapshot().live);
            assert!(held <= bound, "{n} names hold {held}, over {bound}");
        }
    }
}

/// What the delivery heads say they hold covers what dropping them frees.
#[test]
fn delivery_heads_say_what_they_hold() {
    let w = World::build();
    let (_dir, mut store) = create(DeliveryBudget::default());
    let reader = store.reader();
    let at = deliver(&mut store, &[w.get("g1"), w.get("c0")]).position();
    let groups = [
        (Target::Tree, branch("B")),
        (Target::Tree, MAIN),
        (w.get("t0").op.target, branch("B")),
    ];
    for some in 0..=groups.len() {
        let state = open(&reader, at, &groups[..some]);
        let said = state.heap_bytes();
        let before = allocations::snapshot().live;
        drop(state);
        let freed = before.wrapping_sub(allocations::snapshot().live);
        assert!(freed <= said, "{some} groups hold {freed}, over {said}");
    }
}

#[test]
fn unrelated_commit_needs_no_records_or_later_rows() {
    let w = World::build();
    let (_dir, mut store) = create(DeliveryBudget::default());
    let reader = store.reader();
    let at = deliver(&mut store, &[w.get("g1"), w.get("c0")]).position();
    let mut state = open(&reader, at, &[(Target::Tree, branch("B"))]);
    let next = deliver(&mut store, &[w.get("t0"), w.get("tX")]).position();
    let tree = make(&w, 1, (Target::Tree, MAIN), &[w.id("c0")]);
    let later = deliver(&mut store, &[&tree]).position();
    for id in [w.id("t0"), w.id("tX")] {
        store.test_edit_raw_row("ops", &id.0, None).unwrap();
    }
    store
        .test_edit_raw_row("delivery", &later.number.to_be_bytes(), None)
        .unwrap();
    let step = reader
        .advance_delivery(&mut state)
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(step.position, next);
    assert_eq!(step.admissions, [w.id("t0"), w.id("tX")]);
    assert!(step.before.is_empty());
    assert_eq!(state.heads(), &[Frontier::from([w.id("c0")])]);
    assert!(matches!(
        reader.advance_delivery(&mut state),
        Err(StoreError::StoreCorrupt("delivery"))
    ));
    assert_eq!(state.position(), next);
}

#[test]
fn mixed_commit_skips_unrelated_bodies_and_replay_rows() {
    let w = World::build();
    let (_dir, mut store) = create(DeliveryBudget::default());
    let reader = store.reader();
    let doc = w.get("t0").op.target;
    let at = deliver(&mut store, &[w.get("g1"), w.get("c0"), w.get("t0")]).position();
    let mut state = open(&reader, at, &[(doc, branch("B"))]);
    let other = make(&w, 1, (doc, branch("C")), &[]);
    let concurrent = make(&w, 2, (doc, MAIN), &[]);
    let proposal = make(&w, 3, (doc, branch("B")), &[]);
    let next = deliver(&mut store, &[&other, &concurrent, &proposal]).position();
    let wire = frame(&other);
    let (key, _) = store
        .table_rows("dag_log")
        .unwrap()
        .into_iter()
        .find(|(_, v)| v.ends_with(&wire))
        .unwrap();
    store.test_edit_raw_row("dag_log", &key, Some(&[])).unwrap();
    for id in [w.id("t0"), concurrent.id, proposal.id] {
        store.test_remove_replay_row(id).unwrap();
    }
    let step = reader
        .advance_delivery(&mut state)
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(step.position, next);
    assert_eq!(step.admissions, [other.id, concurrent.id, proposal.id]);
    assert_eq!(
        state.heads(),
        &[Frontier::from([w.id("t0"), concurrent.id, proposal.id])]
    );
}

#[test]
fn previous_heads_require_admissions_even_for_a_covered_main_head() {
    let w = World::build();
    let doc = w.get("t0").op.target;
    let group = (doc, branch("B"));
    let q = make(&w, 20, group, &[w.id("tX")]);
    let next = make(&w, 21, (doc, MAIN), &[w.id("tX")]);
    for (missing, broken_r) in [(w.id("tX"), false), (q.id, false), (q.id, true)] {
        let (_dir, mut store) = create(DeliveryBudget::default());
        let at = deliver(
            &mut store,
            &[w.get("g1"), w.get("c0"), w.get("t0"), w.get("tX"), &q],
        )
        .position();
        deliver(&mut store, &[&next]);
        let reader = store.reader();
        let groups = [group, group];
        assert_eq!(
            open(&reader, at, &groups).heads(),
            &[[q.id].into(), [q.id].into()]
        );
        store.test_edit_raw_row("ops", &missing.0, None).unwrap();
        if broken_r {
            store.test_remove_replay_row(w.id("tX")).unwrap();
        }
        let reason = if broken_r {
            "reach_R_op"
        } else {
            "delivery admission"
        };
        let opened = reader.delivery_heads(at, &groups);
        assert!(
            matches!(opened, Err(StoreError::StoreCorrupt(r)) if r == reason),
            "{opened:?}"
        );
        assert!(matches!(
            reader.delivery_heads(at, &groups),
            Err(StoreError::StoreStopped)
        ));
    }
}

#[test]
fn an_empty_proposal_still_checks_the_main_admission_at_tip() {
    let w = World::build();
    let (_dir, mut store) = create(DeliveryBudget::default());
    deliver(&mut store, &[w.get("g1"), w.get("c0"), w.get("t0")]);
    let reader = store.reader();
    let groups = [(w.get("t0").op.target, branch("B"))];
    assert_eq!(
        reader.delivery_tip_heads(&groups).unwrap().heads(),
        &[[w.id("t0")].into()]
    );
    store.test_edit_raw_row("ops", &w.id("t0").0, None).unwrap();
    assert!(matches!(
        reader.delivery_tip_heads(&groups),
        Err(StoreError::StoreCorrupt("delivery admission"))
    ));
    assert!(matches!(
        reader.initialized(),
        Err(StoreError::StoreStopped)
    ));
}

#[test]
fn missing_later_admission_preserves_position_and_heads() {
    let w = World::build();
    let (_dir, mut store) = create(DeliveryBudget::default());
    let reader = store.reader();
    let doc = w.get("t0").op.target;
    let at = deliver(&mut store, &[w.get("g1"), w.get("c0"), w.get("t0")]).position();
    let mut state = open(&reader, at, &[(doc, MAIN), (doc, branch("B"))]);
    let old = state.heads().to_vec();
    // The first admission replaces t0 in both slots before the second read fails.
    let proposal = make(&w, 1, (doc, branch("B")), &[]);
    let commit = deliver(&mut store, &[w.get("tX"), &proposal]);
    assert_eq!(commit.admissions[0].id, w.id("tX"));
    assert_eq!(commit.admissions[1].id, proposal.id);
    store
        .test_edit_raw_row("ops", &proposal.id.0, None)
        .unwrap();
    assert!(matches!(
        reader.advance_delivery(&mut state),
        Err(StoreError::StoreCorrupt("delivery admission"))
    ));
    assert_eq!(state.position(), at);
    assert_eq!(state.heads(), old);
    // A read that found corruption stopped the store.
    assert!(matches!(
        reader.delivery_commit(at),
        Err(StoreError::StoreStopped)
    ));
}

#[test]
fn a_commit_read_back_needs_its_records() {
    let w = World::build();
    let (_dir, mut store) = create(DeliveryBudget::default());
    let reader = store.reader();
    let at = deliver(&mut store, &[w.get("g1"), w.get("c0")]).position();
    deliver(&mut store, &[w.get("t0"), w.get("tX")]);
    store.test_edit_raw_row("ops", &w.id("tX").0, None).unwrap();
    assert!(matches!(
        reader.delivery_commit(at),
        Err(StoreError::StoreCorrupt("delivery admission"))
    ));
}
