//! The admitted facts a caller can inspect during command preparation.

use super::disk::{self, Key, Rows, Tab, Value, WriteRows};
use super::identity::GrantAtCut;
use super::lifecycle::Versions;
use super::probes::decode_kept;
use super::reach::{Index, Query};
use super::{
    ReplayError, Result, StoreError, TextView, TreeView, ViewReplayWork, bytes, view_replica,
};
use crate::{Level, State, rules::OpKind};
use deve_model::{
    ActorId, BranchId, DocId, Frontier, IntentId, NodeKind, Op, OpId, Payload, SignerKey, Target,
};
use redb::ReadableTable;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

/// Public payload discriminant of an admitted operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedKind {
    /// Text insert.
    Insert,
    /// Text delete.
    Delete,
    /// Tree move or creation.
    Move,
    /// Undo control.
    Undo,
    /// Revert control.
    Revert,
    /// Anchor.
    Anchor,
    /// Grant.
    Grant,
    /// Revocation.
    Revocation,
}

impl From<OpKind> for AdmittedKind {
    fn from(kind: OpKind) -> Self {
        match kind {
            OpKind::Insert => Self::Insert,
            OpKind::Delete => Self::Delete,
            OpKind::Move => Self::Move,
            OpKind::Undo => Self::Undo,
            OpKind::Revert => Self::Revert,
            OpKind::Anchor => Self::Anchor,
            OpKind::Grant => Self::Grant,
            OpKind::Revocation => Self::Revocation,
        }
    }
}

/// Header read without loading an operation's frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdmittedHeader {
    /// Rules version.
    pub rules: u16,
    /// Operation's DAG.
    pub target: Target,
    /// Operation's own branch.
    pub branch: BranchId,
    /// Payload discriminator.
    pub kind: AdmittedKind,
    /// Kind of node created by this operation, if any.
    pub creates: Option<NodeKind>,
}

