//! P1's inputs (method, "Inputs"): the spike 2 database in two
//! reconstructed admission orders, the adversarial layers on it, and the
//! synthetic inputs.
//!
//! **Invariant.** An [`Input`]'s ops are in an admission order: every
//! dependency of op `i` is an op `j < i`, and `parents` and `auth` are
//! disjoint.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use anyhow::{Context, Result, bail};
use deve_model::{NodeKind, NodeRef, OpId, Payload, Target};
use redb::{ReadableDatabase, ReadableTable};

use crate::spike2::store::{DOC_OPS, REJECTED_LOG, decode_stored};

/// The DAG an op belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Dag {
    /// Governance.
    Repo,
    /// The file tree.
    Tree,
    /// A document, by dense number.
    Doc(u32),
}

/// What the simulated B5 queries read of an op.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A grant.
    Grant,
    /// The revocation of this grant.
    Revocation(u32),
    /// An anchor with this frontier.
    Anchor(Vec<u32>),
    /// A `Revert` of these ops.
    Revert(Vec<u32>),
    /// A move that creates a document.
    CreateDoc,
    /// Anything else.
    Other,
}

/// One admitted op.
#[derive(Clone, Debug)]
pub struct Node {
    /// Its DAG.
    pub dag: Dag,
    /// Own-DAG parents.
    pub parents: Vec<u32>,
    /// Other dependencies.
    pub auth: Vec<u32>,
    /// The grant it names, if any.
    pub grant: Option<u32>,
    /// For a document op, the move that created the document.
    pub doc_move: Option<u32>,
    /// What the queries read.
    pub kind: Kind,
}

impl Node {
    /// `parents` then `auth`.
    pub fn deps(&self) -> Vec<u32> {
        let mut d = self.parents.clone();
        d.extend_from_slice(&self.auth);
        d
    }
}

/// An input: ops in an admission order.
pub struct Input {
    /// Its name in the artifact.
    pub name: String,
    /// How it was made.
    pub note: String,
    /// The ops.
    pub nodes: Vec<Node>,
}

impl Input {
    /// Checks the module invariant.
    pub fn check(&self) -> Result<()> {
        for (i, n) in self.nodes.iter().enumerate() {
            let i = i as u32;
            for &d in n.parents.iter().chain(&n.auth) {
                if d >= i {
                    bail!("{}: op {i} depends on a later op {d}", self.name);
                }
            }
            let p: BTreeSet<_> = n.parents.iter().collect();
            if p.len() != n.parents.len() || n.auth.iter().any(|a| p.contains(a)) {
                bail!("{}: op {i} repeats a dependency", self.name);
            }
            let a: BTreeSet<_> = n.auth.iter().collect();
            if a.len() != n.auth.len() {
                bail!("{}: op {i} repeats an auth dependency", self.name);
            }
        }
        Ok(())
    }
}

/// splitmix64, seeded.
pub struct Rng(pub u64);

