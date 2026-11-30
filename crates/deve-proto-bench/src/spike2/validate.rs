//! The store-backed validator of the B6 prototype (`docs/work/1b-b6.md`,
//! scope (a)): stages 1–12 of `docs/work/1b-b5.md` §A.7 for the op kinds
//! the load uses, against redb and the authority index.
//!
//! # Stages
//!
//! | Stage | Here |
//! |---|---|
//! | 1–4, 6 | [`verify`]: `deve-ledger`'s `parse_frame`, `rules_version`, `decode_body`, `check_binding`, `verify_op`. The verifier threads run it. |
//! | 5 | a lookup in `ops`, then in the parked pool ([`Validator::batch`]) |
//! | 7, 8 | the dependencies' headers |
//! | 9 | headers, the authority index, and induction (below) |
//! | 10 | §B.4 on `S(o)` ([`crate::spike2::authority`]) |
//! | 11 | the real `deve-crdt` kernels: one resident text replica per written document, and the tree |
//! | 12 | not implemented: a `CapacityExceeded` from the kernel is a fatal error |
//!
//! Every rejection is a `deve_ledger::Rejection`, in the stage order the
//! reference ledger (`deve-ledger/src/ledger.rs`, `views.rs`, `authz.rs`)
//! uses, so the differential test compares codes, not just outcomes.
//!
//! # Supported input
//!
//! The support claim is narrow on purpose (B6 review 12):
//!
//! - **Kinds, on `MAIN` only:** `Grant`, `Revocation`, `Insert`, `Delete`,
//!   `Undo` and `Revert` on a document, and a creating `Move` (of a `Doc` or
//!   a `Dir`) **only under `ROOT`**. A creating move under any other node,
//!   which B5 would judge (`UnknownNode`, `NotADirectory`, or admission
//!   under a directory), is outside the prototype.
//! - **Parked ops live in memory only.** They are not persisted, so a
//!   reopened validator has neither their state nor their first verified
//!   signature, and a re-sent copy is judged as new. The run never reopens;
//!   the differential test reopens only with an empty pool.
//! - **Anything else aborts:** an `Anchor`, a non-`MAIN` text or tree op, a
//!   move of an existing node, a creating move under another parent, a tree
//!   `Undo` or `Revert`, a capacity hold. Each is a fatal error, never a B5
//!   code: the prototype does not judge it, and the run stops.
//!
//! # Past reads without a past walk
//!
//! The reference ledger walks `ledger_past(o)` or `replay_past(o)` for
//! several checks. Here each is settled from headers, `S(o)` and induction
//! over admitted ops, and an exact walk over stored frames runs only when
//! the answer is still open (counted in [`Counts::past_walks`]):
//!
//! - **§B.4 steps 1, 7 and the named grant of a `Revocation`:** `S(o)` is
//!   exactly the governance ops of `ledger_past(o)`. A grant naming an
//!   admitted op that is not governance (step 2, `NotAGrant` versus step 1,
//!   `GrantNotInPast`) walks.
//! - **§B.3 rule 3, the document's creating move `d ∈ ledger_past(o)`:**
//!   true if `o` has a parent (rule 1 put it on `Doc(d)`, and that parent's
//!   own rule 3 put `d` in its past), or an `auth_dep` that is `d` or an op
//!   on `Doc(d)` (same induction). Otherwise it walks.
//! - **A `Revert`'s targets in `replay_past(o)`:** true for a target among
//!   the parents; otherwise a walk of the document's own DAG, pruned below
//!   the smallest target `seq` (an ancestor has a smaller `seq`, store
//!   module docs).
//!
//! The load's valid ops never walk.
//!
//! # Parked ops
//!
//! An op with a dependency not admitted (not stored, or parked) waits in
//! memory, registered under each missing dependency. When a dependency is
//! admitted or rejected, its waiting ops re-run from stage 7 in arrival
//! order, repeatedly, as the reference ledger's fixpoint does
//! ([`Validator::batch`]). The pool is not persisted (`docs/work/1b-b6.md`:
//! "wait in memory").
//!
//! # Writes
//!
//! A batch is one redb write transaction, committed with
//! `Durability::Immediate`. Stages 5 and 7–10 read through that
//! transaction's tables, so an op sees the ops admitted earlier in the same
//! batch. The kernels are updated in memory as ops are admitted; a failed
//! commit leaves them ahead of the disk, so it must end the process.

use super::authority::{Authority, GovBody};
use super::store::{
    DOC_OPS, DOCS, HEADER_LEN, Header, Kind, LogEntry, LogKind, META, NO_SUMMARY, OPS,
    REJECTED_LOG, REPO_LOG, Stored, TREE_LOG, decode_stored, doc_key, load_doc, text_event,
};
use anyhow::{Context, Result, anyhow, bail};
use deve_crdt::ReplayError;
use deve_crdt::text::{EgWalkerText, TextReplica, VisibleChange};
use deve_crdt::tree::{MoveTree, TreeReplica};
use deve_ledger::{
    Descriptor, Error, Level, Rejection, State, Unauthorized, check_binding, decode_body,
    parse_frame, rules_version, verify_op,
};
use deve_model::{
    ActorId, BranchId, Caps, DocId, Grant, NodeId, NodeKind, NodeRef, Op, OpId, Payload,
    ProposalScope, RepoId, SignerKey, Target, TreeEvent, TreeOp,
};
use redb::{Database, Durability, ReadableDatabase, ReadableTable, Table};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

