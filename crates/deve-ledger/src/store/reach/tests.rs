use super::*;
use trie::Node;

#[path = "p1_oracle.rs"]
mod prototype;
#[cfg(feature = "testkit")]
#[path = "scale.rs"]
mod scale;

#[derive(Clone, Default)]
struct Memory {
    ops: Vec<Row>,
    chains: Vec<u64>,
    nodes: Vec<Node>,
    leaves: u64,
    branches: u64,
}

impl Nodes for Memory {
    fn node(&self, id: Id) -> Result<Node> {
        Ok(self.nodes[id as usize])
    }
}

impl WriteNodes for Memory {
    type Op = u32;

    fn allocate(&mut self, node: Node) -> Result<Id> {
        let id = self.nodes.len() as u64;
        self.nodes.push(node);
        match node {
            Node::Leaf { .. } => self.leaves += 1,
            Node::Branch { .. } => self.branches += 1,
        }
        Ok(id)
    }

    fn remember_leaf(&mut self, op: u32, id: Id) -> Result<()> {
        assert!(self.ops[op as usize].leaf.replace(id).is_none());
        Ok(())
    }
}

impl IndexRows for Memory {
    fn row(&self, id: u32) -> Result<Row> {
        Ok(self.ops[id as usize])
    }

    fn chain_len(&self, chain: u64) -> Result<u64> {
        Ok(self.chains[chain as usize])
    }

    fn new_chain(&mut self) -> Result<u64> {
        let id = self.chains.len() as u64;
        self.chains.push(0);
        Ok(id)
    }

    fn put_row(&mut self, id: u32, row: Row) -> Result<()> {
        assert_eq!(self.ops.len(), id as usize);
        self.ops.push(row);
        Ok(())
    }

    fn put_len(&mut self, chain: u64, len: u64) -> Result<()> {
        self.chains[chain as usize] = len;
        Ok(())
    }
}

struct Paired {
    port: Memory,
    p1: prototype::index::Index,
}

impl Paired {
    fn new() -> Self {
        Self {
            port: Memory::default(),
            p1: prototype::index::Index::with_policy(prototype::index::Policy::OwnDagOnly),
        }
    }

    fn add(&mut self, deps: &[u32], parents: usize) -> (u64, u64, Row) {
        let id = self.port.ops.len() as u32;
        let before = (self.port.leaves, self.port.branches);
        let row = add(&mut self.port, deps, parents, Choice::Policy);
        let (leaves, branches) = (self.port.leaves - before.0, self.port.branches - before.1);
        let cost = self
            .p1
            .push(deps, parents, prototype::index::Choice::Policy);
        assert_eq!(
            row.chain, self.p1.chain[id as usize] as u64,
            "chain at {id}"
        );
        assert_eq!(row.pos, self.p1.pos[id as usize] as u64, "position at {id}");
        assert_eq!(
            (leaves, branches),
            (cost.leaves.into(), cost.branches.into()),
            "new nodes at {id}, deps {deps:?}"
        );
        (leaves, branches, row)
    }
}

fn add(m: &mut Memory, deps: &[u32], parents: usize, choice: Choice) -> Row {
    push(
        m,
        m.ops.len() as u32,
        deps.iter().enumerate().map(|(i, &id)| Dependency {
            id,
            seq: (i < parents).then_some(u64::from(id)),
        }),
        choice,
    )
    .unwrap()
}

fn bits(mut mask: u64) -> impl Iterator<Item = u32> {
    std::iter::from_fn(move || {
        let bit = mask.trailing_zeros();
        if mask == 0 {
            return None;
        }
        mask &= mask - 1;
        Some(bit)
    })
}

fn truth(deps: &[Vec<u32>]) -> Vec<u64> {
    let mut past = Vec::new();
    for ds in deps {
        past.push(
            ds.iter()
                .fold(0, |mask, &d| mask | (1 << d) | past[d as usize]),
        );
    }
    past
}

fn membership(m: &Memory, deps: &[u32], target: Row) -> bool {
    deps.iter()
        .any(|&d| covers(m, m.ops[d as usize], target.chain, target.pos).unwrap())
}

fn shape(m: &Memory) {
    let mut bounds: Vec<(u64, u64, u64, u8)> = Vec::new();
    for &node in &m.nodes {
        bounds.push(match node {
            Node::Leaf { key, .. } => (key, key, 1, 0),
            Node::Branch {
                prefix,
                bit,
                left,
                right,
                size,
            } => {
                let (lo, lmax, ls, lb) = bounds[left as usize];
                let (rmin, hi, rs, rb) = bounds[right as usize];
                assert!(lb <= bit && rb <= bit);
                assert_eq!(size, ls + rs);
                for k in [lo, lmax, rmin, hi] {
                    assert_eq!(trie::prefix(k, bit), prefix);
                }
                assert!(!trie::right_side(lo, bit) && !trie::right_side(lmax, bit));
                assert!(trie::right_side(rmin, bit) && trie::right_side(hi, bit));
                (lo, hi, size, bit + 1)
            }
        });
    }
    let mut seen = vec![false; m.nodes.len()];
    for row in &m.ops {
        assert!(row.pos < m.chains[row.chain as usize]);
        if let Some(leaf) = row.leaf {
            assert_eq!(
                m.nodes[leaf as usize],
                Node::Leaf {
                    key: row.chain,
                    pos: row.pos
                }
            );
        }
        let mut open = Vec::from_iter(row.root);
        while let Some(id) = open.pop() {
            if !std::mem::replace(&mut seen[id as usize], true)
                && let Node::Branch { left, right, .. } = m.nodes[id as usize]
            {
                open.extend([left, right]);
            }
        }
    }
    assert!(seen.into_iter().all(|seen| seen));
}

