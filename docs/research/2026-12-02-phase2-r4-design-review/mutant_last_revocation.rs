// Independent brute-force check of the chain-decomposition reachability index
// described in docs/work/2.md S1 (r4). Pure std, no dependencies.
//
// Model: vertices 0..n-1 are admitted in this (topological) order; deps[v] is
// the bitmask of v's direct dependencies, all < v. ledger_past(o) is the
// strict past of o (the closure of its dependencies), as in
// crates/deve-ledger/src/state.rs.
//
// Index under test:
// - each v gets (chain, pos); it either extends a chain whose CURRENT tail is
//   one of its direct deps, or starts a new chain. EVERY such choice is
//   enumerated (both "always extend when possible" and "start new anyway").
// - T[v][c] = max position of chain c in the inclusive past of v, built as
//   max over deps of T[d], then T[v][chain(v)] = pos(v).
// Checks, against DFS-derived masks:
//   P  prefix invariant: incl_past(v) ∩ chain c == prefix of c up to T[v][c]
//   Q1 g ∈ ledger_past(o)  <=>  ∃ d ∈ deps(o): T[d][chain g] >= pos g
//   Q2 revocations: for every set R of revoking ops and every o,
//      (R ∩ past(o) ≠ ∅) <=> ∃ c: first_c(R) <= max_d T[d][c]
//      with first_c computed (a) over R admitted before o, (b) over all of R
//   Q3 anchors in D36 order: NotInPast, then NotAntichain, for every F ⊆ V
//   S  Synapse-style step rows: a row (c', T[v][c']) is stored at v only where
//      the value increases along v's chain (or at the chain's first op); a
//      lookup takes the last row at pos <= pos(v). Must equal T[v][c'].
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const MAXN: usize = 64;

#[derive(Default, Clone, Copy)]
struct Stats {
    dags: u64,
    assignments: u64,
    p_checks: u64,
    q1_checks: u64,
    q2_checks: u64,
    q3_checks: u64,
    s_checks: u64,
    rows: u64,
    ops: u64,
}

fn strict_past(n: usize, deps: &[u64]) -> Vec<u64> {
    let mut past = vec![0u64; n];
    for v in 0..n {
        let mut m = 0u64;
        let mut d = deps[v];
        while d != 0 {
            let i = d.trailing_zeros() as usize;
            d &= d - 1;
            m |= past[i] | (1u64 << i);
        }
        past[v] = m;
    }
    past
}

// Independent DFS for the past, used to cross-check strict_past itself.
fn dfs_past(n: usize, deps: &[u64], v: usize) -> u64 {
    let mut seen = 0u64;
    let mut stack: Vec<usize> = Vec::new();
    let mut d = deps[v];
    while d != 0 {
        let i = d.trailing_zeros() as usize;
        d &= d - 1;
        stack.push(i);
    }
    while let Some(x) = stack.pop() {
        if seen >> x & 1 == 1 {
            continue;
        }
        seen |= 1u64 << x;
        let mut e = deps[x];
        while e != 0 {
            let i = e.trailing_zeros() as usize;
            e &= e - 1;
            stack.push(i);
        }
    }
    let _ = n;
    seen
}

struct Assign {
    chain: Vec<usize>,
    pos: Vec<usize>,
    chains: Vec<Vec<usize>>,
}

fn tables(n: usize, deps: &[u64], a: &Assign) -> Vec<Vec<i32>> {
    let k = a.chains.len();
    let mut t = vec![vec![-1i32; k]; n];
    for v in 0..n {
        let mut row = vec![-1i32; k];
        let mut d = deps[v];
        while d != 0 {
            let i = d.trailing_zeros() as usize;
            d &= d - 1;
            for c in 0..k {
                if t[i][c] > row[c] {
                    row[c] = t[i][c];
                }
            }
        }
        let own = a.chain[v];
        assert!(
            row[own] < a.pos[v] as i32,
            "own chain inherited beyond own position"
        );
        row[own] = a.pos[v] as i32;
        t[v] = row;
    }
    t
}