impl Rng {
    /// The next value.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`, `n > 0`.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}

// ---------------------------------------------------------------- spike 2

/// An op read from the database, before ordering.
struct RawOp {
    id: OpId,
    dag: RawDag,
    parents: Vec<OpId>,
    auth: Vec<OpId>,
    grant: Option<OpId>,
    kind: RawKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RawDag {
    Repo,
    Tree,
    Doc([u8; 32]),
}

enum RawKind {
    Grant,
    Revocation(OpId),
    Anchor(Vec<OpId>),
    Revert(Vec<OpId>),
    CreateDoc,
    Other,
}

/// The spike 2 database's admitted ops, by log in `seq` order, with each
/// log's count of setup ops.
pub struct Spike2 {
    ops: Vec<RawOp>,
    /// Per log, its ops' raw indices in `seq` order.
    logs: Vec<Vec<u32>>,
    /// Per log, how many of its first ops were written by setup.
    setup_len: Vec<usize>,
    by_id: HashMap<OpId, u32>,
}

/// Reads the `DOC_OPS` table of `db` into logs, without the rejected log,
/// converting each op with `f`.
fn read_logs<T>(
    db: &Path,
    mut f: impl FnMut(OpId, deve_model::Op) -> T,
) -> Result<BTreeMap<[u8; 32], Vec<T>>> {
    let db = crate::spike2::store::open(db)?;
    let txn = db.begin_read()?;
    let table = txn.open_table(DOC_OPS)?;
    let mut logs: BTreeMap<[u8; 32], Vec<T>> = BTreeMap::new();
    for e in table.range(..)? {
        let (k, v) = e?;
        let key = k.value();
        let log: [u8; 32] = key[..32].try_into()?;
        if log == REJECTED_LOG {
            continue;
        }
        let seq = u32::from_be_bytes(key[32..].try_into()?);
        let (id, op) = decode_stored(v.value())?;
        let l = logs.entry(log).or_default();
        if l.len() != seq as usize {
            bail!(
                "log {} skips seq {}",
                crate::spike2::store::hex(&log),
                l.len()
            );
        }
        l.push(f(id, op));
    }
    Ok(logs)
}

/// The compact record of a stored op.
fn raw(id: OpId, op: deve_model::Op) -> RawOp {
    let dag = match op.target {
        Target::Repository => RawDag::Repo,
        Target::Tree => RawDag::Tree,
        Target::Doc(d) => RawDag::Doc(d.0),
    };
    let kind = match &op.payload {
        Payload::Grant(_) => RawKind::Grant,
        Payload::Revocation(r) => RawKind::Revocation(r.grant),
        Payload::Anchor(a) => RawKind::Anchor(a.frontier.iter().copied().collect()),
        Payload::Revert { targets } => RawKind::Revert(targets.clone()),
        Payload::Move(m) if m.child == NodeRef::New(NodeKind::Doc) => RawKind::CreateDoc,
        _ => RawKind::Other,
    };
    RawOp {
        id,
        dag,
        parents: op.parents.iter().copied().collect(),
        auth: op.auth_deps.iter().copied().collect(),
        grant: op.grant,
        kind,
    }
}

impl Spike2 {
    /// Reads the run's database `db`, and `setup` for the setup's log
    /// lengths.
    pub fn read(db: &Path, setup: &Path) -> Result<Self> {
        let setup_logs = read_logs(setup, |id, _| id).context("reading the setup database")?;
        let run_logs = read_logs(db, raw).context("reading the run database")?;
        let mut ops = Vec::new();
        let mut logs = Vec::new();
        let mut setup_len = Vec::new();
        let mut by_id = HashMap::new();
        for (log, entries) in run_logs {
            let setup_ids = setup_logs.get(&log).map_or(&[][..], Vec::as_slice);
            let mut idx = Vec::with_capacity(entries.len());
            for (seq, r) in entries.into_iter().enumerate() {
                if seq < setup_ids.len() && setup_ids[seq] != r.id {
                    bail!("the run's log differs from setup's at seq {seq}");
                }
                let i = u32::try_from(ops.len())?;
                if by_id.insert(r.id, i).is_some() {
                    bail!("an op is stored twice");
                }
                ops.push(r);
                idx.push(i);
            }
            logs.push(idx);
            setup_len.push(setup_ids.len());
        }
        let total: usize = setup_logs.values().map(Vec::len).sum();
        if setup_len.iter().sum::<usize>() != total {
            bail!("a setup log is missing from the run");
        }
        Ok(Self {
            ops,
            logs,
            setup_len,
            by_id,
        })
    }

    /// Admitted ops.
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Ops written by setup.
    pub fn setup_ops(&self) -> usize {
        self.setup_len.iter().sum()
    }

    fn dep_raw(&self, id: &OpId) -> Result<u32> {
        self.by_id
            .get(id)
            .copied()
            .context("a dependency is not an admitted op")
    }

    fn raw_deps(&self, i: u32) -> Result<Vec<u32>> {
        let o = &self.ops[i as usize];
        o.parents
            .iter()
            .chain(&o.auth)
            .map(|d| self.dep_raw(d))
            .collect()
    }

