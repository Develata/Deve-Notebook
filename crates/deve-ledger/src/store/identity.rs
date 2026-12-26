//! Identity reads at one committed redb snapshot (P4b, S2 §6.2).

use super::command_cut::admitted_op;
use super::disk::{Key, ReadRows, Rows, Tab, Value};
use super::lifecycle::Versions;
use super::probes::{decode_kept, dependencies};
use super::{CommandReads, Result, Store, StoreError, bytes};
use crate::{State, rules::OpKind};
use deve_model::{ActorId, ActorKind, Frontier, Grant, Op, OpId, Payload, SignerKey};
use redb::{ReadableDatabase, ReadableTable};
use std::collections::{BTreeSet, HashSet};
use std::ops::ControlFlow;

/// Version of the ledger at which to enumerate identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Cut {
    /// All admitted operations as of the read transaction.
    Tip,
    /// The named admitted operations and their ledger past.
    Frontier(Frontier),
}

/// Limit the returned grant bodies. Heads always cover the entire cut.
#[derive(Clone, Copy)]
pub enum Grants {
    /// Only compute governance heads.
    None,
    /// All grants to a key.
    Key(SignerKey),
    /// An individual grant, if admitted at this cut.
    One(OpId),
}

/// A grant and the IDs of the revocations admitted at the same cut.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrantAtCut {
    /// Operation ID.
    pub id: OpId,
    /// Decoded grant fields.
    pub grant: Grant,
    /// Sorted revocations, including concurrent revocations.
    pub revocations: Vec<OpId>,
}

/// Identity facts from a single transaction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IdentityCut {
    /// Maximal root-signed operations under both dependency edges.
    pub heads: Frontier,
    /// Selected grants, in ID order.
    pub grants: Vec<GrantAtCut>,
    /// Logical frame reads for finding the closure and heads, excluding grant details.
    pub head_frame_reads: u64,
    /// Candidate index rows read for heads (zero at an explicit frontier).
    pub head_index_rows: u64,
}

/// The local key's author information from live grants at tip.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthorRead {
    /// At least one unrevoked grant exists, including when several authors exist.
    pub has_grant: bool,
    /// The default author: the one actor that the unrevoked grants name as
    /// anything but an external editor, when there is exactly one.
    pub author: Option<ActorId>,
}

/// Accumulates one key's admitted grants at one version, in any order. This is
/// the one place that leaves out an author entry of kind external editor
/// (D121). Each entry is judged by itself: an actor counts if any unrevoked
/// grant names it as something else.
#[derive(Clone, Debug, Default)]
pub struct AuthorGrants {
    has_grant: bool,
    author: Option<ActorId>,
    ambiguous: bool,
}

impl AuthorGrants {
    /// Supply the resolved revocation status and the grant's author entries.
    /// Stop once two distinct live actors make the answer final.
    pub fn add(
        &mut self,
        revoked: bool,
        authors: impl IntoIterator<Item = (ActorId, ActorKind)>,
    ) -> ControlFlow<()> {
        if self.ambiguous {
            return ControlFlow::Break(());
        }
        if !revoked {
            self.has_grant = true;
            for (actor, kind) in authors {
                if kind == ActorKind::ExternalEditor {
                    continue;
                }
                if *self.author.get_or_insert(actor) != actor {
                    self.author = None;
                    self.ambiguous = true;
                    return ControlFlow::Break(());
                }
            }
        }
        ControlFlow::Continue(())
    }

    /// Read the answer for the grants supplied so far.
    pub fn read(&self) -> AuthorRead {
        AuthorRead {
            has_grant: self.has_grant,
            author: self.author,
        }
    }
}

impl AuthorRead {
    /// Bind the host key, including a proof by that same key. A held
    /// agent key requires the stricter check in [Store::agent_author].
    pub fn session_author(self, host: SignerKey, session: SignerKey) -> Option<ActorId> {
        if session == host { self.author } else { None }
    }
}