fn check(n: usize, deps: &[u64], a: &Assign, full_sets: bool, st: &mut Stats) {
    let past = strict_past(n, deps);
    let t = tables(n, deps, a);
    let k = a.chains.len();
    let chain_mask: Vec<u64> = a
        .chains
        .iter()
        .map(|c| c.iter().fold(0u64, |m, &v| m | 1u64 << v))
        .collect();
    let prefix = |c: usize, p: i32| -> u64 {
        let mut m = 0u64;
        for i in 0..=(p.max(-1)) {
            if i < 0 {
                break;
            }
            m |= 1u64 << a.chains[c][i as usize];
        }
        m
    };
    // P
    for v in 0..n {
        let incl = past[v] | 1u64 << v;
        for c in 0..k {
            assert_eq!(
                incl & chain_mask[c],
                prefix(c, t[v][c]),
                "prefix invariant v={v} c={c}"
            );
            st.p_checks += 1;
        }
    }
    // reach(o, g): index answer for g in strict past of o
    let reach = |o: usize, g: usize| -> bool {
        let mut d = deps[o];
        while d != 0 {
            let i = d.trailing_zeros() as usize;
            d &= d - 1;
            if t[i][a.chain[g]] >= a.pos[g] as i32 {
                return true;
            }
        }
        false
    };
    // Q1
    for o in 0..n {
        for g in 0..n {
            let r = past[o] >> g & 1 == 1;
            assert_eq!(reach(o, g), r, "membership o={o} g={g}");
            st.q1_checks += 1;
        }
    }
    // inherited maxima of o (max over deps), for Q2
    let inh: Vec<Vec<i32>> = (0..n)
        .map(|o| {
            let mut row = vec![-1i32; k];
            let mut d = deps[o];
            while d != 0 {
                let i = d.trailing_zeros() as usize;
                d &= d - 1;
                for c in 0..k {
                    row[c] = row[c].max(t[i][c]);
                }
            }
            row
        })
        .collect();
    if full_sets {
        // Q2
        for r_set in 0u64..(1u64 << n) {
            for o in 0..n {
                let reference = r_set & past[o] != 0;
                for time_respecting in [true, false] {
                    let mut first = vec![i32::MAX; k];
                    let mut last = vec![-1i32; k];
                    let mut rs = r_set;
                    while rs != 0 {
                        let r = rs.trailing_zeros() as usize;
                        rs &= rs - 1;
                        if time_respecting && r >= o {
                            continue;
                        }
                        let c = a.chain[r];
                        last[c] = last[c].max(a.pos[r] as i32);
                    }
                    for c in 0..k { if last[c] >= 0 { first[c] = last[c]; } }
                    let idx = (0..k).any(|c| first[c] != i32::MAX && inh[o][c] >= first[c]);
                    assert_eq!(
                        idx, reference,
                        "revocation o={o} R={r_set:b} tr={time_respecting}"
                    );
                    // the per-dependency-probe variant, O(d * r)
                    let idx2 = (0..k).any(|c| {
                        first[c] != i32::MAX && {
                            let mut d = deps[o];
                            let mut hit = false;
                            while d != 0 {
                                let i = d.trailing_zeros() as usize;
                                d &= d - 1;
                                if t[i][c] >= first[c] {
                                    hit = true;
                                    break;
                                }
                            }
                            hit
                        }
                    });
                    assert_eq!(idx2, reference);
                    st.q2_checks += 1;
                }
            }
        }
        // Q3 anchors, D36 order. 0 = ok, 1 = NotInPast, 2 = NotAntichain
        for f_set in 0u64..(1u64 << n) {
            let fs: Vec<usize> = (0..n).filter(|&i| f_set >> i & 1 == 1).collect();
            for o in 0..n {
                let reference = if f_set & !past[o] != 0 {
                    1
                } else if fs
                    .iter()
                    .any(|&f2| fs.iter().any(|&f1| f1 != f2 && past[f2] >> f1 & 1 == 1))
                {
                    2
                } else {
                    0
                };
                let idx = if fs.iter().any(|&f| !reach(o, f)) {
                    1
                } else if fs.iter().any(|&f2| {
                    fs.iter()
                        .any(|&f1| f1 != f2 && t[f2][a.chain[f1]] >= a.pos[f1] as i32)
                }) {
                    2
                } else {
                    0
                };
                assert_eq!(idx, reference, "anchor o={o} F={f_set:b}");
                st.q3_checks += 1;
            }
        }
    }
    // S: step rows along each chain
    for c in 0..k {
        let members = &a.chains[c];
        // rows[i] = list of (c', value) stored at position i
        let mut rows: Vec<Vec<(usize, i32)>> = Vec::with_capacity(members.len());
        for (i, &v) in members.iter().enumerate() {
            let mut r = Vec::new();
            for c2 in 0..k {
                if c2 == c {
                    continue;
                }
                let prev = if i == 0 { -1 } else { t[members[i - 1]][c2] };
                assert!(t[v][c2] >= prev, "monotone along chain");
                if t[v][c2] > prev {
                    r.push((c2, t[v][c2]));
                }
            }
            st.rows += r.len() as u64;
            rows.push(r);
        }
        for (i, &v) in members.iter().enumerate() {
            for c2 in 0..k {
                if c2 == c {
                    continue;
                }
                let mut val = -1;
                for j in (0..=i).rev() {
                    if let Some(&(_, x)) = rows[j].iter().find(|&&(cc, _)| cc == c2) {
                        val = x;
                        break;
                    }
                }
                assert_eq!(val, t[v][c2], "step-row lookup v={v} c2={c2}");
                st.s_checks += 1;
            }
        }
    }
    st.ops += n as u64;
}