    /// The interleaved order: per phase, a seeded random choice among the
    /// logs whose next op is ready, each log kept in `seq` order.
    pub fn interleaved(&self, seed: u64) -> Result<Input> {
        let n = self.ops.len();
        let mut emitted = vec![false; n];
        let mut order = Vec::with_capacity(n);
        let mut rng = Rng(seed);
        for phase in 0..2 {
            let range = |l: usize| -> (usize, usize) {
                if phase == 0 {
                    (0, self.setup_len[l])
                } else {
                    (self.setup_len[l], self.logs[l].len())
                }
            };
            let mut next: Vec<usize> = (0..self.logs.len()).map(|l| range(l).0).collect();
            let mut missing: Vec<u32> = vec![0; self.logs.len()];
            let mut waiters: HashMap<u32, Vec<usize>> = HashMap::new();
            let mut ready: Vec<usize> = Vec::new();
            let mut left = 0usize;
            // Makes log `l`'s next op its head, if any.
            let head = |l: usize,
                        next: &[usize],
                        missing: &mut [u32],
                        waiters: &mut HashMap<u32, Vec<usize>>,
                        ready: &mut Vec<usize>,
                        emitted: &[bool]|
             -> Result<()> {
                if next[l] >= range(l).1 {
                    return Ok(());
                }
                let x = self.logs[l][next[l]];
                let mut m = 0;
                for d in self.raw_deps(x)? {
                    if !emitted[d as usize] {
                        m += 1;
                        waiters.entry(d).or_default().push(l);
                    }
                }
                missing[l] = m;
                if m == 0 {
                    ready.push(l);
                }
                Ok(())
            };
            for l in 0..self.logs.len() {
                let (a, b) = range(l);
                left += b - a;
                head(l, &next, &mut missing, &mut waiters, &mut ready, &emitted)?;
            }
            while left > 0 {
                if ready.is_empty() {
                    bail!("no log is ready: a dependency is never admitted");
                }
                let r = rng.below(ready.len() as u64) as usize;
                let l = ready.swap_remove(r);
                let x = self.logs[l][next[l]];
                emitted[x as usize] = true;
                order.push(x);
                left -= 1;
                next[l] += 1;
                head(l, &next, &mut missing, &mut waiters, &mut ready, &emitted)?;
                if let Some(ws) = waiters.remove(&x) {
                    for w in ws {
                        missing[w] -= 1;
                        if missing[w] == 0 {
                            ready.push(w);
                        }
                    }
                }
            }
        }
        self.build(
            "I0-interleaved",
            &format!("spike 2, interleaved order, seed {seed:#x}"),
            &order,
        )
    }

    /// The log-blocked order: per phase, logs in key order, each in `seq`
    /// order, emitting the prefix of a dependency's log first.
    pub fn log_blocked(&self) -> Result<Input> {
        let n = self.ops.len();
        let mut emitted = vec![false; n];
        let mut order = Vec::with_capacity(n);
        let mut next = vec![0usize; self.logs.len()];
        // The log and seq of every op.
        let mut place = vec![(0usize, 0usize); n];
        for (l, ops) in self.logs.iter().enumerate() {
            for (s, &x) in ops.iter().enumerate() {
                place[x as usize] = (l, s);
            }
        }
        for phase in 0..2 {
            for l0 in 0..self.logs.len() {
                let end = if phase == 0 {
                    self.setup_len[l0]
                } else {
                    self.logs[l0].len()
                };
                if end == 0 {
                    continue;
                }
                let mut stack = vec![(l0, end - 1)];
                while let Some(&(l, upto)) = stack.last() {
                    if next[l] > upto {
                        stack.pop();
                        continue;
                    }
                    let x = self.logs[l][next[l]];
                    let dep = self
                        .raw_deps(x)?
                        .into_iter()
                        .find(|&d| !emitted[d as usize]);
                    match dep {
                        Some(d) => {
                            let (dl, ds) = place[d as usize];
                            if stack.len() > n {
                                bail!("a dependency cycle");
                            }
                            stack.push((dl, ds));
                        }
                        None => {
                            emitted[x as usize] = true;
                            order.push(x);
                            next[l] += 1;
                        }
                    }
                }
            }
        }
        self.build("I0-log-blocked", "spike 2, log-blocked order", &order)
    }

