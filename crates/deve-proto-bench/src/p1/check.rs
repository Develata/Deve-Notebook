//! P1's correctness checks (method, "Correctness"): exhaustive small DAGs
//! with every chain assignment, random histories with both dependency
//! kinds, and mutants that must fail. Extends Opus's brute-force check
//! (`docs/research/2026-12-02-phase2-r4-design-review/reach_check.rs`) to
//! the shared representation.
//!
//! The reference is computed from bitmasks, independently of the index:
//! `past[v]` is the strict past, and the true table entry is the largest
//! position of chain `c` in `past[v] ∪ {v}`. The prefix invariant is
//! checked as "the inclusive past meets `c` in exactly `T + 1` ops".

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use super::index::{Choice, Index, Mutant};
use super::input::Rng;
use super::trie::TrieMutant;

/// Which wrong variant to run, or none.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    /// The index under test.
    Correct,
    /// An op may join any chain's tail.
    AnyTail,
    /// The last revoking position per chain instead of the first.
    LastRevocation,
    /// An extending op keeps its predecessor's trie.
    KeepBase,
    /// The union skips branches with equal prefix and bit.
    SkipEqualRegion,
    /// The antichain scan omits its same-chain check.
    ScanNoChainCheck,
}

impl Variant {
    /// Every mutant.
    pub const MUTANTS: [Variant; 5] = [
        Variant::AnyTail,
        Variant::LastRevocation,
        Variant::KeepBase,
        Variant::SkipEqualRegion,
        Variant::ScanNoChainCheck,
    ];

    fn index(self) -> Index {
        let mut ix = Index::default();
        match self {
            Variant::AnyTail => ix.mutant = Mutant::AnyTail,
            Variant::KeepBase => ix.mutant = Mutant::KeepBase,
            Variant::ScanNoChainCheck => ix.mutant = Mutant::ScanNoChainCheck,
            Variant::SkipEqualRegion => ix.arena.mutant = TrieMutant::SkipEqualRegion,
            Variant::Correct | Variant::LastRevocation => {}
        }
        ix
    }
}

/// What a check covered and found.
#[derive(Clone, Copy, Default, Debug)]
pub struct Tally {
    /// DAGs or histories.
    pub dags: u64,
    /// Chain assignments.
    pub assignments: u64,
    /// `(v, c)` table lookups compared, with the prefix invariant.
    pub lookups: u64,
    /// Membership queries compared.
    pub membership: u64,
    /// Revocation queries compared.
    pub revocations: u64,
    /// Anchor checks compared.
    pub anchors: u64,
    /// Disagreements with the reference.
    pub failures: u64,
}

impl Tally {
    fn add(&mut self, o: &Tally) {
        self.dags += o.dags;
        self.assignments += o.assignments;
        self.lookups += o.lookups;
        self.membership += o.membership;
        self.revocations += o.revocations;
        self.anchors += o.anchors;
        self.failures += o.failures;
    }
}

fn bits(mut m: u64) -> impl Iterator<Item = u32> {
    std::iter::from_fn(move || {
        (m != 0).then(|| {
            let i = m.trailing_zeros();
            m &= m - 1;
            i
        })
    })
}

/// The strict past of each vertex, from dependency masks.
fn strict_past(deps: &[u64]) -> Vec<u64> {
    let mut past = vec![0u64; deps.len()];
    for v in 0..deps.len() {
        let mut m = 0;
        for i in bits(deps[v]) {
            m |= past[i as usize] | 1 << i;
        }
        past[v] = m;
    }
    past
}

/// What the queries of one built index are compared on.
struct Queries {
    /// Revocation sets: all of them, or this many random ones.
    revocations: Option<usize>,
    /// Anchor frontiers: all of them, or this many random ones.
    anchors: Option<usize>,
}