/// An invalid requested version is distinct from a storage failure.
#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    /// A supplied frontier member was absent or not admitted.
    #[error("UnknownBase")]
    UnknownBase(OpId),
    /// The store failed the read.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl Store {
    /// Whether any operation has been admitted, regardless of pending frames
    /// and request records.
    pub fn initialized(&self) -> Result<bool> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            initialized(&Tab::DagLog.open(&txn)?)
        })
    }

    fn run_identity_read<T>(
        &self,
        run: impl FnOnce() -> std::result::Result<T, IdentityError>,
    ) -> std::result::Result<T, IdentityError> {
        self.active()?;
        let result = match run() {
            Err(IdentityError::Store(error)) => Err(error),
            other => Ok(other),
        };
        self.stopped.read_result(result)?
    }

    /// Inspect only the first primary row of each relevant table. All four
    /// B5 states have an ops record, and terminal records and claims use requests.
    pub fn identity_empty(&self) -> Result<bool> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            for table in [Tab::Ops, Tab::Pending, Tab::Requests] {
                if table.open(&txn)?.first()?.is_some() {
                    return Ok(false);
                }
            }
            Ok(true)
        })
    }

    /// Materialize all admitted members of C(F). Reading just the heads at
    /// tip can use the two governance indexes without materializing this set.
    pub fn identity_closure(
        &self,
        cut: &Cut,
    ) -> std::result::Result<BTreeSet<OpId>, IdentityError> {
        self.run_identity_read(|| {
            let txn = self.db.begin_read().map_err(StoreError::from)?;
            let rows = ReadRows::read(&txn)?;
            match cut {
                Cut::Frontier(frontier) => Ok(Reader {
                    store: self,
                    rows: &rows,
                }
                .walk(frontier, |_, _| {})?
                .into_iter()
                .collect()),
                Cut::Tip => {
                    let mut ids = BTreeSet::new();
                    for row in rows[Tab::Ops].iter().map_err(StoreError::from)? {
                        let (key, value) = row.map_err(StoreError::from)?;
                        if super::disk::OpRecord::decode(value.value())?.state == State::Admitted {
                            ids.insert(OpId(bytes::fixed(key.value())?));
                        }
                    }
                    Ok(ids)
                }
            }
        })
    }

    /// Read a cut, governance heads and selected grants without holding a
    /// transaction across an unlock, signature or callback.
    pub fn identity_cut(
        &self,
        cut: &Cut,
        selection: Grants,
    ) -> std::result::Result<IdentityCut, IdentityError> {
        self.run_identity_read(|| {
            let txn = self.db.begin_read().map_err(StoreError::from)?;
            let rows = ReadRows::read(&txn)?;
            let reader = Reader {
                store: self,
                rows: &rows,
            };
            let mut reads = 0;
            let mut index_rows = 0;
            let mut candidates = HashSet::new();
            let mut below = Vec::new();
            let closure = match cut {
                Cut::Tip => {
                    for table in [Tab::Grants, Tab::Revocations] {
                        for row in rows[table].iter().map_err(StoreError::from)? {
                            let (key, _) = row.map_err(StoreError::from)?;
                            let id = indexed_id(key.value())?;
                            let op = reader.admitted(id)?;
                            reads += 1;
                            index_rows += 1;
                            candidates.insert(id);
                            below.extend(dependencies(&op).copied());
                        }
                    }
                    None
                }
                Cut::Frontier(frontier) => Some(reader.walk(frontier, |id, op| {
                    reads += 1;
                    if matches!(op.payload, Payload::Grant(_) | Payload::Revocation(_)) {
                        candidates.insert(id);
                        below.extend(dependencies(op).copied());
                    }
                })?),
            };
            let mut covered = HashSet::new();
            while let Some(id) = below.pop() {
                if !covered.insert(id) {
                    continue;
                }
                candidates.remove(&id);
                let op = reader.admitted(id)?;
                reads += 1;
                below.extend(dependencies(&op).copied());
            }
            let grants = reader.grants(selection, closure.as_ref())?;
            Ok(IdentityCut {
                heads: candidates.into_iter().collect(),
                grants,
                head_frame_reads: reads,
                head_index_rows: index_rows,
            })
        })
    }

    /// Derive the default host author without filtering by lease, scope or caps.
    pub fn identity_author(&self, key: SignerKey) -> Result<AuthorRead> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = ReadRows::read(&txn)?;
            TipGrants::new(&rows, &self.versions, &mut CommandReads::default()).author(key)
        })
    }

    /// The default author, if only ever named as an agent. The caller
    /// separately checks possession of this key by the host and the client.
    pub fn agent_author(&self, key: SignerKey) -> Result<Option<ActorId>> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = ReadRows::read(&txn)?;
            TipGrants::new(&rows, &self.versions, &mut CommandReads::default()).agent(key)
        })
    }
}

/// The same queries at a binding's snapshot and inside the writer's
/// transaction. Keep only one decoded grant and the default-author fold.
pub(super) struct TipGrants<'a, T> {
    rows: &'a Rows<T>,
    versions: &'a Versions,
    reads: &'a mut CommandReads,
}

impl<'a, T: ReadableTable<Key, Value>> TipGrants<'a, T> {
    pub(super) fn new(
        rows: &'a Rows<T>,
        versions: &'a Versions,
        reads: &'a mut CommandReads,
    ) -> Self {
        Self {
            rows,
            versions,
            reads,
        }
    }

    fn grant(&mut self, index: &[u8], id: OpId) -> Result<Grant> {
        self.reads.grant_candidates += 1;
        self.reads.bodies += 1;
        let Some(Op {
            payload: Payload::Grant(grant),
            ..
        }) = admitted_op(self.rows, self.versions, id)?
        else {
            return Err(StoreError::StoreCorrupt("identity grant"));
        };
        if !index.starts_with(&grant.grantee.0) {
            return Err(StoreError::StoreCorrupt("identity grant grantee"));
        }
        Ok(grant)
    }