/// A delivered copy that passed stages 1–4 and 6, with the caller's `meta`.
#[derive(Clone, Debug)]
pub struct Verified<M> {
    /// The frame as received.
    pub frame: Vec<u8>,
    /// Its `OpId`.
    pub id: OpId,
    /// The decoded op.
    pub op: Op,
    /// Caller data carried through to the op's [`Decision`]s.
    pub meta: M,
}

/// A copy refused by [`verify`], with the reference ledger's response
/// class.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// `copy-refused`: framing, an unsupported version, a bad signature.
    CopyRefused(Error),
    /// `rejected`, not recorded: stages 2–4.
    Rejected(Error),
}

/// Stages 1–4 and 6 of a delivered frame (§A.7), in order. Stage 5 needs
/// the store and runs in the writer ([`Validator::batch`]).
///
/// The reference ledger runs stage 5 before stage 6; doing 6 first changes
/// no answer: a copy whose signature fails is copy-refused either way (a
/// stored op's kept signature verified, so an identical copy verifies too).
///
/// # Errors
///
/// The first failing stage, classified as the reference ledger does.
pub fn verify<M>(
    frame: Vec<u8>,
    repo: &RepoId,
    root_key: &SignerKey,
    meta: M,
) -> Result<Verified<M>, Refused> {
    let (op, id) = {
        let f = parse_frame(&frame).map_err(Refused::CopyRefused)?;
        let class = |e: Error| {
            if e.is_copy_refused() {
                Refused::CopyRefused(e)
            } else {
                Refused::Rejected(e)
            }
        };
        rules_version(f.body, &[1]).map_err(class)?;
        let d = decode_body(f.body).map_err(class)?;
        check_binding(&d.op, repo, root_key).map_err(class)?;
        verify_op(f.body, &d.op.signer, f.signature).map_err(Refused::CopyRefused)?;
        (d.op, d.id)
    };
    Ok(Verified {
        frame,
        id,
        op,
        meta,
    })
}

/// What happened to an op in a batch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// Its first valid copy: `new:<state>`.
    New(State),
    /// A later copy: `duplicate:<recorded state>`.
    Duplicate(State),
    /// A parked op re-run after a dependency changed, with its new state.
    Woken(State),
}

/// One [`Event`] of one op.
#[derive(Clone, Debug)]
pub struct Decision<M> {
    /// The op's `meta`.
    pub meta: M,
    /// Its `OpId`.
    pub id: OpId,
    /// Its document, for a text op.
    pub doc: Option<DocId>,
    /// What happened.
    pub event: Event,
}

/// The counters of a validator since it was created or opened.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Counts {
    /// Ops admitted.
    pub admitted: u64,
    /// Ops rejected, by the spec's name.
    pub rejected: BTreeMap<String, u64>,
    /// Ops parked on their first judgement.
    pub parked: u64,
    /// Parked ops re-run.
    pub woken: u64,
    /// Duplicate copies.
    pub duplicates: u64,
    /// Exact past walks (module docs), all kinds.
    pub past_walks: u64,
    /// Walks for §B.3 rule 3, the document's creating move.
    pub walks_document: u64,
    /// Walks for `NotAGrant` against `GrantNotInPast`.
    pub walks_grant: u64,
    /// Walks for a `Revert`'s targets.
    pub walks_revert: u64,
    /// Documents the writer replayed from redb to judge an op.
    pub writer_cold_loads: u64,
}

/// What one batch did.
#[derive(Clone, Debug, Default)]
pub struct BatchStats {
    /// Ops taken from the source, duplicates included.
    pub ops: usize,
    /// Their frame bytes.
    pub bytes: usize,
    /// From the transaction's start to the end of the last op's stages
    /// 5–12 and the index write: validate and apply.
    pub apply_ns: u64,
    /// The commit with `Durability::Immediate`.
    pub commit_ns: u64,
    /// Documents with an op admitted in the batch, ascending.
    pub touched: Vec<DocId>,
}

/// A resident text replica: the kernel, its frontier and its op count.
pub struct Resident {
    /// The kernel replica.
    pub text: EgWalkerText,
    /// The frontier of the admitted ops.
    pub frontier: BTreeSet<OpId>,
    /// Admitted ops.
    pub ops: u32,
}

struct ParkedOp<M> {
    arrival: u64,
    v: Verified<M>,
}

/// The verdict of stages 7–11 on one op.
enum Verdict {
    Park,
    Reject(Rejection),
    Admit { summary: u32, level: Option<Level> },
}

/// The write transaction's tables.
struct Tx<'t> {
    ops: Table<'t, &'static [u8; 32], &'static [u8; HEADER_LEN]>,
    doc_ops: Table<'t, &'static [u8; 36], &'static [u8]>,
    docs: Table<'t, &'static [u8; 32], &'static [u8]>,
}

impl Tx<'_> {
    fn header(&self, id: &OpId) -> Result<Option<Header>> {
        self.ops
            .get(&id.0)?
            .map(|g| Header::decode(g.value()))
            .transpose()
    }

    /// The header of an op known to be admitted.
    fn admitted(&self, id: &OpId) -> Result<Header> {
        let h = self.header(id)?.context("an admitted op has no header")?;
        debug_assert_eq!(h.state, Stored::Admitted);
        Ok(h)
    }

    fn decoded(&self, h: &Header) -> Result<Op> {
        let g = self
            .doc_ops
            .get(&doc_key(&h.log, h.seq))?
            .context("a header names a missing frame")?;
        Ok(decode_stored(g.value())?.1)
    }

    /// The next `seq` of `log`, which is advanced. A missing entry is
    /// created with `kind`; a document's entry exists from its creating
    /// move.
    fn next_seq(&mut self, log: &[u8; 32], kind: LogKind) -> Result<u32> {
        let mut entry = match self.docs.get(log)? {
            Some(g) => LogEntry::decode(g.value())?,
            None => LogEntry {
                kind,
                ops: 0,
                name: String::new(),
            },
        };
        let seq = entry.ops;
        entry.ops = seq.checked_add(1).context("a log reached 2^32 ops")?;
        self.docs.insert(log, entry.encode().as_slice())?;
        Ok(seq)
    }
}