/// Compares a built index with the reference. `deps[v]` lists `v`'s direct
/// dependencies as the index saw them; `masks` are the same as bitmasks.
fn compare(
    ix: &mut Index,
    deps: &[Vec<u32>],
    masks: &[u64],
    variant: Variant,
    q: &Queries,
    rng: &mut Rng,
    t: &mut Tally,
) {
    let n = deps.len();
    let past = strict_past(masks);
    let k = ix.chains();
    let mut chain_mask = vec![0u64; k];
    for v in 0..n {
        chain_mask[ix.chain[v] as usize] |= 1 << v;
    }
    // P and the table: every (v, c).
    for (v, &pv) in past.iter().enumerate() {
        let incl = pv | 1 << v;
        for (c, &cm) in chain_mask.iter().enumerate() {
            let members = incl & cm;
            let truth = bits(members)
                .map(|u| i64::from(ix.pos[u as usize]))
                .max()
                .unwrap_or(-1);
            let got = ix.lookup(v as u32, c as u32);
            if got != truth || i64::from(members.count_ones()) != truth + 1 {
                t.failures += 1;
            }
            t.lookups += 1;
        }
    }
    // Membership: every (o, g).
    for o in 0..n {
        for g in 0..n {
            let (got, _) = ix.in_past(&deps[o], g as u32);
            if got != (past[o] >> g & 1 == 1) {
                t.failures += 1;
            }
            t.membership += 1;
        }
    }
    // Revocations, by the first (or, mutated, last) revoking position per
    // chain among those admitted before `o`.
    let full = if n >= 64 { u64::MAX } else { (1u64 << n) - 1 };
    let sets: Vec<u64> = match q.revocations {
        None => (0..=full).collect(),
        Some(m) => (0..m)
            .map(|_| rng.next_u64() & rng.next_u64() & full)
            .collect(),
    };
    for &r in &sets {
        for o in 0..n {
            let mut first: Vec<(u32, u32)> = Vec::new();
            for x in bits(r).filter(|&x| (x as usize) < o) {
                let (c, p) = (ix.chain[x as usize], ix.pos[x as usize]);
                match first.iter_mut().find(|e| e.0 == c) {
                    Some(e) if variant == Variant::LastRevocation => e.1 = e.1.max(p),
                    Some(e) => e.1 = e.1.min(p),
                    None => first.push((c, p)),
                }
            }
            let (got, _) = ix.revoked(&deps[o], &first);
            let below = if o == 0 { 0 } else { (1u64 << o) - 1 };
            if got != (r & below & past[o] != 0) {
                t.failures += 1;
            }
            t.revocations += 1;
        }
    }
    // Anchors in D36's order: NotInPast, then NotAntichain.
    let fsets: Vec<u64> = match q.anchors {
        None => (0..=full).collect(),
        Some(m) => (0..m)
            .map(|_| rng.next_u64() & rng.next_u64() & full)
            .collect(),
    };
    for &f in &fsets {
        let fs: Vec<u32> = bits(f).collect();
        for o in 0..n {
            let truth = if f & !past[o] != 0 {
                1
            } else if fs
                .iter()
                .any(|&b| fs.iter().any(|&a| a != b && past[b as usize] >> a & 1 == 1))
            {
                2
            } else {
                0
            };
            let not_in_past = fs.iter().any(|&g| !ix.in_past(&deps[o], g).0);
            let got = if not_in_past {
                1
            } else if fs.iter().any(|&b| {
                fs.iter().any(|&a| {
                    a != b && ix.lookup(b, ix.chain[a as usize]) >= i64::from(ix.pos[a as usize])
                })
            }) {
                2
            } else {
                0
            };
            // The same order, with `NotAntichain` by the entry scan.
            let scanned = if not_in_past {
                1
            } else if !ix.antichain_by_scan(&fs).0 {
                2
            } else {
                0
            };
            if got != truth {
                t.failures += 1;
            }
            if scanned != truth {
                t.failures += 1;
            }
            t.anchors += 1;
        }
    }
}

/// Builds an index from forced choices.
fn build(deps: &[Vec<u32>], choices: &[Option<u32>], variant: Variant) -> Index {
    let mut ix = variant.index();
    for (v, d) in deps.iter().enumerate() {
        ix.push(d, d.len(), Choice::Forced(choices[v]));
    }
    ix
}

/// Enumerates every chain assignment of the DAG `masks`: each op extends a
/// chain whose tail is a direct dependency (any tail, for `AnyTail`), or
/// starts a new chain.
#[allow(clippy::too_many_arguments)]
fn enumerate(
    deps: &[Vec<u32>],
    masks: &[u64],
    v: usize,
    tails: &mut Vec<u32>,
    choices: &mut Vec<Option<u32>>,
    variant: Variant,
    q: &Queries,
    rng: &mut Rng,
    t: &mut Tally,
) {
    if v == deps.len() {
        let mut ix = build(deps, choices, variant);
        compare(&mut ix, deps, masks, variant, q, rng, t);
        t.assignments += 1;
        return;
    }
    for c in 0..tails.len() {
        let tail = tails[c];
        if variant != Variant::AnyTail && masks[v] >> tail & 1 == 0 {
            continue;
        }
        tails[c] = v as u32;
        choices.push(Some(tail));
        enumerate(deps, masks, v + 1, tails, choices, variant, q, rng, t);
        choices.pop();
        tails[c] = tail;
    }
    tails.push(v as u32);
    choices.push(None);
    enumerate(deps, masks, v + 1, tails, choices, variant, q, rng, t);
    choices.pop();
    tails.pop();
}

