//! Reproduce with experiments/sync-model/rust_fixture.py.
use super::*;
use crate::support::{World, hex};
use crate::sync::tests::{capture, create, put};
use deve_ledger::{encode, op_id, store::Options};
use deve_model::IntentId;
use serde_json::{Value, json};

fn raw(id: &OpId) -> String {
    hex(&id.0)
}

fn target(k: Key) -> String {
    match k[0] {
        0 => "repo".into(),
        1 => "tree".into(),
        _ => hex(&k[1..]),
    }
}

fn ledger(w: &World, export: bool) -> Value {
    let (_da, mut a) = create(Options {
        simulated: &[2],
        ..Default::default()
    });
    let (_db, mut b) = create(Default::default());
    put(
        &mut a,
        w,
        &["g1", "c0", "t0", "tX", "g7", "g2", "k1", "AN2", "AN3", "n5"],
    );
    put(&mut b, w, &["g1", "c0", "k1"]);
    let source = capture(&a, 2);
    let receiver = capture(&b, 2);
    let hit = |id| [w.id("g1"), w.id("c0"), w.id("t0"), w.id("k1"), w.id("AN2")].contains(&id);
    if export {
        let mut rows = Vec::new();
        for (id, _) in a.ops().unwrap() {
            let op = a.op(&id).unwrap().unwrap();
            let (height, size) = a
                .reader()
                .at_cut(|v| Ok((v.admitted_height(id)?.unwrap(), slot(&v, id)?.bytes)))
                .unwrap();
            rows.push(json!({"id":raw(&id),"height":height,"target":target(key(op.target)),
            "parents":op.parents.iter().map(raw).collect::<Vec<_>>(),"auth":op.auth_deps.iter().map(raw).collect::<Vec<_>>(),
            "branch":hex(&op.branch.0),"bytes":size,"record":b.state(&id).unwrap().is_some(),"rules":op.rules,"hit":hit(id)}));
        }
        rows.sort_by_key(|v| v["height"].as_u64());
        println!("SMALL {}", json!(rows));
    }
    let search = source.compare(&receiver).unwrap();
    let common = search.common.iter().map(raw).collect::<Vec<_>>();
    let residual = search
        .residual
        .iter()
        .map(|(_, id)| raw(id))
        .collect::<Vec<_>>();
    let plan = source
        .ordered(&receiver, search, receiver.pending.as_deref(), |id| {
            Some(hit(id))
        })
        .unwrap();
    let covers: BTreeMap<_, _> = source
        .covers
        .iter()
        .map(|(&k, ids)| (target(k), ids.iter().map(raw).collect::<Vec<_>>()))
        .collect();
    let pages = plan
        .pages()
        .iter()
        .map(|p| {
            json!([
                p.mode == Mode::Direct,
                p.slots.iter().map(|s| raw(&s.id)).collect::<Vec<_>>()
            ])
        })
        .collect::<Vec<_>>();
    json!({"covers":covers,"common":common,"residual":residual,"pages":pages})
}

// Use the model's author schedule and DAG. Hash actual v1 edit bodies
// for tie-breaking, with the same external creation witness on roots.
// The typing model counts text vertices only, excluding that shared base.
fn typing(w: &World, schedule: &str, writers: usize, export: bool) -> Value {
    assert_eq!(schedule.len(), 20000);
    let mut tips = vec![Ids::new(); writers];
    let mut delayed = VecDeque::<(usize, OpId)>::new();
    let mut graph = BTreeMap::<OpId, Vertex>::new();
    let mut heads = Ids::new();
    let mut admitted = Ids::new();
    for (i, author) in schedule.bytes().enumerate() {
        if delayed.len() == writers {
            let (prior, id) = delayed.pop_front().unwrap();
            for (j, set) in tips.iter_mut().enumerate() {
                if j != prior {
                    for d in &graph[&id].deps {
                        set.remove(d);
                    }
                    set.insert(id);
                }
            }
        }
        let j = usize::from(author - b'0');
        let mut op = w.get("t0").op.clone();
        op.intent = IntentId::from_u64(100_000 + i as u64);
        op.parents = tips[j].iter().copied().collect();
        if !op.parents.is_empty() {
            op.auth_deps = Frontier::root();
        }
        let id = op_id(&encode(&op));
        let deps: Vec<_> = op.parents.iter().copied().collect();
        let height = deps.iter().map(|d| graph[d].height + 1).max().unwrap_or(0);
        if export {
            println!(
                "EDIT {writers} {} {height} {}",
                raw(&id),
                deps.iter().map(raw).collect::<Vec<_>>().join(" ")
            );
        }
        for d in &deps {
            heads.remove(d);
        }
        heads.insert(id);
        graph.insert(id, Vertex { height, deps });
        tips[j] = Ids::from([id]);
        delayed.push_back((j, id));
        if i < 10000 {
            admitted.insert(id);
        }
    }
    let result = search(
        &Covers::from([([0; 33], heads)]),
        &Covers::from([([0; 33], admitted.clone())]),
        256,
        Budget::new(64 << 20),
        |id, _| {
            let v = &graph[&id];
            Ok((
                Vertex {
                    height: v.height,
                    deps: v.deps.clone(),
                },
                v.deps.len(),
            ))
        },
        |ids| Ok(ids.iter().map(|id| admitted.contains(id)).collect()),
    )
    .unwrap();
    let mut stack = result.common.iter().copied().collect::<Vec<_>>();
    let mut closed = Ids::new();
    while let Some(id) = stack.pop() {
        if closed.insert(id) {
            stack.extend(&graph[&id].deps);
        }
    }
    assert!(closed.is_subset(&admitted));
    json!([result.rounds, result.probes, graph.len() - closed.len()])
}

#[test]
fn rust_fixture() {
    let export = std::env::var_os("SYNC_EXPORT").is_some();
    let w = World::build();
    let mut actual = json!({"ledger":ledger(&w,export)});
    let schedules = include_str!("../../../../../experiments/sync-model/writers.txt");
    for (writers, line) in [2, 5].into_iter().zip(schedules.lines()) {
        actual[writers.to_string()] = typing(&w, line, writers, export);
    }
    if !export {
        let expected: Value = serde_json::from_str(include_str!(
            "../../../../../experiments/sync-model/expected.json"
        ))
        .unwrap();
        assert_eq!(actual, expected);
    }
}