/// Maps a kernel validity error to its stage-11 rejection, as the reference
/// ledger does (`kernel_rejection`). The earlier stages exclude the other
/// errors; a `CapacityExceeded` hold is outside the prototype.
fn kernel_rejection(e: ReplayError) -> Result<Rejection> {
    match e {
        ReplayError::OutOfRange { .. } => Ok(Rejection::OutOfRange),
        ReplayError::EmptyUndo(_) => Ok(Rejection::EmptyUndo),
        ReplayError::UnknownNode { .. } => Ok(Rejection::UnknownNode),
        ReplayError::InvalidRevert(_) => {
            debug_assert!(false, "stage 9 and the kernel disagree on a Revert");
            Ok(Rejection::InvalidRevert)
        }
        ReplayError::CapacityExceeded(_) => {
            bail!("unsupported by the prototype: a capacity hold (stage 12)")
        }
        other => bail!("a kernel error the earlier stages exclude: {other}"),
    }
}

/// Fails loudly on an op the prototype does not judge (module docs).
fn check_supported(op: &Op) -> Result<()> {
    let supported = match (&op.target, &op.payload) {
        (_, Payload::Anchor(_)) => false,
        (Target::Repository, _) => true,
        (_, _) if op.branch != BranchId::MAIN => false,
        (Target::Tree, Payload::Move(m)) => {
            matches!(m.child, NodeRef::New(_)) && m.new_parent == NodeId::ROOT
        }
        (Target::Tree, _) => false,
        (Target::Doc(_), _) => true,
    };
    if supported {
        Ok(())
    } else {
        bail!(
            "unsupported by the prototype: {:?} on {:?}",
            op.payload,
            op.target
        )
    }
}

/// `vis(p, b)` (§B.3) for a parent's header.
fn visible(h: &Header, branch: BranchId) -> bool {
    h.branch == BranchId::MAIN || h.branch == branch
}

/// The store-backed validator (module docs).
pub struct Validator<M> {
    db: Arc<Database>,
    repo: RepoId,
    root_key: SignerKey,
    authority: Authority,
    tree: MoveTree,
    tree_frontier: BTreeSet<OpId>,
    repo_frontier: BTreeSet<OpId>,
    residents: HashMap<DocId, Resident>,
    parked: HashMap<OpId, ParkedOp<M>>,
    /// **Invariant:** for every parked op `o` and every dependency `x` of
    /// `o` that is not admitted, `waiting[x]` lists `o`. Entries of
    /// resolved ops are removed when they are woken.
    waiting: HashMap<OpId, Vec<OpId>>,
    arrivals: u64,
    counts: Counts,
    /// Documents whose applies report their visible changes (B6.7, D41):
    /// the hot documents, which have a viewer text.
    reporting: HashSet<DocId>,
    /// Their reported changes since the last [`Validator::take_reported`],
    /// per document, in apply order.
    reported: HashMap<DocId, Vec<VisibleChange>>,
    /// One apply's changes.
    scratch: Vec<VisibleChange>,
}

impl<M: Clone> Validator<M> {
    /// A validator for a new, empty database created by [`super::store::create`],
    /// for the repository of `descriptor`.
    pub fn create(db: Arc<Database>, descriptor: &Descriptor) -> Result<Self> {
        let txn = db.begin_write()?;
        {
            let mut meta = txn.open_table(META)?;
            let mut d = Vec::with_capacity(48);
            d.extend_from_slice(&descriptor.root_key.0);
            d.extend_from_slice(&descriptor.nonce);
            meta.insert("descriptor", d.as_slice())?;
        }
        txn.commit()?;
        Self::open(db)
    }

    /// Opens a database written by a validator: reads the descriptor and the
    /// authority index (governance bodies from their frames), and replays
    /// the tree and repository logs. Document replicas are loaded on demand.
    pub fn open(db: Arc<Database>) -> Result<Self> {
        let txn = db.begin_read()?;
        let meta = txn.open_table(META)?;
        let d = meta
            .get("descriptor")?
            .context("no descriptor in meta")?
            .value()
            .to_vec();
        if d.len() != 48 {
            bail!("bad descriptor length");
        }
        let root_key = SignerKey(d[..32].try_into()?);
        let nonce: [u8; 16] = d[32..].try_into()?;
        let repo = deve_ledger::repo_id(&root_key, &nonce);
        let ops = txn.open_table(OPS)?;
        let doc_ops = txn.open_table(DOC_OPS)?;
        let authority = match meta.get("authority")? {
            None => Authority::default(),
            Some(g) => Authority::decode(g.value(), |id| {
                let h = Header::decode(ops.get(&id.0)?.context("governance header")?.value())?;
                let frame = doc_ops
                    .get(&doc_key(&h.log, h.seq))?
                    .context("governance frame")?;
                match decode_stored(frame.value())?.1.payload {
                    Payload::Grant(g) => Ok(GovBody::Grant(g)),
                    Payload::Revocation(r) => Ok(GovBody::Revocation(r.grant)),
                    _ => bail!("a governance index names a non-governance op"),
                }
            })?,
        };
        let mut tree = MoveTree::default();
        let mut tree_frontier = BTreeSet::new();
        let range = doc_key(&TREE_LOG, 0)..=doc_key(&TREE_LOG, u32::MAX);
        for e in doc_ops.range(&range.start()..=&range.end())? {
            let (id, op) = decode_stored(e?.1.value())?;
            let Payload::Move(m) = op.payload else {
                bail!("a non-move op in the tree log");
            };
            tree.apply(&TreeEvent {
                id,
                author: op.author,
                intent: op.intent,
                parents: op.parents.clone(),
                op: TreeOp::Move(m),
            })
            .map_err(|e| anyhow!("tree replay: {e}"))?;
            for p in op.parents.iter() {
                tree_frontier.remove(p);
            }
            tree_frontier.insert(id);
        }
        let mut repo_frontier = BTreeSet::new();
        for e in doc_ops.range(&doc_key(&REPO_LOG, 0)..=&doc_key(&REPO_LOG, u32::MAX))? {
            let (id, op) = decode_stored(e?.1.value())?;
            for p in op.parents.iter() {
                repo_frontier.remove(p);
            }
            repo_frontier.insert(id);
        }
        drop((meta, ops, doc_ops));
        drop(txn);
        Ok(Self {
            db,
            repo,
            root_key,
            authority,
            tree,
            tree_frontier,
            repo_frontier,
            residents: HashMap::new(),
            parked: HashMap::new(),
            waiting: HashMap::new(),
            arrivals: 0,
            counts: Counts::default(),
            reporting: HashSet::new(),
            reported: HashMap::new(),
            scratch: Vec::new(),
        })
    }