macro_rules! reads {
    ($(#[$doc:meta] $name:ident),+ $(,)?) => {
        /// Logical command preparation counters since this writer opened.
        #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
        pub struct CommandReads {
            $(#[$doc] pub $name: u64,)+
        }

        #[derive(Default)]
        pub(super) struct ReadCounters {
            $($name: AtomicU64,)+
        }

        impl ReadCounters {
            pub(super) fn snapshot(&self) -> CommandReads {
                CommandReads { $($name: self.$name.load(Ordering::Relaxed),)+ }
            }

            fn add(&self, reads: CommandReads) {
                $(if reads.$name != 0 {
                    self.$name.fetch_add(reads.$name, Ordering::Relaxed);
                })+
            }
        }
    };
}

reads! {
    /// Admitted header queries.
    headers,
    /// Admitted body queries.
    bodies,
    /// Inclusive L or R membership probes, including calls with non-admitted IDs.
    membership,
    /// L maxima queries.
    maxima,
    /// Ancestry index entries visited by L maxima queries.
    maxima_entries,
    /// Branch heads queries.
    heads,
    /// Intent member queries.
    intents,
    /// Control level queries.
    levels,
    /// Grant index queries.
    grants,
    /// Grant candidates fetched.
    grant_candidates,
    /// Revocation index queries.
    revocations,
    /// Alias queries.
    aliases,
    /// View materializations.
    materializations,
    /// Trial-independent previews.
    previews,
    /// Log rows read by view materialization.
    scanned,
    /// Log rows fed into view materialization.
    fed,
}

/// A read-only borrow of the writer's transaction before the trial.
pub struct CommandCut<'cut> {
    rows: &'cut WriteRows<'cut>,
    versions: &'cut Versions,
    reads: Cell<CommandReads>,
    totals: &'cut ReadCounters,
}

impl<'cut> CommandCut<'cut> {
    pub(super) fn new(
        rows: &'cut WriteRows<'cut>,
        versions: &'cut Versions,
        totals: &'cut ReadCounters,
    ) -> Self {
        Self {
            rows,
            versions,
            reads: Cell::default(),
            totals,
        }
    }

    fn count(&self, count: impl FnOnce(&mut CommandReads)) {
        let mut reads = self.reads.get();
        count(&mut reads);
        self.reads.set(reads);
    }

    /// Work performed by this cut so far.
    pub fn reads(&self) -> CommandReads {
        self.reads.get()
    }

    /// Materialize the document view at an admitted Frontier.
    pub fn text_view(
        &self,
        doc: DocId,
        frontier: &Frontier,
        branch: BranchId,
    ) -> Result<Option<TextView>> {
        self.count(|r| r.materializations += 1);
        Ok(
            view_replica::load_text(self.rows, self.versions, doc, frontier, branch)?.map(
                |(view, work)| {
                    self.count_view_work(work);
                    view
                },
            ),
        )
    }

    /// Materialize the tree view at an admitted Frontier.
    pub fn tree_view(&self, frontier: &Frontier, branch: BranchId) -> Result<Option<TreeView>> {
        self.count(|r| r.materializations += 1);
        Ok(
            view_replica::load_tree(self.rows, self.versions, frontier, branch)?.map(
                |(view, work)| {
                    self.count_view_work(work);
                    view
                },
            ),
        )
    }

    fn count_view_work(&self, work: ViewReplayWork) {
        self.count(|reads| {
            reads.membership += work.membership;
            reads.scanned += work.scanned;
            reads.fed += work.fed;
        });
    }

    /// Preview a not-yet-admitted event on a private text replica of its cut.
    pub fn preview_text(
        &self,
        view: &mut TextView,
        id: OpId,
        op: &Op,
    ) -> Result<std::result::Result<(), ReplayError>> {
        self.count(|r| r.previews += 1);
        view.preview(self.rows, id, op)
    }

    /// Preview a not-yet-admitted event on a private tree replica of its cut.
    pub fn preview_tree(
        &self,
        view: &mut TreeView,
        id: OpId,
        op: &Op,
    ) -> Result<std::result::Result<(), ReplayError>> {
        self.count(|r| r.previews += 1);
        view.preview(self.rows, id, op)
    }

    /// Read an admitted header by its exact ID.
    pub fn header(&self, id: OpId) -> Result<Option<AdmittedHeader>> {
        self.count(|r| r.headers += 1);
        admitted_header(self.rows, id)
    }

    /// Decode an admitted body. Missing and non-admitted IDs give `None`.
    pub fn op(&self, id: OpId) -> Result<Option<Op>> {
        self.count(|r| r.bodies += 1);
        admitted_op(self.rows, self.versions, id)
    }

    /// Inclusive membership under both dependency edges, or `None` if either ID is not admitted.
    pub fn covers_l(&self, head: OpId, id: OpId) -> Result<Option<bool>> {
        self.count(|r| r.membership += 1);
        checked_covers(self.rows, Index::L, head, id)
    }

    /// Inclusive membership under own-DAG parents, or `None` if either ID is not admitted.
    pub fn covers_r(&self, head: OpId, id: OpId) -> Result<Option<bool>> {
        self.count(|r| r.membership += 1);
        checked_covers(self.rows, Index::R, head, id)
    }

    fn covers(&self, index: Index, head: OpId, id: OpId) -> Result<bool> {
        self.count(|r| r.membership += 1);
        Query::new(self.rows, index).head_covers(head, id)
    }

    /// Inclusion-maximal members under L, or `None` if any member is not admitted.
    pub fn maximal_l(&self, set: &Frontier) -> Result<Option<Frontier>> {
        self.maximal_within(set, None)
    }

    /// [`Self::maximal_l`] with this many probes before the scan of the index,
    /// so that a test can compare the two rules.
    #[cfg(feature = "testkit")]
    pub fn test_maximal_within(&self, set: &Frontier, budget: u64) -> Result<Option<Frontier>> {
        self.maximal_within(set, Some(budget))
    }

    fn maximal_within(&self, set: &Frontier, budget: Option<u64>) -> Result<Option<Frontier>> {
        self.count(|r| r.maxima += 1);
        let covers = |head, id| self.covers(Index::L, head, id);
        Ok(
            maximal(self.rows, set, budget, covers)?.map(|(maximal, entries)| {
                self.count(|r| r.maxima_entries += entries);
                maximal
            }),
        )
    }

    /// Per-target visible R heads at the cut.
    pub fn heads(&self, target: Target, branch: BranchId) -> Result<Frontier> {
        self.count(|r| r.heads += 1);
        branch_heads(self.rows, target, branch, |head, id| {
            self.covers(Index::R, head, id)
        })
    }

    /// Admitted operations of this author's intent, ordered by ID.
    pub fn intents(&self, author: ActorId, intent: IntentId) -> Result<Vec<OpId>> {
        self.count(|r| r.intents += 1);
        let mut prefix = [0; 48];
        prefix[..32].copy_from_slice(&author.0);
        prefix[32..48].copy_from_slice(&intent.0);
        let mut ids: Vec<_> = self
            .rows
            .suffixes::<65>(Tab::Intents, &prefix)?
            .into_iter()
            .map(|tail| OpId(*tail.last_chunk::<32>().expect("intent key suffix")))
            .collect();
        ids.sort_unstable();
        Ok(ids)
    }

    /// Admitted control level and original author.
    pub fn control_level(&self, id: OpId) -> Result<Option<(Level, ActorId)>> {
        self.count(|r| r.levels += 1);
        self.rows.level(&id)
    }

    /// All admitted grants to a grantee, with each grant's admitted revocations.
    pub fn grants(&self, key: SignerKey) -> Result<Vec<GrantAtCut>> {
        self.count(|r| r.grants += 1);
        self.rows
            .suffixes::<32>(Tab::Grants, &key.0)?
            .into_iter()
            .map(OpId)
            .map(|id| {
                self.count(|r| r.grant_candidates += 1);
                let Some(Op {
                    payload: Payload::Grant(grant),
                    ..
                }) = self.op(id)?
                else {
                    return Err(StoreError::StoreCorrupt("command cut grant index"));
                };
                if grant.grantee != key {
                    return Err(StoreError::StoreCorrupt("command cut grant grantee"));
                }
                Ok(GrantAtCut {
                    id,
                    grant,
                    revocations: self.revocations(id)?,
                })
            })
            .collect()
    }

    /// IDs of revocations of this grant, in ID order.
    pub fn revocations(&self, grant: OpId) -> Result<Vec<OpId>> {
        self.count(|r| r.revocations += 1);
        Ok(self
            .rows
            .suffixes::<32>(Tab::Revocations, &grant.0)?
            .into_iter()
            .map(OpId)
            .collect())
    }

    /// The binding of a bare alias name in the writer's snapshot.
    pub fn alias(&self, name: &str) -> Result<Option<BranchId>> {
        self.count(|r| r.aliases += 1);
        self.rows[Tab::Aliases]
            .get(name.as_bytes())?
            .map(|value| Ok(BranchId(bytes::fixed(bytes::payload(value.value())?)?)))
            .transpose()
    }
}

impl Drop for CommandCut<'_> {
    fn drop(&mut self) {
        self.totals.add(self.reads.get());
    }
}

