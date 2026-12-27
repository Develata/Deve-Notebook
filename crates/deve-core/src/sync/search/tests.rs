use super::*;

#[test]
fn two_target_digest() {
    // python3 -B experiments/sync-model/rust_fixture.py --digest
    let target = |suffix| {
        let mut key = [suffix; 33];
        key[..2].copy_from_slice(&[2, 0xa5]);
        key
    };
    let covers = Covers::from([
        (target(2), Ids::from([OpId([7; 32])])),
        (target(1), Ids::from([OpId([9; 32]), OpId([3; 32])])),
    ]);
    assert_eq!(
        crate::support::hex(&digests(&covers)[0xa5]),
        "4561f02b93e8686361ad142b61e6c9073c0ac2da181443310deb8da5737674f4"
    );
}

type Graph = BTreeMap<OpId, Vec<OpId>>;

fn run(graph: &Graph, heads: Ids, admitted: &Ids) -> Search {
    let n = graph.len();
    let h = heads.difference(admitted).count();
    let d = n - admitted.len();
    let edges: usize = graph
        .iter()
        .filter(|(id, _)| !admitted.contains(id))
        .map(|(_, v)| v.len())
        .sum();
    let mut probed = Ids::new();
    let mut result = search(
        &Covers::from([([0; 33], heads.clone())]),
        &if admitted.is_empty() {
            Covers::new()
        } else {
            Covers::from([([0; 33], admitted.clone())])
        },
        2,
        Budget::new(64 << 20),
        |id, _| {
            let deps = graph[&id].clone();
            Ok((
                Vertex {
                    height: u64::MAX - u64::from_be_bytes(id.0[24..].try_into().unwrap()),
                    deps: deps.clone(),
                },
                deps.len(),
            ))
        },
        |ids| {
            assert!(!ids.is_empty() && ids.len() <= 2 && ids.is_sorted());
            Ok(ids
                .iter()
                .map(|id| {
                    assert!(probed.insert(*id));
                    admitted.contains(id)
                })
                .collect())
        },
    )
    .unwrap();
    let mut c = Ids::new();
    for (id, deps) in graph {
        if result.common.contains(id) || c.contains(id) {
            c.insert(*id);
            c.extend(deps);
        }
    }
    assert!(c.is_subset(admitted));
    let m = n - c.len();
    assert!(
        m >= d && m <= n.min((2 * d).saturating_sub(1)),
        "d={d} m={m}"
    );
    assert!(result.probes <= edges.min(n - heads.len()));
    assert!(result.rounds <= result.probes.min(d - h + 1));
    result.residual = graph
        .keys()
        .filter(|id| !c.contains(id))
        .map(|id| (0, *id))
        .collect();
    result
}

#[test]
fn all_four_vertex_dags_and_record_subsets() {
    for code in 0..729 {
        let mut graph = Graph::new();
        let mut heads = Ids::new();
        let mut edges = code;
        for i in (1..=4).rev() {
            let id = OpId::from_u64(i);
            heads.insert(id);
            let mut lists = [vec![], vec![]];
            for j in i + 1..=4 {
                let d = OpId::from_u64(j);
                match edges % 3 {
                    1 => {
                        heads.remove(&d);
                        lists[0].push(d);
                    }
                    2 => lists[1].push(d),
                    _ => {}
                }
                edges /= 3;
            }
            graph.insert(id, lists.concat());
        }
        for mask in 0..16 {
            let mut a = Ids::new();
            for (i, (&id, deps)) in graph.iter().rev().enumerate() {
                if mask & (1 << i) != 0 && deps.iter().all(|d| a.contains(d)) {
                    a.insert(id);
                }
            }
            let s = run(&graph, heads.clone(), &a);
            let records: Ids = graph
                .keys()
                .rev()
                .enumerate()
                .filter_map(|(i, id)| (mask & (1 << i) != 0).then_some(*id))
                .collect();
            let exceptions = records.difference(&a).copied().collect::<Vec<_>>();
            for hits in 0..16 {
                let mut marked = Ids::new();
                let mut end = records.clone();
                for (_, id) in s.residual.iter().rev() {
                    let bit = u64::from_be_bytes(id.0[24..].try_into().unwrap()) - 1;
                    let mode = plan::choose(
                        Some(hits & (1 << bit) != 0),
                        Some(&exceptions),
                        &mut marked,
                        *id,
                        graph[id].iter(),
                    );
                    if mode == Mode::Direct || !end.contains(id) {
                        assert!(graph[id].iter().all(|d| end.contains(d)));
                        end.insert(*id);
                    }
                }
                assert_eq!(end.len(), 4);
            }
        }
    }
}

#[test]
fn seeded_forks_and_tight_chain() {
    let mut seed = 142u64;
    for trial in 0..50 {
        let mut graph = Graph::new();
        let mut heads = Ids::new();
        let mut a = Ids::new();
        for i in (1..=100).rev() {
            let id = OpId::from_u64(i);
            heads.insert(id);
            if i > 32 {
                a.insert(id);
            }
            let mut deps = Vec::new();
            for j in i + 1..=100 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                if if trial == 0 {
                    j == i + 1
                } else {
                    seed >> 59 == 0
                } {
                    let d = OpId::from_u64(j);
                    heads.remove(&d);
                    deps.push(d);
                }
            }
            graph.insert(id, deps);
        }
        let s = run(&graph, heads, &a);
        if trial == 0 {
            assert_eq!((s.rounds, s.probes, s.residual.len()), (6, 6, 63));
        }
    }
}

#[test]
fn directory_threshold_and_short_answers() {
    for count in [0, 256, 257] {
        let ids: Ids = (0..count).map(OpId::from_u64).collect();
        let mut source = Covers::new();
        if count != 0 {
            source.insert([0; 33], ids.clone());
        }
        let result = search(
            &source,
            &source,
            4,
            Budget::new(1 << 20),
            |_, _| unreachable!(),
            |page| Ok(vec![true; page.len()]),
        )
        .unwrap();
        assert_eq!(result.sent_heads, if count == 256 { 256 } else { 0 });
        assert_eq!(result.probes, 0);
        assert_eq!(result.common.len(), ids.len());
    }
    let ids = Ids::from([OpId([0; 32])]);
    assert!(matches!(
        negatives(&[&ids], 1, &mut |_| Ok(Vec::new()), &mut Ids::new()),
        Err(Error::Invalid)
    ));
}

#[test]
fn reserve_before_an_unpaid_fork() {
    let [a, b, c, x, y, z] = [1, 2, 3, 4, 5, 6].map(OpId::from_u64);
    let graph = Graph::from([
        (a, vec![b]),
        (b, vec![c]),
        (c, vec![x, y, z]),
        (x, vec![]),
        (y, vec![]),
        (z, vec![]),
    ]);
    let s = run(&graph, Ids::from([a]), &Ids::from([c, x, y, z]));
    assert_eq!((s.probes, s.residual.len()), (2, 2));
}