    /// Makes the applies to `docs` report their visible changes
    /// (`EgWalkerText::apply_reporting`); other documents keep plain
    /// `apply`.
    pub fn report_changes(&mut self, docs: impl IntoIterator<Item = DocId>) {
        self.reporting.extend(docs);
    }

    /// The changes reported for `doc` since the last call, in apply order
    /// (empty if none).
    pub fn take_reported(&mut self, doc: &DocId) -> Vec<VisibleChange> {
        self.reported
            .get_mut(doc)
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// The pinned `RepoId`.
    pub fn repo(&self) -> RepoId {
        self.repo
    }

    /// The repository's root key.
    pub fn root_key(&self) -> SignerKey {
        self.root_key
    }

    /// The database.
    pub fn db(&self) -> &Arc<Database> {
        &self.db
    }

    /// The counters so far.
    pub fn counts(&self) -> &Counts {
        &self.counts
    }

    /// The authority index.
    pub fn authority(&self) -> &Authority {
        &self.authority
    }

    /// The tree replica: every admitted node of the repository.
    pub fn tree(&self) -> &MoveTree {
        &self.tree
    }

    /// The frontier of the admitted tree ops.
    pub fn tree_frontier(&self) -> &BTreeSet<OpId> {
        &self.tree_frontier
    }

    /// The frontier of the admitted repository ops.
    pub fn repo_frontier(&self) -> &BTreeSet<OpId> {
        &self.repo_frontier
    }

    /// Ops waiting in the parked pool.
    pub fn parked_len(&self) -> usize {
        self.parked.len()
    }

    /// The resident replica of `doc`, if loaded.
    pub fn resident(&self, doc: &DocId) -> Option<&Resident> {
        self.residents.get(doc)
    }

    /// Documents with a resident replica.
    pub fn residents(&self) -> impl Iterator<Item = &DocId> {
        self.residents.keys()
    }

    /// Loads `doc` from the committed log as a resident replica (if it is
    /// not resident already) and returns it.
    pub fn load_resident(&mut self, doc: DocId) -> Result<&Resident> {
        if !self.residents.contains_key(&doc) {
            let txn = self.db.begin_read()?;
            let l = load_doc(&txn.open_table(DOC_OPS)?, doc)?;
            self.residents.insert(
                doc,
                Resident {
                    text: l.text,
                    frontier: l.frontier,
                    ops: l.ops,
                },
            );
        }
        Ok(&self.residents[&doc])
    }

    /// Drops the resident replica of `doc` and returns it.
    pub fn evict(&mut self, doc: &DocId) -> Option<Resident> {
        self.residents.remove(doc)
    }

    /// The state of `id`: recorded in `ops`, parked in memory, or `None` if
    /// never stored. Reads the committed state.
    pub fn state(&self, id: &OpId) -> Result<Option<State>> {
        if self.parked.contains_key(id) {
            return Ok(Some(State::Parked));
        }
        let txn = self.db.begin_read()?;
        let ops = txn.open_table(OPS)?;
        let h = ops
            .get(&id.0)?
            .map(|g| Header::decode(g.value()))
            .transpose()?;
        Ok(h.map(|h| match h.state {
            Stored::Admitted => State::Admitted,
            Stored::Rejected(r) => State::Rejected(r),
        }))
    }

    /// One write transaction: takes ops from `next` until it returns
    /// `None`, judges each through stages 5 and 7–12 and settles the parked
    /// pool, writes the indices, and commits with `Durability::Immediate`.
    /// Every op's [`Decision`]s are appended to `out` in the order they
    /// happen (a woken op's after the op that woke it).
    ///
    /// **Postcondition on `Ok`:** the transaction committed; the parked pool
    /// is quiescent (no parked op has all its dependencies admitted, and none
    /// has a rejected one).
    ///
    /// # Errors
    ///
    /// redb errors, a commit failure, and unsupported input (module docs).
    /// After an error the in-memory state may be ahead of the disk: the
    /// caller must stop.
    pub fn batch(
        &mut self,
        mut next: impl FnMut() -> Option<Verified<M>>,
        out: &mut Vec<Decision<M>>,
    ) -> Result<BatchStats> {
        let t0 = Instant::now();
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::Immediate)
            .map_err(|e| anyhow!("{e}"))?;
        let mut stats = BatchStats::default();
        let mut touched = BTreeSet::new();
        {
            let mut tx = Tx {
                ops: txn.open_table(OPS)?,
                doc_ops: txn.open_table(DOC_OPS)?,
                docs: txn.open_table(DOCS)?,
            };
            while let Some(v) = next() {
                stats.ops += 1;
                stats.bytes += v.frame.len();
                self.ingest(&mut tx, v, out, &mut touched)?;
            }
            if self.authority.take_dirty() {
                let mut meta = txn.open_table(META)?;
                meta.insert("authority", self.authority.encode().as_slice())?;
            }
        }
        stats.apply_ns = t0.elapsed().as_nanos() as u64;
        let t1 = Instant::now();
        txn.commit()
            .context("commit failed: the replicas are ahead of the disk")?;
        stats.commit_ns = t1.elapsed().as_nanos() as u64;
        stats.touched = touched.into_iter().collect();
        Ok(stats)
    }

