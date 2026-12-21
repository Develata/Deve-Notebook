use super::*;
use crate::store::reach::map::{Aggregate, Build, Inclusive, Maxima};
use deve_model::{Frontier, OpId};
use proptest::prelude::*;
use std::cell::Cell;

fn push_op(m: &mut Memory, deps: &[u32], parents: usize) -> u32 {
    let id = m.ops.len() as u32;
    add(m, deps, parents, Choice::Policy);
    id
}

struct Count<'a>(&'a Memory, Cell<usize>);
impl Nodes for Count<'_> {
    fn node(&self, id: Id) -> Result<Node> {
        self.1.set(self.1.get() + 1);
        self.0.node(id)
    }
}

fn build<A: Aggregate>(m: &Memory, set: &[u32], budget: usize) -> (Option<A>, usize, usize) {
    let pool = map::Pool::default();
    pool.set(budget);
    let Some(mut b) = Build::new(set.len(), &pool) else {
        return (None, 0, 0);
    };
    for (i, &v) in set.iter().enumerate() {
        if !b.member(OpId::from_u64(v.into()), m.ops[v as usize]) {
            return (None, i + 1, 0);
        }
    }
    let count = Count(m, Cell::new(0));
    (
        b.finish(&count).unwrap().map(|(a, _)| a),
        set.len(),
        count.1.get(),
    )
}

fn cost(m: &Memory, ids: &[u32], expected: usize) {
    let (map, n, reads) = build::<Inclusive>(m, ids, usize::MAX);
    assert!(map.is_some());
    assert_eq!((n, reads), (ids.len(), expected));
    let (_, n, reads) = build::<Maxima>(m, ids, usize::MAX);
    assert_eq!((n, reads), (ids.len(), expected));
}

#[test]
fn empty_shared_and_ordinary() {
    let mut m = Memory::default();
    cost(&m, &[], 0);
    let grants: Vec<_> = (0..32).map(|_| push_op(&mut m, &[], 0)).collect();
    cost(&m, &grants, 0);
    let mut p = push_op(&mut m, &grants, 0);
    let same: Vec<_> = (0..32)
        .map(|_| {
            p = push_op(&mut m, &[p], 1);
            p
        })
        .collect();
    cost(&m, &same, 63);
    let mut doc = push_op(&mut m, &[0], 0);
    let heads: Vec<_> = (0..128)
        .map(|_| {
            doc = push_op(&mut m, &[doc], 1);
            push_op(&mut m, &[doc], 0)
        })
        .collect();
    cost(&m, &heads, 257);
}

fn dense(n: u32) -> (Memory, Vec<u32>) {
    let mut m = Memory::default();
    let heads = (0..n)
        .map(|_| {
            let g = push_op(&mut m, &[], 0);
            let d = push_op(&mut m, &[g], 0);
            let siblings: Vec<_> = (1..n).map(|_| push_op(&mut m, &[d], 0)).collect();
            push_op(&mut m, &siblings, siblings.len())
        })
        .collect();
    (m, heads)
}

#[test]
fn dense_and_shared_ancestry_counterexamples() {
    let n = 32;
    let (m, heads) = dense(n);
    cost(&m, &heads, (2 * n * n - n) as usize);
    for joins in [false, true] {
        let mut m = Memory::default();
        push_op(&mut m, &[], 0);
        let docs: Vec<_> = (0..n).map(|_| push_op(&mut m, &[0], 0)).collect();
        let deps = if joins {
            (0..2)
                .map(|i| {
                    let half: Vec<_> = docs.iter().skip(i).step_by(2).copied().collect();
                    push_op(&mut m, &half, half.len())
                })
                .collect()
        } else {
            docs
        };
        let heads: Vec<_> = (0..n).map(|_| push_op(&mut m, &deps, 0)).collect();
        let (_, _, nodes) = build::<Inclusive>(&m, &heads, usize::MAX);
        assert!((n * n..=n * n + n + 1).contains(&(nodes as u32)));
        if !joins {
            assert_eq!(nodes, (n * n + n + 1) as usize);
        }
        cost(&m, &heads, nodes);
        for budget in [0, 4096, usize::MAX] {
            let (map, _, _) = build::<Inclusive>(&m, &heads, budget);
            for row in &m.ops {
                let old = membership(&m, &heads, *row);
                assert!(old);
                assert_eq!(map.as_ref().map_or(old, |a| a.contains(*row)), old);
            }
        }
    }
}

