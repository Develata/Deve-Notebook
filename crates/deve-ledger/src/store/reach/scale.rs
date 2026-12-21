use super::{Paired, Rng};
use crate as reference_crate;
use crate::store::{Store, disk::Tab};
use deve_model::{Frontier, NodeId, OpId, Target};
use redb::{ReadableDatabase, ReadableTable, ReadableTableMetadata};
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

#[path = "../../../tests/p2d_fixture/group_f.rs"]
mod fixture;
use fixture::{Directory, Frame, Stream, batch_options, ingest};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Space {
    leaves: u64,
    branches: u64,
    d44: u64,
    rows: u64,
}

fn compare_p1(history: &[Frame], store: &Store, seed: u64) -> (Space, [u64; 2]) {
    let mut map = HashMap::<OpId, u32>::new();
    let mut children = vec![0; history.len()];
    let mut several_parents = 0;
    let mut paired = [Paired::new(), Paired::new()];
    let mut total = Space::default();
    let mut max = Space::default();
    let mut docs = HashMap::<NodeId, (u64, Space)>::new();
    for (i, f) in history.iter().enumerate() {
        several_parents += u64::from(f.op.parents.len() > 1);
        let parents: Vec<_> = f.op.parents.iter().map(|id| map[id]).collect();
        for &p in &parents {
            children[p as usize] += 1;
        }
        let l: Vec<_> = parents
            .iter()
            .copied()
            .chain(f.op.auth_deps.iter().map(|id| map[id]))
            .collect();
        let mut op = Space::default();
        for (pair, deps) in paired.iter_mut().zip([&l, &parents]) {
            let (leaves, branches, row) = pair.add(deps, parents.len());
            op.leaves += leaves;
            op.branches += branches;
            op.d44 += 32 + 24 * leaves + 36 * branches;
            op.rows += 51
                + 8 * u64::from(row.root.is_some())
                + 34 * leaves
                + 43 * branches
                + 17 * u64::from(row.pos == 0);
        }
        total.leaves += op.leaves;
        total.branches += op.branches;
        total.d44 += op.d44;
        total.rows += op.rows;
        max.leaves = max.leaves.max(op.leaves);
        max.branches = max.branches.max(op.branches);
        max.d44 = max.d44.max(op.d44);
        max.rows = max.rows.max(op.rows);
        if let Target::Doc(doc) = f.op.target {
            let (n, space) = docs.entry(doc).or_default();
            *n += 1;
            space.leaves += op.leaves;
            space.d44 += op.d44;
            space.rows += op.rows;
        }
        map.insert(f.id, i as u32);
    }

    use crate::store::bytes::Reader;
    use crate::store::disk::{ReadRows, Value};
    use redb::AccessGuard;
    let txn = store.db.begin_read().unwrap();
    let rows = ReadRows::read(&txn).unwrap();
    let mut chain_counts = [0; 2];
    let mut rng = Rng(seed);
    for (side, (op_tab, chain_tab, node_tab)) in [
        (Tab::ReachLOp, Tab::ReachLChain, Tab::ReachLNode),
        (Tab::ReachROp, Tab::ReachRChain, Tab::ReachRNode),
    ]
    .into_iter()
    .enumerate()
    {
        let expected = &paired[side].port;
        let mut extensions = 0u64;
        for (f, expected) in history.iter().zip(&expected.ops) {
            let row: AccessGuard<'_, Value> = rows.required(op_tab, &f.id.0).unwrap();
            let mut r = Reader::versioned(row.value()).unwrap();
            assert_eq!(r.u64().unwrap(), expected.chain);
            let pos = r.u64().unwrap();
            assert_eq!(pos, expected.pos);
            extensions += u64::from(pos != 0);
        }
        let k = history.len() as u64 - extensions;
        assert_eq!(rows[chain_tab].len().unwrap(), k);
        for (i, entry) in rows[chain_tab].iter().unwrap().enumerate() {
            let (key, _) = entry.unwrap();
            assert_eq!(key.value(), &(i as u64).to_be_bytes());
        }
        chain_counts[side] = k;
        let tag_counts = rows[node_tab]
            .iter()
            .unwrap()
            .map(|e| e.unwrap().1.value()[1])
            .fold([0u64; 3], |mut counts, tag| {
                counts[tag as usize] += 1;
                counts
            });
        assert_eq!(tag_counts, [0, expected.leaves, expected.branches]);
        // Compare sampled stored lookups with the index used by the P1 oracle.
        let cut = store.test_read().unwrap();
        for _ in 0..40 {
            let f = &history[rng.next() as usize % history.len()];
            let g = &history[rng.next() as usize % history.len()];
            let ps: Vec<_> =
                f.op.parents
                    .iter()
                    .chain(f.op.auth_deps.iter().filter(|_| side == 0))
                    .map(|id| map[id])
                    .collect();
            let r = paired[side].p1.in_past(&ps, map[&g.id]).0;
            assert_eq!(
                cut.test_membership(f.id, &f.op, g.id, side == 1).unwrap(),
                r
            );
        }
    }

    println!(
        "F stream={} chains={chain_counts:?} per_1000={:?} multi_parents={several_parents} multi_children={}",
        history.len(),
        chain_counts.map(|n| n as f64 * 1000.0 / history.len() as f64),
        children.into_iter().filter(|&n| n > 1).count()
    );
    let mut doc_costs = BTreeMap::<(u64, u64, u64, u64), u64>::new();
    for (ops, space) in docs.into_values() {
        *doc_costs
            .entry((ops, space.leaves, space.d44, space.rows))
            .or_default() += 1;
    }
    println!(
        "F stream={} D44_bytes/additional_leaf_rows+full_logical total={total:?} maxima={max:?} doc_cost_histogram(ops, leaves, D44_bytes, full_bytes)={doc_costs:?}",
        history.len()
    );

    let mut full = 0;
    let mut physical = 0;
    for &tab in Tab::ALL.iter().filter(|t| t.name().starts_with("reach_")) {
        let stats = rows[tab].stats().unwrap();
        let logical = rows[tab]
            .iter()
            .unwrap()
            .map(|e| {
                let (k, v) = e.unwrap();
                (k.value().len() + v.value().len()) as u64
            })
            .sum::<u64>();
        let held = stats.stored_bytes() + stats.metadata_bytes() + stats.fragmented_bytes();
        full += logical;
        physical += held;
        println!(
            "F {} table={} full={} stored={} metadata={} fragmented={} leaf_pages={} branch_pages={}",
            history.len(),
            tab.name(),
            logical,
            stats.stored_bytes(),
            stats.metadata_bytes(),
            stats.fragmented_bytes(),
            stats.leaf_pages(),
            stats.branch_pages()
        );
    }
    assert_eq!(full, total.rows);
    println!(
        "F {} per_op D44={:.3} leaves={:.5} full={:.3} redb={:.3} redb/D44={:.3} exceeds_4x={}",
        history.len(),
        total.d44 as f64 / history.len() as f64,
        total.leaves as f64 / history.len() as f64,
        full as f64 / history.len() as f64,
        physical as f64 / history.len() as f64,
        physical as f64 / total.d44 as f64,
        physical > 4 * total.d44
    );
    (total, chain_counts)
}