    /// Stage 5, then stages 7–12 and the fixpoint, for one verified copy.
    fn ingest(
        &mut self,
        tx: &mut Tx<'_>,
        v: Verified<M>,
        out: &mut Vec<Decision<M>>,
        touched: &mut BTreeSet<DocId>,
    ) -> Result<()> {
        check_supported(&v.op)?;
        let doc = match v.op.target {
            Target::Doc(d) => Some(d),
            _ => None,
        };
        let recorded = tx.header(&v.id)?.map(|h| match h.state {
            Stored::Admitted => State::Admitted,
            Stored::Rejected(r) => State::Rejected(r),
        });
        let recorded = recorded.or(self.parked.contains_key(&v.id).then_some(State::Parked));
        if let Some(state) = recorded {
            self.counts.duplicates += 1;
            out.push(Decision {
                meta: v.meta,
                id: v.id,
                doc,
                event: Event::Duplicate(state),
            });
            return Ok(());
        }
        let id = v.id;
        match self.judge(tx, &v)? {
            Verdict::Park => {
                self.counts.parked += 1;
                out.push(Decision {
                    meta: v.meta.clone(),
                    id,
                    doc,
                    event: Event::New(State::Parked),
                });
                self.park(tx, v)?;
                return Ok(());
            }
            Verdict::Reject(r) => {
                self.record_rejected(tx, &v, r)?;
                out.push(Decision {
                    meta: v.meta,
                    id,
                    doc,
                    event: Event::New(State::Rejected(r)),
                });
            }
            Verdict::Admit { summary, level } => {
                self.record_admitted(tx, &v, summary, level)?;
                if let Some(d) = doc {
                    touched.insert(d);
                }
                out.push(Decision {
                    meta: v.meta,
                    id,
                    doc,
                    event: Event::New(State::Admitted),
                });
            }
        }
        self.settle(tx, id, out, touched)
    }

    /// Registers a parked op under each dependency that is not admitted.
    fn park(&mut self, tx: &Tx<'_>, v: Verified<M>) -> Result<()> {
        for d in v.op.parents.iter().chain(v.op.auth_deps.iter()) {
            if tx.header(d)?.is_none() {
                self.waiting.entry(*d).or_default().push(v.id);
            }
        }
        let arrival = self.arrivals;
        self.arrivals += 1;
        self.parked.insert(v.id, ParkedOp { arrival, v });
        Ok(())
    }

    /// The fixpoint after `resolved` was admitted or rejected: its waiting
    /// ops re-run from stage 7 in arrival order, and so on for each op that
    /// changes state.
    ///
    /// A re-run op that parks again keeps its registrations: its missing
    /// dependencies are a subset of the old ones (a dependency that was
    /// admitted stays admitted, and one that is rejected rejects the op), and
    /// their entries are removed only when they resolve.
    fn settle(
        &mut self,
        tx: &mut Tx<'_>,
        resolved: OpId,
        out: &mut Vec<Decision<M>>,
        touched: &mut BTreeSet<DocId>,
    ) -> Result<()> {
        let mut work: BTreeSet<(u64, OpId)> = BTreeSet::new();
        let wake = |this: &mut Self, x: &OpId, work: &mut BTreeSet<(u64, OpId)>| {
            for o in this.waiting.remove(x).unwrap_or_default() {
                if let Some(p) = this.parked.get(&o) {
                    work.insert((p.arrival, o));
                }
            }
        };
        wake(self, &resolved, &mut work);
        while let Some((_, o)) = work.pop_first() {
            let Some(p) = self.parked.remove(&o) else {
                continue;
            };
            self.counts.woken += 1;
            let doc = match p.v.op.target {
                Target::Doc(d) => Some(d),
                _ => None,
            };
            match self.judge(tx, &p.v)? {
                Verdict::Park => {
                    self.parked.insert(o, p);
                }
                Verdict::Reject(r) => {
                    self.record_rejected(tx, &p.v, r)?;
                    out.push(Decision {
                        meta: p.v.meta,
                        id: o,
                        doc,
                        event: Event::Woken(State::Rejected(r)),
                    });
                    wake(self, &o, &mut work);
                }
                Verdict::Admit { summary, level } => {
                    self.record_admitted(tx, &p.v, summary, level)?;
                    if let Some(d) = doc {
                        touched.insert(d);
                    }
                    out.push(Decision {
                        meta: p.v.meta,
                        id: o,
                        doc,
                        event: Event::Woken(State::Admitted),
                    });
                    wake(self, &o, &mut work);
                }
            }
        }
        Ok(())
    }