pub(super) fn admitted_header<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    id: OpId,
) -> Result<Option<AdmittedHeader>> {
    Ok(rows
        .record(&id)?
        .filter(|row| row.state == State::Admitted)
        .map(|r| {
            let h = r.header;
            AdmittedHeader {
                rules: h.rules,
                target: h.target,
                branch: h.branch,
                kind: h.kind.into(),
                creates: h.creates,
            }
        }))
}

pub(super) fn admitted_op<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    versions: &Versions,
    id: OpId,
) -> Result<Option<Op>> {
    let Some(record) = rows.record(&id)?.filter(|r| r.state == State::Admitted) else {
        return Ok(None);
    };
    let value = rows.frame(&id, &record)?;
    let decoded = decode_kept(versions, value.value())?;
    if decoded.id != id {
        return Err(StoreError::StoreCorrupt("admitted frame ID"));
    }
    Ok(Some(decoded.op))
}

pub(super) fn checked_covers<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    index: Index,
    head: OpId,
    id: OpId,
) -> Result<Option<bool>> {
    if !rows.is_admitted(&head)? || (id != head && !rows.is_admitted(&id)?) {
        return Ok(None);
    }
    Query::new(rows, index).head_covers(head, id).map(Some)
}

/// The maxima under L, or `None` if any member is not admitted, and the index
/// entries visited for them. `covers` is the caller's counted L query.
///
/// Each member is compared with the maxima above it by height. Where that takes
/// more probes than the members and their index entries number, one scan of the
/// entries answers instead. So neither rule's cost is passed by more than a
/// constant factor. `budget` replaces that number in a test.
pub(super) fn maximal<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    set: &Frontier,
    budget: Option<u64>,
    mut covers: impl FnMut(OpId, OpId) -> Result<bool>,
) -> Result<Option<(Frontier, u64)>> {
    for id in set.iter() {
        if !rows.is_admitted(id)? {
            return Ok(None);
        }
    }
    let mut by_height = Vec::with_capacity(set.len());
    for &id in set.iter() {
        let row = rows.required(Tab::Heights, &id.0)?;
        let height = u64::from_be_bytes(bytes::fixed(bytes::payload(row.value())?)?);
        by_height.push((height, id));
    }
    by_height.sort_unstable_by(|a, b| b.cmp(a));
    let query = Query::new(rows, Index::L);
    // The index is asked for its size only once the members' number is spent.
    let (mut left, mut sized) = (budget.unwrap_or(set.len() as u64), budget.is_some());
    let mut maximal = Vec::new();
    'candidate: for (height, candidate) in by_height {
        for &(head_height, head) in &maximal {
            if head_height == height {
                break;
            }
            if left == 0 && !sized {
                sized = true;
                left = query.entries(set)?.saturating_sub(set.len() as u64);
            }
            if left == 0 {
                return query.maxima(set).map(Some);
            }
            left -= 1;
            if covers(head, candidate)? {
                continue 'candidate;
            }
        }
        maximal.push((height, candidate));
    }
    let maximal = maximal.into_iter().map(|(_, id)| id).collect();
    Ok(Some((maximal, 0)))
}

pub(super) fn branch_heads<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    target: Target,
    branch: BranchId,
    mut covers: impl FnMut(OpId, OpId) -> Result<bool>,
) -> Result<Frontier> {
    let heads = |branch| rows.suffixes::<32>(Tab::Heads, &disk::heads_prefix(target, branch));
    let proposal = heads(branch)?;
    if branch == BranchId::MAIN {
        return Ok(proposal.into_iter().map(OpId).collect());
    }
    let mut result: BTreeSet<_> = proposal.iter().copied().map(OpId).collect();
    'main: for main in heads(BranchId::MAIN)?.into_iter().map(OpId) {
        for head in proposal.iter().copied().map(OpId) {
            if covers(head, main)? {
                continue 'main;
            }
        }
        result.insert(main);
    }
    Ok(result.into_iter().collect())
}