fn tables_and_membership(m: &Memory, deps: &[Vec<u32>], past: &[u64]) {
    let mut chains = vec![0u64; m.chains.len()];
    for (i, row) in m.ops.iter().enumerate() {
        chains[row.chain as usize] |= 1 << i;
    }
    for (i, (&strict, row)) in past.iter().zip(&m.ops).enumerate() {
        let inclusive = strict | 1 << i;
        for (chain, &members) in chains.iter().enumerate() {
            let known = members & inclusive;
            let position = bits(known).map(|v| m.ops[v as usize].pos).max();
            assert_eq!(position.map_or(0, |p| p + 1), u64::from(known.count_ones()));
            assert_eq!(lookup(m, *row, chain as u64).unwrap(), position);
        }
        for (g, &target) in m.ops.iter().enumerate() {
            assert_eq!(membership(m, &deps[i], target), strict & (1 << g) != 0);
        }
    }
}

fn antichain_truth(past: &[u64], set: u64) -> bool {
    bits(set).all(|v| past[v as usize] & set == 0)
}

fn query_sets(m: &Memory, deps: &[Vec<u32>], past: &[u64], sets: impl Iterator<Item = u64>) {
    for set in sets {
        let members: Vec<_> = bits(set).map(|v| m.ops[v as usize]).collect();
        let want = antichain_truth(past, set);
        for check in [Check::Literal, Check::Scan] {
            assert_eq!(antichain(m, &members, check, || {}, false).unwrap(), want);
        }
        let covered = |v: u32| bits(set).any(|w| past[w as usize] & (1 << v) != 0);
        let top: Vec<_> = bits(set).map(|v| !covered(v)).collect();
        assert_eq!(maxima(m, &members, || {}).unwrap(), top);
        let mut first = vec![None; m.chains.len()];
        for (o, ds) in deps.iter().enumerate() {
            let revoked = first.iter().enumerate().any(|(chain, &pos)| {
                pos.is_some_and(|pos| {
                    ds.iter()
                        .any(|&d| covers(m, m.ops[d as usize], chain as u64, pos).unwrap())
                })
            });
            assert_eq!(revoked, set & past[o] != 0);
            let contained = bits(set).all(|v| membership(m, ds, m.ops[v as usize]));
            assert_eq!(contained, set & !past[o] == 0);
            let row = m.ops[o];
            if set & (1 << o) != 0 {
                let slot = &mut first[row.chain as usize];
                *slot = Some(first_revocation(*slot, row.pos));
            }
        }
    }
}

fn assignments(m: &Memory, deps: &[Vec<u32>], past: &[u64]) -> u64 {
    let i = m.ops.len();
    if i == deps.len() {
        tables_and_membership(m, deps, past);
        if i <= 5 {
            query_sets(m, deps, past, 0..1 << i);
        }
        shape(m);
        return 1;
    }
    let mut count = 0;
    let tails = deps[i]
        .iter()
        .enumerate()
        .filter(|&(_, &d)| {
            let row = m.ops[d as usize];
            row.pos + 1 == m.chains[row.chain as usize]
        })
        .map(|(slot, _)| Some(slot));
    for ext in std::iter::once(None).chain(tails) {
        let mut step = m.clone();
        add(&mut step, &deps[i], deps[i].len(), Choice::Forced(ext));
        count += assignments(&step, deps, past);
    }
    count
}

