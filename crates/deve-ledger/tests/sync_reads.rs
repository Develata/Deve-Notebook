//! S1 reads against a plain scan of recorded originals.
#![cfg(all(feature = "testkit", feature = "store"))]
mod common;
mod harness;
mod support;
use deve_ledger as reference_crate;
#[allow(dead_code)]
#[path = "p2d_fixture/group_f.rs"]
mod group_f;

use deve_ledger::{
    State,
    store::{Limits, Options, Reader, Store},
};
use deve_model::{Frontier, IntentId, Target};
use harness::{Rng, descriptor, frame, signed};
use support::{World, branch, repo};

#[test]
fn position_counts_only_the_lookups_reached() {
    let dir = group_f::Directory::new();
    let mut store = Store::create(
        &dir.0,
        &descriptor(),
        repo("R1"),
        Options::default(),
        &|| Some(42),
    )
    .unwrap();
    let reader = store.reader();
    Reader::take_sync_row_reads();
    assert_eq!(reader.at_cut(|v| v.delivery_position()).unwrap().number, 0);
    assert_eq!(Reader::take_sync_row_reads(), 4);
    store
        .test_edit_raw_row("counters", b"next_commit", Some(&[0]))
        .unwrap();
    Reader::take_sync_row_reads();
    assert!(matches!(
        reader.at_cut(|v| v.delivery_position()),
        Err(deve_ledger::store::StoreError::StoreCorrupt(
            "record version"
        ))
    ));
    assert_eq!(Reader::take_sync_row_reads(), 1);
}

#[test]
fn raw_rows_and_prefix_match_scan() {
    let w = World::build();
    for seed in 0..5 {
        let dir = group_f::Directory::new();
        let clock = &|| Some(42);
        let mut store = Store::create(
            &dir.0,
            &descriptor(),
            repo("R1"),
            Options {
                limits: Limits::uniform(6),
                ..Default::default()
            },
            clock,
        )
        .unwrap();
        let reader = store.reader();
        let zero = reader.live_tip(&[]).unwrap().position;
        let mut rng = Rng::new(seed);
        let mut ops = ["g1", "c0", "t0", "tX", "g7", "s9", "n2", "n3"]
            .map(|n| w.get(n).clone())
            .to_vec();
        for i in 0..21 {
            let mut op = w.get("tX").op.clone();
            op.intent = IntentId::from_u64(900 + i);
            if i % 2 == 0 {
                op.branch = branch("B");
            }
            op.parents = [if i < 2 {
                w.id("t0")
            } else {
                ops[8 + rng.below(i as usize)].id
            }]
            .into();
            ops.push(signed(op, "D1"));
        }
        let frames = ops.iter().map(frame).collect::<Vec<_>>();
        store
            .deliver_batch(&frames.iter().map(Vec::as_slice).collect::<Vec<_>>(), clock)
            .unwrap();
        let rows = store.ops().unwrap();
        assert!(rows.iter().any(|r| matches!(r.1, State::Held(_))));
        assert!(rows.iter().any(|r| matches!(r.1, State::Rejected(_))));
        assert!(rows.contains(&(w.id("n3"), State::Parked)));
        assert!(!rows.iter().any(|r| r.0 == w.id("n2")));
        let admitted = |id| rows.contains(&(id, State::Admitted));
        let mut pending: Vec<_> = rows
            .iter()
            .filter(|r| r.1 != State::Admitted)
            .map(|r| r.0)
            .collect();
        pending.sort();
        let mut raw = Vec::new();
        let mut repos = Vec::new();
        let mut heights = std::collections::BTreeMap::new();
        for s in ops.iter().filter(|s| admitted(s.id)) {
            let height =
                s.op.parents
                    .iter()
                    .chain(s.op.auth_deps.iter())
                    .map(|d| heights[d] + 1u64)
                    .max()
                    .unwrap_or(0);
            heights.insert(s.id, height);
            if s.op.target == Target::Repository {
                repos.push((height, s.id));
            } else if !ops.iter().any(|t| {
                admitted(t.id) && t.op.branch == s.op.branch && t.op.parents.contains(&s.id)
            }) {
                raw.push((s.op.target, s.op.branch, s.id));
            }
        }
        assert!(raw.iter().any(|r| r.1 == branch("B")));
        let mut tip = reader.delivery_commit(zero).unwrap().unwrap().unwrap();
        assert!(tip.follows(zero));
        tip.admissions.swap(0, 1);
        assert!(!tip.follows(zero));
        tip.admissions.swap(0, 1);
        assert_eq!(
            tip.admissions.iter().map(|a| a.id).collect::<Vec<_>>(),
            ops.iter()
                .filter(|s| admitted(s.id))
                .map(|s| s.id)
                .collect::<Vec<_>>()
        );
        reader
            .at_cut(|cut| {
                Reader::take_sync_row_reads();
                assert_eq!(cut.delivery_position()?, tip.position());
                assert_eq!(Reader::take_sync_row_reads(), 4);
                let mut actual = Vec::new();
                cut.visit_raw_heads(|t, b, id| {
                    actual.push((t, b, id));
                    Ok(true)
                })?;
                assert_eq!(actual.len(), raw.len());
                assert_eq!(Reader::take_sync_row_reads(), raw.len());
                for r in &raw {
                    assert!(actual.contains(r));
                }
                let mut visited = 0;
                cut.visit_raw_heads(|_, _, _| {
                    visited += 1;
                    Ok(false)
                })?;
                assert_eq!(visited, 1);
                assert_eq!(Reader::take_sync_row_reads(), 1);
                let mut order = Vec::new();
                cut.visit_history(Target::Repository, None, |h, id| {
                    order.push((h, id));
                    Ok(true)
                })?;
                assert_eq!(order, repos);
                for cap in [0, 1, pending.len()] {
                    let mut ids = Vec::new();
                    cut.visit_pending_ids(cap, |id| {
                        ids.push(id);
                        true
                    })?;
                    assert_eq!(Reader::take_sync_row_reads(), ids.len());
                    assert_eq!(ids, &pending[..pending.len().min(cap + 1)]);
                }
                let cover: Frontier = raw
                    .iter()
                    .map(|r| r.2)
                    .chain(repos.iter().map(|r| r.1))
                    .collect();
                let mut query = cut.frontier_l(&cover);
                for (s, f) in ops.iter().zip(&frames) {
                    let state = rows.iter().find(|r| r.0 == s.id).map(|r| r.1);
                    assert_eq!(cut.record_state(s.id)?, state);
                    assert_eq!(cut.admitted_height(s.id)?, heights.get(&s.id).copied());
                    assert_eq!(cut.original(s.id, |raw| raw == f)?, state.map(|_| true));
                    assert_eq!(
                        Reader::take_sync_row_reads(),
                        3 + usize::from(state.is_some()) + usize::from(admitted(s.id))
                    );
                    assert_eq!(query.contains(s.id)?, admitted(s.id).then_some(true));
                }
                let work = query.work();
                assert!(work.op_rows + work.node_rows <= (ops.len() * cover.len() * 70) as u64);
                Ok(())
            })
            .unwrap();
    }
}