/// Every DAG on `n` vertices (in index order) and every chain assignment,
/// on `threads` threads. `full_queries` compares every revocation set and
/// every anchor frontier; otherwise only the table and membership.
pub fn exhaustive(n: usize, full_queries: bool, variant: Variant, threads: usize) -> Tally {
    let pairs: Vec<(usize, usize)> = (0..n).flat_map(|j| (0..j).map(move |i| (i, j))).collect();
    let total = 1u64 << pairs.len();
    let next = AtomicU64::new(0);
    let out = Mutex::new(Tally::default());
    let q = Queries {
        revocations: if full_queries { None } else { Some(0) },
        anchors: if full_queries { None } else { Some(0) },
    };
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                let mut t = Tally::default();
                let mut rng = Rng(0);
                loop {
                    let m = next.fetch_add(1, Ordering::Relaxed);
                    if m >= total {
                        break;
                    }
                    let mut masks = vec![0u64; n];
                    for (b, &(i, j)) in pairs.iter().enumerate() {
                        if m >> b & 1 == 1 {
                            masks[j] |= 1 << i;
                        }
                    }
                    let deps: Vec<Vec<u32>> = masks.iter().map(|&m| bits(m).collect()).collect();
                    t.dags += 1;
                    enumerate(
                        &deps,
                        &masks,
                        0,
                        &mut Vec::new(),
                        &mut Vec::new(),
                        variant,
                        &q,
                        &mut rng,
                        &mut t,
                    );
                }
                out.lock().expect("tally").add(&t);
            });
        }
    });
    out.into_inner().expect("tally")
}

/// Random histories of up to 64 ops with both dependency kinds (Opus's
/// generator), for `ledger_past` (L) and `replay_past` (R): each built
/// once with the policy and once with random legal choices.
pub fn random_histories(trials: u64, seed: u64, variant: Variant) -> Tally {
    let mut rng = Rng(seed);
    let mut t = Tally::default();
    let q = Queries {
        revocations: Some(32),
        anchors: Some(32),
    };
    for _ in 0..trials {
        let n = 2 + rng.below(63) as usize;
        let ndag = 1 + rng.below(4);
        let dag: Vec<u64> = (0..n).map(|_| rng.below(ndag)).collect();
        let dens = 1 + rng.below(30);
        let mut parents = vec![0u64; n];
        let mut auth = vec![0u64; n];
        for j in 0..n {
            for i in 0..j {
                if rng.below(100) < dens {
                    if dag[i] == dag[j] && rng.below(3) != 0 {
                        parents[j] |= 1 << i;
                    } else {
                        auth[j] |= 1 << i;
                    }
                }
            }
        }
        let all: Vec<u64> = (0..n).map(|v| parents[v] | auth[v]).collect();
        let l_deps: Vec<Vec<u32>> = (0..n)
            .map(|v| bits(parents[v]).chain(bits(auth[v])).collect())
            .collect();
        let l_parents: Vec<usize> = (0..n).map(|v| parents[v].count_ones() as usize).collect();
        let r_deps: Vec<Vec<u32>> = parents.iter().map(|&m| bits(m).collect()).collect();
        for (deps, np, masks) in [(&l_deps, Some(&l_parents), &all), (&r_deps, None, &parents)] {
            for random in [false, true] {
                let mut ix = variant.index();
                for (v, d) in deps.iter().enumerate() {
                    let p = np.map_or(d.len(), |np| np[v]);
                    let choice = if random || variant == Variant::AnyTail {
                        let mut opts: Vec<Option<u32>> = if variant == Variant::AnyTail {
                            (0..ix.chains() as u32).map(|c| Some(ix.tail(c))).collect()
                        } else {
                            d.iter()
                                .filter(|&&x| ix.is_tail(x))
                                .map(|&x| Some(x))
                                .collect()
                        };
                        opts.push(None);
                        Choice::Forced(opts[rng.below(opts.len() as u64) as usize])
                    } else {
                        Choice::Policy
                    };
                    ix.push(d, p, choice);
                }
                compare(&mut ix, deps, masks, variant, &q, &mut rng, &mut t);
                t.assignments += 1;
            }
        }
        t.dags += 1;
    }
    t
}