    /// The input for `order`, a permutation of the raw ops.
    fn build(&self, name: &str, note: &str, order: &[u32]) -> Result<Input> {
        let mut at = vec![u32::MAX; self.ops.len()];
        for (i, &x) in order.iter().enumerate() {
            at[x as usize] = u32::try_from(i)?;
        }
        let mut docs: HashMap<[u8; 32], u32> = HashMap::new();
        let map = |id: &OpId| -> Result<u32> {
            let a = at[self.dep_raw(id)? as usize];
            if a == u32::MAX {
                bail!("an op is missing from the order");
            }
            Ok(a)
        };
        let mut nodes = Vec::with_capacity(order.len());
        for &x in order {
            let o = &self.ops[x as usize];
            let dag = match o.dag {
                RawDag::Repo => Dag::Repo,
                RawDag::Tree => Dag::Tree,
                RawDag::Doc(d) => {
                    let k = docs.len() as u32;
                    Dag::Doc(*docs.entry(d).or_insert(k))
                }
            };
            let doc_move = match o.dag {
                RawDag::Doc(d) => Some(map(&OpId(d)).context("a document's creating move")?),
                _ => None,
            };
            let kind = match &o.kind {
                RawKind::Grant => Kind::Grant,
                RawKind::Revocation(g) => Kind::Revocation(map(g)?),
                RawKind::Anchor(f) => Kind::Anchor(f.iter().map(&map).collect::<Result<_>>()?),
                RawKind::Revert(t) => Kind::Revert(t.iter().map(&map).collect::<Result<_>>()?),
                RawKind::CreateDoc => Kind::CreateDoc,
                RawKind::Other => Kind::Other,
            };
            let _ = o.id;
            nodes.push(Node {
                dag,
                parents: o.parents.iter().map(&map).collect::<Result<_>>()?,
                auth: o.auth.iter().map(&map).collect::<Result<_>>()?,
                grant: o.grant.as_ref().map(&map).transpose()?,
                doc_move,
                kind,
            });
        }
        let input = Input {
            name: name.into(),
            note: note.into(),
            nodes,
        };
        input.check()?;
        Ok(input)
    }
}

// ------------------------------------------------------- adversarial layers

/// Rewrites an input op by op, tracking each DAG's heads, and lets a layer
/// inject ops and add `auth_deps`.
struct Rewriter {
    nodes: Vec<Node>,
    /// The current heads of governance, the tree, and each document.
    gov: BTreeSet<u32>,
    tree: BTreeSet<u32>,
    docs: BTreeMap<u32, BTreeSet<u32>>,
    /// A grant every injected op can name: the first grant admitted.
    grant: Option<u32>,
    /// Old index → new index.
    map: Vec<u32>,
}

impl Rewriter {
    fn new(n: usize) -> Self {
        Self {
            nodes: Vec::with_capacity(n + n / 50),
            gov: BTreeSet::new(),
            tree: BTreeSet::new(),
            docs: BTreeMap::new(),
            grant: None,
            map: Vec::with_capacity(n),
        }
    }

    fn heads_mut(&mut self, dag: Dag) -> &mut BTreeSet<u32> {
        match dag {
            Dag::Repo => &mut self.gov,
            Dag::Tree => &mut self.tree,
            Dag::Doc(d) => self.docs.entry(d).or_default(),
        }
    }

    /// Emits `n`, whose dependencies are already new indices.
    fn emit(&mut self, n: Node) -> u32 {
        let i = self.nodes.len() as u32;
        let dag = n.dag;
        let parents = n.parents.clone();
        if n.kind == Kind::Grant && self.grant.is_none() {
            self.grant = Some(i);
        }
        let h = self.heads_mut(dag);
        for p in &parents {
            h.remove(p);
        }
        h.insert(i);
        self.nodes.push(n);
        i
    }