fn group_f(len: usize) {
    fixture::group_f(len, false, |frames, store| {
        compare_p1(frames, store, 0x0630).1
    });
}

#[test]
fn group_f_1k() {
    group_f(1_000);
}
#[test]
fn group_f_10k() {
    group_f(10_000);
}
#[test]
#[ignore = "100,000 admitted operations and a P1 comparison"]
fn group_f_100k() {
    group_f(100_000);
}

fn ordinary_anchor(n: usize) -> (Directory, Stream, Store, Frontier, Frame) {
    let dir = Directory::new();
    let mut stream = Stream::new();
    let first = stream.grant(None);
    let grant = first.id;
    let mut frames = vec![first];
    let mut heads = Vec::new();
    let mut tree = None;
    for _ in 0..n {
        let create = stream.create_doc(grant, tree);
        let doc = create.id;
        tree = Some(doc);
        frames.push(create);
        let mut head = None;
        for _ in 0..3 {
            let auth = if head.is_none() {
                [doc, grant].into()
            } else {
                [grant].into()
            };
            let text = stream.edit(doc, grant, head.into_iter().collect(), auth);
            head = Some(text.id);
            frames.push(text);
        }
        heads.push(head.unwrap());
    }
    let frontier: Frontier = heads.into_iter().collect();
    let anchor = stream.anchor(grant, [grant].into(), frontier.clone(), frontier.clone());
    let mut store = Store::create(
        &dir.0,
        &stream.descriptor,
        stream.pin,
        batch_options(),
        &|| None,
    )
    .unwrap();
    store.set_shadow_oracle(false);
    ingest(&mut store, &frames);
    (dir, stream, store, frontier, anchor)
}

#[test]
fn ordinary_anchor_store_reads() {
    let n = 16;
    let (_dir, _, store, frontier, _) = ordinary_anchor(n);
    store
        .reader()
        .at_cut(|cut| {
            let work = cut.test_frontier(&frontier, false)?.work();
            assert_eq!(
                (work.map_op_rows, work.map_node_rows),
                (n as u64, 2 * n as u64 + 1)
            );
            assert_eq!(work.op_rows + work.node_rows, 3 * n as u64 + 1);
            Ok(())
        })
        .unwrap();
}

#[test]
#[ignore = "repository-wide anchor with 100 million literal pairs"]
fn group_c_repository_wide_anchor_from_disk() {
    let (dir, stream, store, frontier, anchor) = ordinary_anchor(10_000);
    store.close().unwrap();
    for (name, mode) in [
        ("NotInPast", None),
        ("literal", Some(false)),
        ("scan", Some(true)),
    ] {
        let store = Store::open(&dir.0, stream.pin, batch_options(), &|| None).unwrap();
        let cut = store.test_read().unwrap();
        let start = Instant::now();
        let (answer, work) = match mode {
            None => cut.test_anchor_past(&frontier, &anchor.op).unwrap(),
            Some(scan) => cut.test_antichain_work(&frontier, scan).unwrap(),
        };
        let elapsed = start.elapsed();
        assert!(answer);
        match mode {
            None => assert_eq!((work.probes, work.node_rows), (0, 0)),
            Some(false) => assert_eq!(work.literal_lookups, 10_000 * 9_999),
            Some(true) => assert_eq!(work.scan_entries, 20_000),
        }
        println!(
            "C I6-like {name} elapsed_us={} {work:?} fresh redb open, OS page cache retained",
            elapsed.as_micros()
        );
    }
}