// Enumerate all chain assignments for a fixed DAG.
fn enumerate(n: usize, deps: &[u64], v: usize, a: &mut Assign, full_sets: bool, st: &mut Stats) {
    if v == n {
        st.assignments += 1;
        check(n, deps, a, full_sets, st);
        return;
    }
    // options: extend chain whose tail is a direct dep
    let mut d = deps[v];
    while d != 0 {
        let i = d.trailing_zeros() as usize;
        d &= d - 1;
        let c = a.chain[i];
        if *a.chains[c].last().unwrap() == i {
            a.chain[v] = c;
            a.pos[v] = a.chains[c].len();
            a.chains[c].push(v);
            enumerate(n, deps, v + 1, a, full_sets, st);
            a.chains[c].pop();
        }
    }
    // option: new chain
    a.chain[v] = a.chains.len();
    a.pos[v] = 0;
    a.chains.push(vec![v]);
    enumerate(n, deps, v + 1, a, full_sets, st);
    a.chains.pop();
}

fn exhaustive(n: usize, full_sets: bool, threads: usize) -> Stats {
    let pairs: Vec<(usize, usize)> = (0..n).flat_map(|j| (0..j).map(move |i| (i, j))).collect();
    let total: u64 = 1u64 << pairs.len();
    let next = Arc::new(AtomicU64::new(0));
    let pairs = Arc::new(pairs);
    let mut handles = Vec::new();
    for _ in 0..threads {
        let next = next.clone();
        let pairs = pairs.clone();
        handles.push(std::thread::spawn(move || {
            let mut st = Stats::default();
            loop {
                let m = next.fetch_add(1, Ordering::Relaxed);
                if m >= total {
                    break;
                }
                let mut deps = vec![0u64; n];
                for (b, &(i, j)) in pairs.iter().enumerate() {
                    if m >> b & 1 == 1 {
                        deps[j] |= 1u64 << i;
                    }
                }
                // cross-check the mask past against an explicit DFS
                let past = strict_past(n, &deps);
                for v in 0..n {
                    assert_eq!(past[v], dfs_past(n, &deps, v));
                }
                st.dags += 1;
                let mut a = Assign {
                    chain: vec![0; n],
                    pos: vec![0; n],
                    chains: Vec::new(),
                };
                enumerate(n, &deps, 0, &mut a, full_sets, &mut st);
            }
            st
        }));
    }
    let mut tot = Stats::default();
    for h in handles {
        let s = h.join().expect("a worker panicked: a check failed");
        tot.dags += s.dags;
        tot.assignments += s.assignments;
        tot.p_checks += s.p_checks;
        tot.q1_checks += s.q1_checks;
        tot.q2_checks += s.q2_checks;
        tot.q3_checks += s.q3_checks;
        tot.s_checks += s.s_checks;
        tot.rows += s.rows;
        tot.ops += s.ops;
    }
    tot
}

// --- random larger histories with two edge kinds (parents vs auth_deps) ---
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, k: u64) -> u64 {
        self.next() % k
    }
}

fn build_index(n: usize, deps: &[u64], rng: &mut Rng, p_new: u64) -> Assign {
    let mut a = Assign {
        chain: vec![0; n],
        pos: vec![0; n],
        chains: Vec::new(),
    };
    for v in 0..n {
        let mut opts = Vec::new();
        let mut d = deps[v];
        while d != 0 {
            let i = d.trailing_zeros() as usize;
            d &= d - 1;
            let c = a.chain[i];
            if *a.chains[c].last().unwrap() == i {
                opts.push(c);
            }
        }
        if opts.is_empty() || rng.below(100) < p_new {
            a.chain[v] = a.chains.len();
            a.pos[v] = 0;
            a.chains.push(vec![v]);
        } else {
            let c = opts[rng.below(opts.len() as u64) as usize];
            a.chain[v] = c;
            a.pos[v] = a.chains[c].len();
            a.chains[c].push(v);
        }
    }
    a
}