    /// Stages 7–11 for `v`, in the reference ledger's order. On `Admit` the
    /// op has been applied to its kernel replica (stage 11); every other
    /// verdict changes nothing.
    fn judge(&mut self, tx: &mut Tx<'_>, v: &Verified<M>) -> Result<Verdict> {
        let op = &v.op;
        // Stage 7: any dependency rejected; else any not admitted.
        let mut deps: Vec<(OpId, Header)> = Vec::new();
        let mut missing = false;
        for d in op.parents.iter().chain(op.auth_deps.iter()) {
            match tx.header(d)? {
                Some(h) => match h.state {
                    Stored::Rejected(_) => {
                        return Ok(Verdict::Reject(Rejection::DependsOnRejected));
                    }
                    Stored::Admitted => deps.push((*d, h)),
                },
                None => missing = true,
            }
        }
        if missing {
            return Ok(Verdict::Park);
        }
        // Stage 8: each direct dependency's rules version is at most the op's.
        if deps.iter().any(|(_, h)| h.rules > op.rules) {
            return Ok(Verdict::Reject(Rejection::RulesVersionRegression));
        }
        // S(o), from the dependencies' summaries (authority module docs).
        let mut summary = Authority::EMPTY;
        for (d, h) in &deps {
            let t = self
                .authority
                .contribution(h.summary, self.authority.gov_index(d));
            summary = self.authority.union(summary, t);
        }
        // Stage 9, rule 1: every parent is in the op's own DAG.
        let parents = &deps[..op.parents.len()];
        if parents.iter().any(|(_, h)| h.target != op.target) {
            return Ok(Verdict::Reject(Rejection::WrongParentDag));
        }
        // Rule 2: a text or tree op's parents are visible on its branch.
        let has_view = matches!(op.target, Target::Doc(_) | Target::Tree);
        if has_view && parents.iter().any(|(_, h)| !visible(h, op.branch)) {
            return Ok(Verdict::Reject(Rejection::BranchViolation));
        }
        // Rule 3: the document's creating move is in the ledger past.
        if let Target::Doc(d) = op.target
            && !self.doc_exists(tx, op, d, &deps)?
        {
            return Ok(Verdict::Reject(Rejection::UnknownDocument));
        }
        // Payload references.
        let mut targets: Vec<(Level, ActorId)> = Vec::new();
        match &op.payload {
            Payload::Revert { targets: ts } => match self.revert_targets(tx, op, ts)? {
                Some(t) => targets = t,
                None => return Ok(Verdict::Reject(Rejection::InvalidRevert)),
            },
            Payload::Revocation(r) => {
                let named = self.authority.gov_index(&r.grant).is_some_and(|i| {
                    matches!(self.authority.gov(i).1, GovBody::Grant(_))
                        && self.authority.contains(summary, i)
                });
                if !named {
                    return Ok(Verdict::Reject(Rejection::InvalidRevocation));
                }
            }
            _ => {}
        }
        // Stage 10.
        let level = match self.authorize(tx, op, summary, &targets)? {
            Ok(level) => level,
            Err(u) => return Ok(Verdict::Reject(Rejection::Unauthorized(u))),
        };
        // Stage 11.
        if let Some(r) = self.kernel(tx, v)? {
            return Ok(Verdict::Reject(r));
        }
        Ok(Verdict::Admit { summary, level })
    }

    /// §B.3 rule 3 for an op on `Doc(d)` whose dependencies, all admitted,
    /// are `deps` (module docs, "Past reads without a past walk").
    fn doc_exists(
        &mut self,
        tx: &Tx<'_>,
        op: &Op,
        d: DocId,
        deps: &[(OpId, Header)],
    ) -> Result<bool> {
        let creating = OpId(d.0);
        let Some(h) = tx.header(&creating)? else {
            return Ok(false);
        };
        let is_doc_move = h.state == Stored::Admitted
            && h.kind == Kind::MoveNew(NodeKind::Doc)
            && visible(&h, op.branch);
        if !is_doc_move {
            return Ok(false);
        }
        if !op.parents.is_empty() {
            return Ok(true);
        }
        let by_induction = deps
            .iter()
            .any(|(a, ah)| *a == creating || ah.target == Target::Doc(d));
        if by_induction {
            return Ok(true);
        }
        self.counts.walks_document += 1;
        self.in_ledger_past(tx, op, &creating)
    }

    /// An exact walk: whether `target` is in `ledger_past(op)`, reading the
    /// dependencies of each op from its stored frame. **Precondition:** the
    /// op passed stage 7. Cost: O(|past|) frame decodes.
    fn in_ledger_past(&mut self, tx: &Tx<'_>, op: &Op, target: &OpId) -> Result<bool> {
        self.counts.past_walks += 1;
        let mut seen = HashSet::new();
        let mut stack: Vec<OpId> = op
            .parents
            .iter()
            .chain(op.auth_deps.iter())
            .copied()
            .collect();
        while let Some(x) = stack.pop() {
            if x == *target {
                return Ok(true);
            }
            if !seen.insert(x) {
                continue;
            }
            let xop = tx.decoded(&tx.admitted(&x)?)?;
            stack.extend(xop.parents.iter().chain(xop.auth_deps.iter()).copied());
        }
        Ok(false)
    }