#[test]
fn group_a_every_small_dag_and_legal_chain_assignment() {
    assert_eq!(assignments(&Memory::default(), &[], &[]), 1);
    for (n, expected) in [1, 3, 22, 376, 14_528, 1_244_160].into_iter().enumerate() {
        let n = n + 1;
        let mut total = 0;
        for graph in 0..1u64 << (n * (n - 1) / 2) {
            let deps: Vec<Vec<u32>> = (0..n)
                .map(|v| bits((graph >> (v * v.saturating_sub(1) / 2)) & ((1 << v) - 1)).collect())
                .collect();
            let mut pair = Paired::new();
            for ds in &deps {
                pair.add(ds, ds.len());
            }
            total += assignments(&Memory::default(), &deps, &truth(&deps));
        }
        assert_eq!(total, expected, "{n} vertices");
        println!("A exhaustive vertices={n} assignments={total}");
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

#[test]
fn group_a_random_20k_l_and_r() {
    let mut rng = Rng(0x0007_042b_0256);
    for _ in 0..20_000 {
        let n = 2 + (rng.next() % 63) as usize;
        let dag_count = 1 + rng.next() % 4;
        let dags: Vec<_> = (0..n).map(|_| rng.next() % dag_count).collect();
        let density = 1 + rng.next() % 30;
        let mut parents = Vec::with_capacity(n);
        let mut ledger = Vec::with_capacity(n);
        for i in 0..n {
            let mut ps = Vec::new();
            let mut auth = Vec::new();
            for j in 0..i {
                if rng.next() % 100 < density {
                    if dags[i] == dags[j] && !rng.next().is_multiple_of(3) {
                        ps.push(j as u32);
                    } else {
                        auth.push(j as u32);
                    }
                }
            }
            ledger.push(ps.iter().copied().chain(auth).collect::<Vec<_>>());
            parents.push(ps);
        }
        for deps in [&ledger, &parents] {
            let past = truth(deps);
            let mut pair = Paired::new();
            let mut forced = Memory::default();
            for (i, ds) in deps.iter().enumerate() {
                pair.add(ds, parents[i].len());
                let candidates: Vec<_> = ds
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, &d)| {
                        let r = forced.ops[d as usize];
                        (r.pos + 1 == forced.chains[r.chain as usize]).then_some(slot)
                    })
                    .collect();
                let choice = candidates
                    .get(rng.next() as usize % (candidates.len() + 1))
                    .copied();
                add(&mut forced, ds, parents[i].len(), Choice::Forced(choice));
            }
            for m in [&pair.port, &forced] {
                tables_and_membership(m, deps, &past);
                shape(m);
                let mask = u64::MAX >> (64 - n);
                query_sets(
                    m,
                    deps,
                    &past,
                    (0..32).map(|_| mask & rng.next() & rng.next()),
                );
            }
        }
    }
}

#[test]
fn group_a_five_mutants() {
    let mut m = Memory::default();
    let first = add(&mut m, &[], 0, Choice::Policy);
    let unrelated = add(&mut m, &[], 0, Choice::AnyTail(first));
    assert!(
        covers(&m, unrelated, first.chain, first.pos).unwrap(),
        "unrelated chain tail falsely in past"
    );
    assert!(!membership(&m, &[], first));

    let mut m = Memory::default();
    let a = add(&mut m, &[], 0, Choice::Policy);
    let b = add(&mut m, &[0], 1, Choice::Policy);
    let wanted = first_revocation(Some(a.pos), b.pos);
    assert!(covers(&m, a, a.chain, wanted).unwrap());
    assert!(!covers(&m, a, a.chain, a.pos.max(b.pos)).unwrap());
    assert!(!antichain(&m, &[a, b], Check::Scan, || {}, false).unwrap());
    assert!(antichain(&m, &[a, b], Check::Scan, || {}, true).unwrap());

    let c = add(&mut m, &[], 0, Choice::Policy);
    let mut correct = m.clone();
    let expected = add(&mut correct, &[1, 2], 1, Choice::Policy);
    let lost = add(&mut m, &[1, 2], 1, Choice::KeepBase);
    assert!(covers(&correct, expected, c.chain, c.pos).unwrap());
    assert!(!covers(&m, lost, c.chain, c.pos).unwrap());

    // Two independently formed roots with the same branch region;
    // the second has advanced one of its entries.
    let mut m = Memory::default();
    add(&mut m, &[], 0, Choice::Policy);
    add(&mut m, &[], 0, Choice::Policy);
    add(&mut m, &[0, 1], 0, Choice::Policy);
    let later = add(&mut m, &[0], 1, Choice::Policy);
    add(&mut m, &[1, 3], 0, Choice::Policy);
    let mut correct = m.clone();
    let expected = add(&mut correct, &[2, 4], 0, Choice::Policy);
    let lost = add(&mut m, &[2, 4], 0, Choice::SkipEqualRegions);
    assert!(covers(&correct, expected, later.chain, later.pos).unwrap());
    assert!(!covers(&m, lost, later.chain, later.pos).unwrap());
}

#[test]
fn group_a_reuses_first_equal_entry_and_supports_high_bits() {
    let mut m = Memory::default();
    let mut draft = Merge::new();
    m.allocate(Node::Leaf {
        key: 1,
        pos: u64::MAX,
    })
    .unwrap();
    m.allocate(Node::Leaf {
        key: 1 << 63,
        pos: 0,
    })
    .unwrap();
    m.allocate(Node::Leaf {
        key: 1,
        pos: u64::MAX,
    })
    .unwrap();
    let first = draft
        .union(&m, Some(Link::Stored(0)), Link::Stored(2))
        .unwrap();
    assert!(matches!(first, Link::Stored(0)));
    let combined = draft.union(&m, Some(first), Link::Stored(1)).unwrap();
    let root = Some(draft.persist(&mut m, combined).unwrap());
    assert_eq!(trie::get(&m, root, 1 << 63).unwrap(), Some(0));
    assert_eq!(trie::get(&m, root, 1).unwrap(), Some(u64::MAX));
}