fn random_two_kinds(trials: u64, seed: u64) -> (u64, u64) {
    let mut rng = Rng(seed);
    let mut checks = 0u64;
    let mut rvl_like = 0u64;
    for _ in 0..trials {
        let n = 2 + rng.below(MAXN as u64 - 1) as usize; // 2..=64
        let ndag = 1 + rng.below(4) as usize; // DAG ids: 0 = governance, others doc/tree
        let dag: Vec<usize> = (0..n).map(|_| rng.below(ndag as u64) as usize).collect();
        let mut parents = vec![0u64; n];
        let mut auth = vec![0u64; n];
        let dens = 1 + rng.below(30);
        for j in 0..n {
            for i in 0..j {
                if rng.below(100) < dens {
                    if dag[i] == dag[j] && rng.below(3) != 0 {
                        parents[j] |= 1u64 << i;
                    } else {
                        auth[j] |= 1u64 << i;
                    }
                }
            }
        }
        let all: Vec<u64> = (0..n).map(|v| parents[v] | auth[v]).collect();
        let lp = strict_past(n, &all);
        let rp = strict_past(n, &parents);
        for v in 0..n {
            assert_eq!(lp[v], dfs_past(n, &all, v));
            assert_eq!(rp[v], dfs_past(n, &parents, v));
        }
        let p_new = rng.below(40);
        let la = build_index(n, &all, &mut rng, p_new);
        let ra = build_index(n, &parents, &mut rng, p_new);
        let lt = tables(n, &all, &la);
        let rt = tables(n, &parents, &ra);
        for o in 0..n {
            for g in 0..n {
                let li = {
                    let mut d = all[o];
                    let mut hit = false;
                    while d != 0 {
                        let i = d.trailing_zeros() as usize;
                        d &= d - 1;
                        if lt[i][la.chain[g]] >= la.pos[g] as i32 {
                            hit = true;
                        }
                    }
                    hit
                };
                let ri = {
                    let mut d = parents[o];
                    let mut hit = false;
                    while d != 0 {
                        let i = d.trailing_zeros() as usize;
                        d &= d - 1;
                        if rt[i][ra.chain[g]] >= ra.pos[g] as i32 {
                            hit = true;
                        }
                    }
                    hit
                };
                assert_eq!(li, lp[o] >> g & 1 == 1, "ledger membership");
                assert_eq!(ri, rp[o] >> g & 1 == 1, "replay membership");
                if li && !ri {
                    rvl_like += 1; // in ledger_past but not replay_past (fixture rvL's shape)
                }
                checks += 2;
            }
        }
        // revocations: random R, random o
        for _ in 0..32 {
            let r_set = rng.next() & rng.next() & if n == 64 { u64::MAX } else { (1u64 << n) - 1 };
            let o = rng.below(n as u64) as usize;
            let k = la.chains.len();
            let mut first = vec![i32::MAX; k];
            let mut rs = r_set;
            while rs != 0 {
                let r = rs.trailing_zeros() as usize;
                rs &= rs - 1;
                if r < o {
                    first[la.chain[r]] = first[la.chain[r]].min(la.pos[r] as i32);
                }
            }
            let idx = (0..k).any(|c| {
                first[c] != i32::MAX && {
                    let mut d = all[o];
                    let mut hit = false;
                    while d != 0 {
                        let i = d.trailing_zeros() as usize;
                        d &= d - 1;
                        if lt[i][c] >= first[c] {
                            hit = true;
                        }
                    }
                    hit
                }
            });
            assert_eq!(idx, r_set & lp[o] != 0, "random revocation");
            checks += 1;
        }
    }
    (checks, rvl_like)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let threads = std::thread::available_parallelism()
        .map(|x| x.get())
        .unwrap_or(4);
    let t0 = std::time::Instant::now();
    for (n, full) in [(4usize, true), (5, true), (6, true)] {
        let s = exhaustive(n, full, threads);
        println!(
            "n={n}: dags={} assignments={} P={} Q1={} Q2={} Q3={} S={} rows/op={:.3}  ({:.1?})",
            s.dags,
            s.assignments,
            s.p_checks,
            s.q1_checks,
            s.q2_checks,
            s.q3_checks,
            s.s_checks,
            s.rows as f64 / s.ops as f64,
            t0.elapsed()
        );
    }
    if args.iter().any(|a| a == "--n7") {
        let s = exhaustive(7, false, threads);
        println!(
            "n=7 (P, Q1, S only): dags={} assignments={} P={} Q1={} S={} ({:.1?})",
            s.dags,
            s.assignments,
            s.p_checks,
            s.q1_checks,
            s.s_checks,
            t0.elapsed()
        );
    }
    let (c, rvl) = random_two_kinds(20_000, 0x5eed_2026_1202);
    println!("random two-kind histories (n<=64): {c} checks, {rvl} pairs in ledger_past but not replay_past; all agree ({:.1?})", t0.elapsed());
    println!("ALL CHECKS PASSED");
}