    /// Emits old op `n` with its dependencies remapped, plus `extra` auth
    /// dependencies (new indices) not already among them.
    fn emit_old(&mut self, n: &Node, extra: &[u32]) -> u32 {
        let m = |x: &u32| self.map[*x as usize];
        let parents: Vec<u32> = n.parents.iter().map(m).collect();
        let mut auth: Vec<u32> = n.auth.iter().map(m).collect();
        for &e in extra {
            if !auth.contains(&e) && !parents.contains(&e) {
                auth.push(e);
            }
        }
        let kind = match &n.kind {
            Kind::Revocation(g) => Kind::Revocation(m(g)),
            Kind::Anchor(f) => Kind::Anchor(f.iter().map(m).collect()),
            Kind::Revert(t) => Kind::Revert(t.iter().map(m).collect()),
            k => k.clone(),
        };
        let node = Node {
            dag: n.dag,
            parents,
            auth,
            grant: n.grant.as_ref().map(m),
            doc_move: n.doc_move.as_ref().map(m),
            kind,
        };
        let i = self.emit(node);
        self.map.push(i);
        i
    }

    /// The maximal elements of every document's and the tree's heads under
    /// ledger order: one search over the union of their strict pasts.
    fn maximal_heads(&self) -> Vec<u32> {
        let heads: Vec<u32> = self
            .docs
            .values()
            .flatten()
            .chain(&self.tree)
            .copied()
            .collect();
        let mut seen = vec![false; self.nodes.len()];
        let mut stack: Vec<u32> = Vec::new();
        for &h in &heads {
            stack.extend(self.nodes[h as usize].deps());
        }
        while let Some(x) = stack.pop() {
            if std::mem::replace(&mut seen[x as usize], true) {
                continue;
            }
            stack.extend(self.nodes[x as usize].deps());
        }
        let mut f: Vec<u32> = heads.into_iter().filter(|&h| !seen[h as usize]).collect();
        f.sort_unstable();
        f
    }

    /// An anchor over every maximal head, as a child of `gov_parents`.
    fn anchor(&mut self, gov_parents: Vec<u32>) -> u32 {
        let f = self.maximal_heads();
        let grant = self.grant.expect("a grant before the first anchor");
        let mut auth = f.clone();
        if !gov_parents.contains(&grant) {
            auth.push(grant);
        }
        self.emit(Node {
            dag: Dag::Repo,
            parents: gov_parents,
            auth,
            grant: Some(grant),
            doc_move: None,
            kind: Kind::Anchor(f),
        })
    }

    /// A root-signed grant, as a child of `gov_parents`.
    fn grant(&mut self, gov_parents: Vec<u32>) -> u32 {
        self.emit(Node {
            dag: Dag::Repo,
            parents: gov_parents,
            auth: Vec::new(),
            grant: None,
            doc_move: None,
            kind: Kind::Grant,
        })
    }