    /// A `Revert`'s targets (undo spec V1, the part that needs the past):
    /// each an admitted control op of the same DAG in `replay_past(op)`.
    /// Returns each target's retained level and author, or `None` for
    /// `InvalidRevert`.
    fn revert_targets(
        &mut self,
        tx: &Tx<'_>,
        op: &Op,
        targets: &[OpId],
    ) -> Result<Option<Vec<(Level, ActorId)>>> {
        let mut found = Vec::with_capacity(targets.len());
        let mut walk: Vec<(OpId, u32)> = Vec::new();
        for t in targets {
            let Some(h) = tx.header(t)? else {
                return Ok(None);
            };
            if h.state != Stored::Admitted || h.target != op.target || !h.kind.is_control() {
                return Ok(None);
            }
            if !op.parents.contains(t) {
                walk.push((*t, h.seq));
            }
            let level = h
                .kind
                .level()
                .context("an admitted control op has a level")?;
            found.push((level, tx.decoded(&h)?.author));
        }
        if !walk.is_empty() && !self.in_replay_past(tx, op, &walk)? {
            return Ok(None);
        }
        Ok(Some(found))
    }

    /// An exact walk of `op`'s own DAG: whether every op of `wanted` (with
    /// its `seq`, all in `op`'s log) is in `replay_past(op)`. An op with
    /// `seq ≤` the smallest wanted `seq` is not expanded: its ancestors have
    /// smaller `seq`s, so none of them is wanted (store module docs).
    fn in_replay_past(&mut self, tx: &Tx<'_>, op: &Op, wanted: &[(OpId, u32)]) -> Result<bool> {
        self.counts.past_walks += 1;
        self.counts.walks_revert += 1;
        let floor = wanted.iter().map(|w| w.1).min().unwrap_or(0);
        let mut remaining: HashSet<OpId> = wanted.iter().map(|w| w.0).collect();
        let mut seen = HashSet::new();
        let mut stack: Vec<OpId> = op.parents.iter().copied().collect();
        while let Some(x) = stack.pop() {
            remaining.remove(&x);
            if remaining.is_empty() {
                return Ok(true);
            }
            if !seen.insert(x) {
                continue;
            }
            let h = tx.admitted(&x)?;
            if h.seq <= floor {
                continue;
            }
            stack.extend(tx.decoded(&h)?.parents.iter().copied());
        }
        Ok(remaining.is_empty())
    }

    /// Stage 10, §B.4, for an op with summary `summary` and, for a
    /// `Revert`, its targets' levels and authors. Returns the op's control
    /// level.
    fn authorize(
        &mut self,
        tx: &Tx<'_>,
        op: &Op,
        summary: u32,
        targets: &[(Level, ActorId)],
    ) -> Result<Result<Option<Level>, Unauthorized>> {
        if matches!(op.payload, Payload::Grant(_) | Payload::Revocation(_)) {
            return Ok(if op.signer == self.root_key {
                Ok(None)
            } else {
                Err(Unauthorized::RootOnly)
            });
        }
        if op.signer == self.root_key {
            return Ok(Err(Unauthorized::RootCannotWrite));
        }
        let g = op.grant.context("stage 3: a non-root kind names a grant")?;
        // Steps 1 and 2.
        let gi = match self.authority.gov_index(&g) {
            Some(i) => {
                if !self.authority.contains(summary, i) {
                    return Ok(Err(Unauthorized::GrantNotInPast));
                }
                i
            }
            None => {
                let admitted = tx.header(&g)?.is_some_and(|h| h.state == Stored::Admitted);
                if admitted {
                    self.counts.walks_grant += 1;
                }
                return Ok(Err(if admitted && self.in_ledger_past(tx, op, &g)? {
                    Unauthorized::NotAGrant
                } else {
                    Unauthorized::GrantNotInPast
                }));
            }
        };
        let GovBody::Grant(grant) = &self.authority.gov(gi).1 else {
            return Ok(Err(Unauthorized::NotAGrant));
        };
        if let Err(u) = grant_covers(grant, op, targets) {
            return Ok(Err(u));
        }
        let level = control_level(op, targets);
        // Step 7: no revocation in the past names the grant.
        let revoked =
            self.authority.set(summary).iter().any(
                |&r| matches!(self.authority.gov(r).1, GovBody::Revocation(named) if named == g),
            );
        if revoked {
            return Ok(Err(Unauthorized::Revoked));
        }
        Ok(Ok(level))
    }

    /// Stage 11 for an op that passed stages 7–10: applies it to its kernel
    /// replica. Returns the rejection on a kernel validity error, which
    /// leaves the replica unchanged.
    fn kernel(&mut self, tx: &Tx<'_>, v: &Verified<M>) -> Result<Option<Rejection>> {
        let op = &v.op;
        match op.target {
            Target::Repository => Ok(None),
            Target::Tree => {
                let Payload::Move(m) = &op.payload else {
                    bail!("unsupported by the prototype: a tree control op");
                };
                let event = TreeEvent {
                    id: v.id,
                    author: op.author,
                    intent: op.intent,
                    parents: op.parents.clone(),
                    op: TreeOp::Move(m.clone()),
                };
                match self.tree.apply(&event) {
                    Ok(()) => Ok(None),
                    Err(e) => kernel_rejection(e).map(Some),
                }
            }
            Target::Doc(d) => {
                if !self.residents.contains_key(&d) {
                    self.counts.writer_cold_loads += 1;
                    let l = load_doc(&tx.doc_ops, d)?;
                    self.residents.insert(
                        d,
                        Resident {
                            text: l.text,
                            frontier: l.frontier,
                            ops: l.ops,
                        },
                    );
                }
                let event = text_event(v.id, op).context("a text op")?;
                let r = self.residents.get_mut(&d).expect("inserted above");
                let applied = if self.reporting.contains(&d) {
                    // On `Err` the kernel reports nothing (its contract).
                    let res = r.text.apply_reporting(&event, &mut self.scratch);
                    if res.is_ok() {
                        self.reported
                            .entry(d)
                            .or_default()
                            .append(&mut self.scratch);
                    }
                    res
                } else {
                    r.text.apply(&event)
                };
                match applied {
                    Ok(()) => {
                        for p in op.parents.iter() {
                            r.frontier.remove(p);
                        }
                        r.frontier.insert(v.id);
                        r.ops += 1;
                        Ok(None)
                    }
                    Err(e) => kernel_rejection(e).map(Some),
                }
            }
        }
    }

