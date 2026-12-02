//! The chain-decomposition index of S1 (`docs/work/2.md`), as fixed in the
//! P1 method (`docs/research/2026-12-02-p1-reachability.md`, "Method"):
//! chain assignment, the shared representation S, and the flat step-row
//! count F.
//!
//! **Invariant (prefix).** For every op `v` and chain `c`, the inclusive
//! past of `v` meets `c` in the prefix of positions `0..=T(v)[c]`.
//! Extending only a chain whose tail is a direct dependency keeps it: the
//! tail is in `v`'s past, so `v`'s past holds the whole chain before it.
//!
//! **Table.** `T(v)[chain(v)] = pos(v)`, and for every other `c`,
//! `T(v)[c]` is the value in `v`'s trie, or −1. A trie's entry for its own
//! op's chain is ignored: it can be stale, and is always below `pos(v)`.

use super::trie::{Arena, EMPTY};

/// How an op's chain is chosen.
#[derive(Clone, Copy, Debug)]
pub enum Choice {
    /// The method's policy.
    Policy,
    /// Extend the chain of this op, or start a new chain on `None`. The
    /// exhaustive check enumerates every legal choice with it.
    Forced(Option<u32>),
}

/// Which chains the policy may extend.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Policy {
    /// The method's: own-DAG parents first, else any dependency.
    #[default]
    Method,
    /// Only own-DAG parents; an op with none starts a new chain. A
    /// sensitivity variant, added after the quick synthetic run (P1 record,
    /// "Policy variant").
    OwnDagOnly,
}

/// A deliberately wrong index, for the check's power (`check` module).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mutant {
    /// The index under test.
    #[default]
    None,
    /// A forced chain need not end at a direct dependency (Opus's
    /// `mutant_tail`): the op joins it, and its trie is built from its
    /// dependencies alone.
    AnyTail,
    /// An extending op keeps its predecessor's trie and merges nothing.
    KeepBase,
    /// The antichain scan omits its same-chain check.
    ScanNoChainCheck,
}

/// What one admission stored and cost, in one index.
#[derive(Clone, Copy, Default, Debug)]
pub struct Cost {
    /// New trie leaves stored (S rows).
    pub leaves: u32,
    /// New trie branches stored.
    pub branches: u32,
    /// Flat step rows (F rows).
    pub f_rows: u32,
    /// Union steps.
    pub steps: u32,
    /// Nodes allocated, stored or not.
    pub allocated: u32,
}

impl Cost {
    /// S's logical bytes (method, "Units").
    pub fn s_bytes(&self) -> u64 {
        16 + 16 * u64::from(self.leaves) + 32 * u64::from(self.branches)
    }

    /// F's logical bytes.
    pub fn f_bytes(&self) -> u64 {
        8 + 16 * u64::from(self.f_rows)
    }
}

/// One index over a dependency set.
#[derive(Default)]
pub struct Index {
    /// Each op's chain.
    pub chain: Vec<u32>,
    /// Each op's position on its chain.
    pub pos: Vec<u32>,
    /// Each op's trie.
    pub trie: Vec<u32>,
    /// Each op's leaf `chain(d) ↦ pos(d)`, made on first use.
    own_leaf: Vec<u32>,
    /// Each chain's last op.
    tails: Vec<u32>,
    /// The trie nodes.
    pub arena: Arena,
    /// Ops that extended a chain.
    pub extensions: u64,
    /// The index under test.
    pub mutant: Mutant,
    /// The chain policy.
    pub policy: Policy,
}