#[cfg(feature = "testkit")]
#[test]
fn allocated_capacity_including_growth() {
    use crate::store::tests::allocations::{snapshot, start_peak};
    let (m, ids) = dense(64);
    for limit in [0, 1024, 4096, 16_384, 32_768, 65_536, 131_072, 1 << 20] {
        let before = start_peak();
        let (map, _, reads) = build::<Inclusive>(&m, &ids, limit);
        let peak = snapshot().peak - before;
        assert!(peak <= limit, "{peak} > {limit}");
        if limit == 65536 {
            assert!(map.is_none() && reads > 0);
        }
        if limit == 1 << 20 {
            assert!(map.is_some());
        }
        for row in &m.ops {
            assert!(
                map.as_ref()
                    .map_or_else(|| membership(&m, &ids, *row), |a| a.contains(*row))
            );
        }
        drop(map);
        assert_eq!(snapshot().live, before);
        let before = start_peak();
        drop(build::<Maxima>(&m, &ids, limit));
        assert!(snapshot().peak - before <= limit);
        assert_eq!(snapshot().live, before);
        println!("budget={limit} peak={peak} nodes={reads}");
    }
}

#[test]
fn repeated_edge_checks_bit_order() {
    let m = Memory {
        nodes: vec![
            Node::Leaf { key: 0, pos: 0 },
            Node::Leaf { key: 1, pos: 0 },
            Node::Branch {
                prefix: 0,
                bit: 2,
                left: 0,
                right: 1,
                size: 2,
            },
            Node::Branch {
                prefix: 0,
                bit: 1,
                left: 2,
                right: 1,
                size: 3,
            },
        ],
        ..Memory::default()
    };
    let pool = map::Pool::default();
    pool.set(4096);
    let mut b = Build::<Inclusive>::new(2, &pool).unwrap();
    for root in [3, 2] {
        assert!(b.member(
            OpId::from_u64(root),
            Row {
                chain: root,
                pos: 0,
                root: Some(root),
                leaf: None
            }
        ));
    }
    assert!(matches!(
        b.finish(&m),
        Err(StoreError::StoreCorrupt("reach trie bit order"))
    ));
}

fn compare(m: &Memory, edges: &[Vec<u32>]) {
    let past = truth(edges);
    for mask in 0..1u64 << past.len() {
        let mut ids: Vec<_> = bits(mask).collect();
        let strict = ids.iter().fold(0, |p, &i| p | past[i as usize]);
        let want: Frontier = bits(mask & !strict)
            .map(|i| OpId::from_u64(i.into()))
            .collect();
        for budget in [0, 320, usize::MAX] {
            let (map, _, _) = build::<Inclusive>(m, &ids, budget);
            let (max, _, _) = build::<Maxima>(m, &ids, budget);
            if budget == usize::MAX {
                assert!(map.is_some() && max.is_some());
            }
            let old: Frontier = ids
                .iter()
                .filter(|&&i| {
                    !ids.iter()
                        .any(|&j| j != i && membership(m, &[j], m.ops[i as usize]))
                })
                .map(|&i| OpId::from_u64(i.into()))
                .collect();
            assert_eq!(old, want);
            assert_eq!(max.map_or(old, Maxima::finish), want);
            for (i, &row) in m.ops.iter().enumerate() {
                let probe = membership(m, &ids, row);
                assert_eq!(probe, (strict | mask) & (1 << i) != 0);
                assert_eq!(map.as_ref().map_or(probe, |a| a.contains(row)), probe);
            }
            ids.reverse();
        }
    }
}

#[test]
fn zero_equality_stale_and_same_chain() {
    let mut m = Memory::default();
    let edges = [vec![], vec![0], vec![0, 1], vec![0]];
    for ds in &edges {
        push_op(&mut m, ds, ds.len());
    }
    assert_eq!(trie::get(&m, m.ops[2].root, 0).unwrap(), Some(0));
    compare(&m, &edges);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn every_subset(raw in prop::collection::vec((any::<u8>(),any::<u8>()),1..=7)){
        for replay in [false,true] {
            let mut m=Memory::default();
            let mut edges=Vec::new();
            for (i,&(p,a)) in raw.iter().enumerate(){
                let mask=(1<<i)-1;
                let mut ds:Vec<_>=bits(u64::from(p)&mask).collect();
                let parents=ds.len();
                if !replay {ds.extend(bits(u64::from(a & !p)&mask));}
                push_op(&mut m,&ds,parents);
                edges.push(ds);
            }
            compare(&m,&edges);
        }
    }
}