    /// Writes an admitted op: its frame in its log, its header, a new
    /// node's `docs` entry, and a governance op's index entry.
    fn record_admitted(
        &mut self,
        tx: &mut Tx<'_>,
        v: &Verified<M>,
        summary: u32,
        level: Option<Level>,
    ) -> Result<()> {
        let op = &v.op;
        let (log, kind) = match op.target {
            Target::Doc(d) => (d.0, LogKind::Doc),
            Target::Tree => (TREE_LOG, LogKind::Tree),
            Target::Repository => (REPO_LOG, LogKind::Repository),
        };
        let seq = tx.next_seq(&log, kind)?;
        tx.doc_ops.insert(&doc_key(&log, seq), v.frame.as_slice())?;
        let header = Header {
            state: Stored::Admitted,
            rules: op.rules,
            kind: Kind::of(&op.payload, level),
            target: op.target,
            branch: op.branch,
            summary,
            log,
            seq,
        };
        tx.ops.insert(&v.id.0, &header.encode())?;
        match &op.payload {
            Payload::Move(m) => {
                if let NodeRef::New(k) = m.child {
                    let entry = LogEntry {
                        kind: match k {
                            NodeKind::Doc => LogKind::Doc,
                            NodeKind::Dir => LogKind::Dir,
                        },
                        ops: 0,
                        name: m.name.clone(),
                    };
                    tx.docs.insert(&v.id.0, entry.encode().as_slice())?;
                }
                for p in op.parents.iter() {
                    self.tree_frontier.remove(p);
                }
                self.tree_frontier.insert(v.id);
            }
            Payload::Grant(g) => {
                self.authority
                    .admit(v.id, GovBody::Grant(g.clone()), summary);
            }
            Payload::Revocation(r) => {
                self.authority
                    .admit(v.id, GovBody::Revocation(r.grant), summary);
            }
            _ => {}
        }
        if op.target == Target::Repository {
            for p in op.parents.iter() {
                self.repo_frontier.remove(p);
            }
            self.repo_frontier.insert(v.id);
        }
        self.counts.admitted += 1;
        Ok(())
    }

    /// Writes a rejected op: its frame in the rejected log and its header.
    fn record_rejected(&mut self, tx: &mut Tx<'_>, v: &Verified<M>, r: Rejection) -> Result<()> {
        let seq = tx.next_seq(&REJECTED_LOG, LogKind::Rejected)?;
        tx.doc_ops
            .insert(&doc_key(&REJECTED_LOG, seq), v.frame.as_slice())?;
        let header = Header {
            state: Stored::Rejected(r),
            rules: v.op.rules,
            kind: Kind::of(&v.op.payload, None),
            target: v.op.target,
            branch: v.op.branch,
            summary: NO_SUMMARY,
            log: REJECTED_LOG,
            seq,
        };
        tx.ops.insert(&v.id.0, &header.encode())?;
        *self
            .counts
            .rejected
            .entry(r.name().to_string())
            .or_default() += 1;
        Ok(())
    }
}

/// §B.4 steps 3–6 for `op` under `grant`.
fn grant_covers(grant: &Grant, op: &Op, targets: &[(Level, ActorId)]) -> Result<(), Unauthorized> {
    if grant.grantee != op.signer {
        return Err(Unauthorized::SignerMismatch);
    }
    if !grant.authors.iter().any(|a| a.actor == op.author) {
        return Err(Unauthorized::AuthorNotGranted);
    }
    let covered = if op.branch == BranchId::MAIN {
        grant.main
    } else {
        match &grant.proposals {
            ProposalScope::None => false,
            ProposalScope::Any => true,
            ProposalScope::List(l) => l.contains(&op.branch),
        }
    };
    if !covered {
        return Err(Unauthorized::BranchNotGranted);
    }
    let required = match &op.payload {
        Payload::Insert { .. } | Payload::Delete { .. } => Caps::TEXT,
        Payload::Move(_) => Caps::TREE,
        Payload::Anchor(_) => Caps::ANCHOR,
        Payload::Undo { .. } | Payload::Revert { .. } => control_level(op, targets)
            .expect("a control op has a level")
            .cap(),
        Payload::Grant(_) | Payload::Revocation(_) => unreachable!("root-signed kinds"),
    };
    if !grant.caps.contains(required) {
        return Err(Unauthorized::CapabilityNotGranted);
    }
    Ok(())
}

/// The level of a control op (undo spec V3): an `Undo` is `UndoOwn` if it
/// targets its own author, else `UndoAny`; a `Revert` takes the highest
/// `edge(author, t)` over its targets, `level(t)` if `t` has the same author
/// and `UndoAny` otherwise. `None` for other kinds.
fn control_level(op: &Op, targets: &[(Level, ActorId)]) -> Option<Level> {
    match &op.payload {
        Payload::Undo { target } if target.author == op.author => Some(Level::UndoOwn),
        Payload::Undo { .. } => Some(Level::UndoAny),
        Payload::Revert { .. } => targets
            .iter()
            .map(|&(l, a)| if a == op.author { l } else { Level::UndoAny })
            .max(),
        _ => None,
    }
}