impl Index {
    /// An empty index with `policy`.
    pub fn with_policy(policy: Policy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    /// Ops admitted.
    pub fn len(&self) -> usize {
        self.chain.len()
    }

    /// Whether no op is admitted.
    pub fn is_empty(&self) -> bool {
        self.chain.is_empty()
    }

    /// Chains: ops minus extensions.
    pub fn chains(&self) -> usize {
        self.tails.len()
    }

    /// Whether `d` is still the tail of its chain.
    pub fn is_tail(&self, d: u32) -> bool {
        self.tails[self.chain[d as usize] as usize] == d
    }

    /// The tail of chain `c`.
    pub fn tail(&self, c: u32) -> u32 {
        self.tails[c as usize]
    }

    fn own_leaf(&mut self, d: u32) -> u32 {
        let i = d as usize;
        if self.own_leaf[i] == EMPTY {
            self.own_leaf[i] = self.arena.leaf(self.chain[i], self.pos[i]);
        }
        self.own_leaf[i]
    }

    /// The policy's choice for `deps`, whose first `parents` entries are
    /// own-DAG parents (method, "Chain assignment").
    fn policy(&self, deps: &[u32], parents: usize) -> Option<u32> {
        let cands = deps.iter().enumerate().filter(|&(_, &d)| self.is_tail(d));
        let own = self.policy == Policy::OwnDagOnly || cands.clone().any(|(i, _)| i < parents);
        cands
            .filter(|&(i, _)| !own || i < parents)
            .map(|(_, &d)| d)
            .max_by_key(|&d| (self.arena.size(self.trie[d as usize]), std::cmp::Reverse(d)))
    }

    /// Admits the next op, with direct dependencies `deps` (all earlier
    /// ops, distinct), the first `parents` of them own-DAG parents.
    pub fn push(&mut self, deps: &[u32], parents: usize, choice: Choice) -> Cost {
        let v = u32::try_from(self.chain.len()).expect("fewer than u32::MAX ops");
        let ext = match choice {
            Choice::Policy => self.policy(deps, parents),
            Choice::Forced(p) => p,
        };
        if let Some(p) = ext {
            assert!(
                self.mutant == Mutant::AnyTail || deps.contains(&p),
                "extend a dependency"
            );
            assert!(self.is_tail(p), "extend a chain's tail");
        }
        let steps0 = self.arena.steps;
        let alloc0 = self.arena.allocated();
        let (chain, pos, mut root, base) = match ext {
            Some(p) => {
                let c = self.chain[p as usize];
                let pos = self.pos[p as usize] + 1;
                if deps.contains(&p) {
                    (c, pos, self.trie[p as usize], Some(p))
                } else {
                    (c, pos, EMPTY, None)
                }
            }
            None => {
                let c = u32::try_from(self.tails.len()).expect("fewer than u32::MAX chains");
                (c, 0, EMPTY, None)
            }
        };
        // `own_leaf` reads `chain` and `pos`, so `v` is pushed first.
        self.chain.push(chain);
        self.pos.push(pos);
        self.own_leaf.push(EMPTY);
        if !(self.mutant == Mutant::KeepBase && base.is_some()) {
            for &d in deps {
                if Some(d) == base {
                    continue;
                }
                root = self.arena.union(root, self.trie[d as usize]);
                let l = self.own_leaf(d);
                root = self.arena.union(root, l);
            }
        }
        self.trie.push(root);
        match ext {
            Some(_) => {
                self.tails[chain as usize] = v;
                self.extensions += 1;
            }
            None => self.tails.push(v),
        }
        let (leaves, branches) = self.arena.store(root);
        let f_rows = match base {
            Some(p) => self.arena.count_greater(root, self.trie[p as usize], chain),
            None => self.arena.count_greater(root, EMPTY, chain),
        };
        Cost {
            leaves,
            branches,
            f_rows: u32::try_from(f_rows).expect("rows fit u32"),
            steps: u32::try_from(self.arena.steps - steps0).unwrap_or(u32::MAX),
            allocated: u32::try_from(self.arena.allocated() - alloc0).unwrap_or(u32::MAX),
        }
    }

    /// `T(v)[c]`, or −1; trie node visits are counted in the arena.
    pub fn lookup(&mut self, v: u32, c: u32) -> i64 {
        let i = v as usize;
        if self.chain[i] == c {
            return i64::from(self.pos[i]);
        }
        self.arena.get(self.trie[i], c).map_or(-1, i64::from)
    }

    /// Whether `g` is in the strict past of an op with direct dependencies
    /// `deps`: one probe per dependency, stopping at the first hit. Returns
    /// the answer and the probes made.
    pub fn in_past(&mut self, deps: &[u32], g: u32) -> (bool, u64) {
        let (c, p) = (self.chain[g as usize], i64::from(self.pos[g as usize]));
        let mut probes = 0;
        for &d in deps {
            probes += 1;
            if self.lookup(d, c) >= p {
                return (true, probes);
            }
        }
        (false, probes)
    }

    /// Whether the distinct ops `f` form an antichain, by scanning each op's
    /// table entries. Two ops on one chain are comparable. Otherwise `a` is
    /// in the past of `b ≠ a` exactly when `T(b)[chain(a)] ≥ pos(a)` with
    /// `chain(a) ≠ chain(b)`, an entry that `b`'s trie holds exactly. Costs
    /// the sum of the tries' sizes, not `|f|²`. Returns the answer and the
    /// entries scanned.
    pub fn antichain_by_scan(&self, f: &[u32]) -> (bool, u64) {
        let mut on_chain: std::collections::HashMap<u32, u32> =
            std::collections::HashMap::with_capacity(f.len());
        for &a in f {
            let dup = on_chain
                .insert(self.chain[a as usize], self.pos[a as usize])
                .is_some();
            if dup && self.mutant != Mutant::ScanNoChainCheck {
                return (false, 0);
            }
        }
        let mut scanned = 0u64;
        let mut es = Vec::new();
        for &b in f {
            es.clear();
            self.arena.entries(self.trie[b as usize], &mut es);
            for &(c, val) in &es {
                if c == self.chain[b as usize] {
                    continue;
                }
                scanned += 1;
                if on_chain.get(&c).is_some_and(|&p| val >= p) {
                    return (false, scanned);
                }
            }
        }
        (true, scanned)
    }

    /// Whether any revocation is in the strict past of an op with direct
    /// dependencies `deps`, given each revoking chain's first revoking
    /// position: `O(d · r)` probes. Returns the answer and the probes.
    pub fn revoked(&mut self, deps: &[u32], first: &[(u32, u32)]) -> (bool, u64) {
        let mut probes = 0;
        for &(c, f) in first {
            for &d in deps {
                probes += 1;
                if self.lookup(d, c) >= i64::from(f) {
                    return (true, probes);
                }
            }
        }
        (false, probes)
    }
}