    fn finish(self, name: &str, note: String) -> Result<Input> {
        let input = Input {
            name: name.into(),
            note,
            nodes: self.nodes,
        };
        input.check()?;
        Ok(input)
    }
}

/// I1: repository-wide anchors at 25, 50, 75 and 100%, each followed by a
/// grant that every document's next op names.
pub fn i1_anchors(base: &Input) -> Result<Input> {
    let n = base.nodes.len();
    let points: Vec<usize> = [1, 2, 3, 4].iter().map(|q| n * q / 4).collect();
    let mut w = Rewriter::new(n);
    let mut pending: Option<u32> = None;
    let mut named: BTreeSet<u32> = BTreeSet::new();
    for (i, node) in base.nodes.iter().enumerate() {
        let extra: Vec<u32> = match (node.dag, pending) {
            (Dag::Doc(d), Some(g)) if named.insert(d) => vec![g],
            _ => Vec::new(),
        };
        w.emit_old(node, &extra);
        if points.contains(&(i + 1)) {
            let gov: Vec<u32> = w.gov.iter().copied().collect();
            let a = w.anchor(gov);
            pending = Some(w.grant(vec![a]));
            named.clear();
        }
    }
    w.finish(
        "I1-anchors",
        format!("{}; repository-wide anchors at 25/50/75/100%", base.note),
    )
}

/// I2: an anchor over every head each `every` ops, chained in governance.
pub fn i2_periodic(base: &Input, every: usize) -> Result<Input> {
    let mut w = Rewriter::new(base.nodes.len());
    for (i, node) in base.nodes.iter().enumerate() {
        w.emit_old(node, &[]);
        if (i + 1) % every == 0 {
            let gov: Vec<u32> = w.gov.iter().copied().collect();
            w.anchor(gov);
        }
    }
    w.finish(
        "I2-periodic-anchors",
        format!("{}; an anchor over every head each {every} ops", base.note),
    )
}

/// I3: at 50%, two anchors on concurrent governance heads (the second at
/// 52%), joined by a grant every document's next op names.
pub fn i3_concurrent(base: &Input) -> Result<Input> {
    let n = base.nodes.len();
    let (p1, p2) = (n / 2, n * 52 / 100);
    let mut w = Rewriter::new(n);
    let mut fork: Vec<u32> = Vec::new();
    let mut first = None;
    let mut pending: Option<u32> = None;
    let mut named: BTreeSet<u32> = BTreeSet::new();
    for (i, node) in base.nodes.iter().enumerate() {
        let extra: Vec<u32> = match (node.dag, pending) {
            (Dag::Doc(d), Some(g)) if named.insert(d) => vec![g],
            _ => Vec::new(),
        };
        // Governance ops from the base would join the fork early: keep
        // them, they are rare and only make the join wider.
        w.emit_old(node, &extra);
        if i + 1 == p1 {
            fork = w.gov.iter().copied().collect();
            first = Some(w.anchor(fork.clone()));
        }
        if i + 1 == p2 {
            let a1 = first.context("the first anchor")?;
            let a2 = w.anchor(fork.clone());
            pending = Some(w.grant(vec![a1, a2]));
        }
    }
    w.finish(
        "I3-concurrent-anchors",
        format!(
            "{}; anchors on concurrent governance heads at 50% and 52%, joined",
            base.note
        ),
    )
}

/// I4: a `share` per mille of document ops also name the current head of
/// another random document.
pub fn i4_cross_doc(base: &Input, per_mille: u64, seed: u64) -> Result<Input> {
    let mut w = Rewriter::new(base.nodes.len());
    let mut rng = Rng(seed);
    let mut docs: Vec<u32> = Vec::new();
    let mut known: BTreeSet<u32> = BTreeSet::new();
    for node in &base.nodes {
        let mut extra = Vec::new();
        if let Dag::Doc(d) = node.dag
            && docs.len() > 1
            && rng.below(1000) < per_mille
        {
            let other = loop {
                let o = docs[rng.below(docs.len() as u64) as usize];
                if o != d {
                    break o;
                }
            };
            let heads = &w.docs[&other];
            let h = *heads
                .iter()
                .nth(rng.below(heads.len() as u64) as usize)
                .expect("a document has a head");
            extra.push(h);
        }
        w.emit_old(node, &extra);
        if let Dag::Doc(d) = node.dag
            && known.insert(d)
        {
            docs.push(d);
        }
    }
    w.finish(
        "I4-cross-doc",
        format!(
            "{}; {per_mille}‰ of document ops name another document's head",
            base.note
        ),
    )
}

// ------------------------------------------------------------- synthetic

/// I5: a governance chain of `gov_ops` ops and 8 documents typed in turn,
/// each op naming the current governance head; forks of width 10, 100 and
/// 1,000 in the documents, each followed by a join. Every tenth governance
/// op revokes an unused grant.
pub fn i5_governance_chain(gov_ops: usize) -> Result<Input> {
    let mut nodes: Vec<Node> = Vec::new();
    let push = |nodes: &mut Vec<Node>, n: Node| -> u32 {
        nodes.push(n);
        (nodes.len() - 1) as u32
    };
    let g0 = push(
        &mut nodes,
        Node {
            dag: Dag::Repo,
            parents: vec![],
            auth: vec![],
            grant: None,
            doc_move: None,
            kind: Kind::Grant,
        },
    );
    let mut gov = g0;
    let mut tree: Option<u32> = None;
    let mut moves = Vec::new();
    for _ in 0..8 {
        let m = push(
            &mut nodes,
            Node {
                dag: Dag::Tree,
                parents: tree.into_iter().collect(),
                auth: vec![g0],
                grant: Some(g0),
                doc_move: None,
                kind: Kind::CreateDoc,
            },
        );
        tree = Some(m);
        moves.push(m);
    }
    let mut heads: Vec<Vec<u32>> = vec![Vec::new(); 8];
    let mut grants: Vec<u32> = Vec::new();
    let forks = [
        (gov_ops / 4, 10usize),
        (gov_ops / 2, 100),
        (3 * gov_ops / 4, 1000),
    ];
    let doc_op = |nodes: &mut Vec<Node>, d: usize, parents: Vec<u32>, gov: u32, m: u32| -> u32 {
        let mut auth = vec![gov];
        if parents.is_empty() {
            auth.push(m);
        }
        if gov != g0 {
            auth.push(g0);
        }
        nodes.push(Node {
            dag: Dag::Doc(d as u32),
            parents,
            auth,
            grant: Some(g0),
            doc_move: Some(m),
            kind: Kind::Other,
        });
        (nodes.len() - 1) as u32
    };
    for i in 0..gov_ops {
        let kind = if i % 10 == 9 && grants.len() > 5 {
            Kind::Revocation(grants[grants.len() - 5])
        } else {
            Kind::Grant
        };
        let is_grant = kind == Kind::Grant;
        gov = push(
            &mut nodes,
            Node {
                dag: Dag::Repo,
                parents: vec![gov],
                auth: vec![],
                grant: None,
                doc_move: None,
                kind,
            },
        );
        if is_grant {
            grants.push(gov);
        }
        let d = i % 8;
        if let Some(&(_, w)) = forks.iter().find(|&&(at, _)| at == i) {
            let base = heads[d].clone();
            let tips: Vec<u32> = (0..w)
                .map(|_| doc_op(&mut nodes, d, base.clone(), gov, moves[d]))
                .collect();
            heads[d] = vec![doc_op(&mut nodes, d, tips, gov, moves[d])];
        } else {
            let p = std::mem::take(&mut heads[d]);
            heads[d] = vec![doc_op(&mut nodes, d, p, gov, moves[d])];
        }
    }
    let input = Input {
        name: "I5-governance-chain".into(),
        note: format!(
            "synthetic: {gov_ops} governance ops in a chain, 8 documents typed in turn naming the governance head, forks of width 10/100/1000 then joins"
        ),
        nodes,
    };
    input.check()?;
    Ok(input)
}

/// I6: `docs` documents of `ops_per_doc` ops each, then one anchor over
/// every document's head.
pub fn i6_anchor(docs: usize, ops_per_doc: usize) -> Result<Input> {
    let mut nodes: Vec<Node> = vec![Node {
        dag: Dag::Repo,
        parents: vec![],
        auth: vec![],
        grant: None,
        doc_move: None,
        kind: Kind::Grant,
    }];
    let g0 = 0u32;
    let mut tree: Option<u32> = None;
    let mut heads = Vec::with_capacity(docs);
    for d in 0..docs {
        nodes.push(Node {
            dag: Dag::Tree,
            parents: tree.into_iter().collect(),
            auth: vec![g0],
            grant: Some(g0),
            doc_move: None,
            kind: Kind::CreateDoc,
        });
        let m = (nodes.len() - 1) as u32;
        tree = Some(m);
        let mut h: Option<u32> = None;
        for _ in 0..ops_per_doc {
            let mut auth = vec![g0];
            if h.is_none() {
                auth.push(m);
            }
            nodes.push(Node {
                dag: Dag::Doc(d as u32),
                parents: h.into_iter().collect(),
                auth,
                grant: Some(g0),
                doc_move: Some(m),
                kind: Kind::Other,
            });
            h = Some((nodes.len() - 1) as u32);
        }
        heads.push(h.expect("ops_per_doc > 0"));
    }
    nodes.push(Node {
        dag: Dag::Repo,
        parents: vec![g0],
        auth: heads.clone(),
        grant: Some(g0),
        doc_move: None,
        kind: Kind::Anchor(heads),
    });
    let input = Input {
        name: format!("I6-anchor-{docs}"),
        note: format!(
            "synthetic: {docs} documents of {ops_per_doc} ops, then one anchor over every head"
        ),
        nodes,
    };
    input.check()?;
    Ok(input)
}