    fn author(&mut self, key: SignerKey) -> Result<AuthorRead> {
        self.reads.grants += 1;
        let mut grants = AuthorGrants::default();
        for row in self.rows[Tab::Grants].range(key.0.as_slice()..)? {
            let (grant_key, _) = row?;
            if !grant_key.value().starts_with(&key.0) {
                break;
            }
            let id = indexed_id(grant_key.value())?;
            self.reads.revocations += 1;
            if self.rows[Tab::Revocations]
                .range(id.0.as_slice()..)?
                .next()
                .transpose()?
                .is_some_and(|(revocation, _)| revocation.value().starts_with(&id.0))
            {
                continue;
            }
            let grant = self.grant(grant_key.value(), id)?;
            if grants
                .add(false, grant.authors.into_iter().map(|a| (a.actor, a.kind)))
                .is_break()
            {
                break;
            }
        }
        Ok(grants.read())
    }

    pub(super) fn agent(&mut self, key: SignerKey) -> Result<Option<ActorId>> {
        let Some(who) = self.author(key)?.author else {
            return Ok(None);
        };
        // D150. No restriction to this key or to live grants in this pass.
        self.reads.grants += 1;
        for row in self.rows[Tab::Grants].iter()? {
            let (index, _) = row?;
            let grant = self.grant(index.value(), indexed_id(index.value())?)?;
            if grant
                .authors
                .iter()
                .any(|a| a.actor == who && a.kind != ActorKind::Agent)
            {
                return Ok(None);
            }
        }
        Ok(Some(who))
    }
}

fn indexed_id(key: &[u8]) -> Result<OpId> {
    let (_, tail) = key
        .split_first_chunk::<32>()
        .ok_or(StoreError::StoreCorrupt("identity index key"))?;
    Ok(OpId(bytes::fixed(tail)?))
}

struct Reader<'a> {
    store: &'a Store,
    rows: &'a ReadRows,
}

impl Reader<'_> {
    fn walk(
        &self,
        frontier: &Frontier,
        mut visit: impl FnMut(OpId, &Op),
    ) -> std::result::Result<HashSet<OpId>, IdentityError> {
        for id in frontier.iter() {
            if !self
                .rows
                .record(id)?
                .is_some_and(|r| r.state == State::Admitted)
            {
                return Err(IdentityError::UnknownBase(*id));
            }
        }
        let mut seen = HashSet::new();
        let mut todo: Vec<_> = frontier.iter().copied().collect();
        while let Some(id) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            let op = self.admitted(id)?;
            todo.extend(dependencies(&op).copied());
            visit(id, &op);
        }
        Ok(seen)
    }
    fn admitted(&self, id: OpId) -> Result<Op> {
        let record = self
            .rows
            .record(&id)?
            .filter(|r| r.state == State::Admitted)
            .ok_or(StoreError::StoreCorrupt("identity dependency"))?;
        let frame = self.rows.frame(&id, &record)?;
        let decoded = decode_kept(&self.store.versions, frame.value())?;
        if decoded.id != id {
            return Err(StoreError::StoreCorrupt("identity frame ID"));
        }
        Ok(decoded.op)
    }

    fn prefix(
        &self,
        table: Tab,
        prefix: &[u8; 32],
        closure: Option<&HashSet<OpId>>,
    ) -> Result<Vec<OpId>> {
        let mut ids = Vec::new();
        for row in self.rows[table].range(prefix.as_slice()..)? {
            let (key, _) = row?;
            if !key.value().starts_with(prefix) {
                break;
            }
            let id = indexed_id(key.value())?;
            if closure.is_none_or(|set| set.contains(&id)) {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    fn grants(
        &self,
        selection: Grants,
        closure: Option<&HashSet<OpId>>,
    ) -> Result<Vec<GrantAtCut>> {
        let ids = match selection {
            Grants::None => return Ok(Vec::new()),
            Grants::Key(key) => self.prefix(Tab::Grants, &key.0, closure)?,
            Grants::One(id) => {
                if closure.is_some_and(|set| !set.contains(&id))
                    || !self.rows.record(&id)?.is_some_and(|r| {
                        r.state == State::Admitted && r.header.kind == OpKind::Grant
                    })
                {
                    return Ok(Vec::new());
                }
                vec![id]
            }
        };
        ids.into_iter()
            .map(|id| {
                let Payload::Grant(grant) = self.admitted(id)?.payload else {
                    return Err(StoreError::StoreCorrupt("identity grant"));
                };
                Ok(GrantAtCut {
                    id,
                    grant,
                    revocations: self.prefix(Tab::Revocations, &id.0, closure)?,
                })
            })
            .collect()
    }
}

pub(super) fn initialized(log: &impl ReadableTable<Key, Value>) -> Result<bool> {
    Ok(log.first()?.is_some())
}
