//! The admitted facts a caller can inspect during command preparation.

use super::disk::{self, Key, Rows, Tab, Value, WriteRows};
use super::identity::GrantAtCut;
use super::lifecycle::Versions;
use super::probes::decode_kept;
use super::reach::{FrontierQuery, Index, Query};
use super::{
    ReplayError, Result, StoreError, TextView, TreeBefore, TreeView, ViewReplayWork, bytes,
    view_replica,
};
use crate::{Level, State, rules::OpKind};
use deve_model::{
    ActorId, BranchId, DocId, Frontier, IntentId, NodeKind, Op, OpId, Payload, SignerKey, Target,
};
use redb::ReadableTable;
use std::cell::Cell;
use std::collections::{BTreeSet, BinaryHeap, HashSet};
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

/// An L query that includes its work in the command's logical counters.
pub struct CommandFrontier<'a> {
    cut: &'a CommandCut<'a>,
    query: FrontierQuery<'a, disk::WriteTable<'a>>,
}

impl CommandFrontier<'_> {
    /// Inclusive membership or None for a non-admitted target.
    pub fn contains(&mut self, id: OpId) -> Result<Option<bool>> {
        let mut probes = 0;
        let answer = self.query.counted(id, &mut probes);
        self.cut.count(|c| c.membership += probes);
        answer
    }
}

/// A read-only borrow of the writer's transaction before the trial.
pub struct CommandCut<'cut> {
    rows: &'cut WriteRows<'cut>,
    versions: &'cut Versions,
    reads: Cell<CommandReads>,
    totals: &'cut ReadCounters,
    #[cfg(feature = "testkit")]
    observations: &'cut super::testkit::Observations,
}

impl<'cut> CommandCut<'cut> {
    pub(super) fn new(
        rows: &'cut WriteRows<'cut>,
        versions: &'cut Versions,
        totals: &'cut ReadCounters,
        #[cfg(feature = "testkit")] observations: &'cut super::testkit::Observations,
    ) -> Self {
        Self {
            rows,
            versions,
            reads: Cell::default(),
            totals,
            #[cfg(feature = "testkit")]
            observations,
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

    /// Change the fixture limit between queries.
    #[cfg(feature = "testkit")]
    pub fn test_set_frontier_budget(&self, bytes: usize) {
        self.rows.pool.set(bytes);
    }

    /// Live and peak reserved capacity in bytes, and denials.
    #[cfg(feature = "testkit")]
    pub fn test_frontier_pool(&self) -> (usize, usize, usize) {
        self.rows.pool.stats()
    }

    /// Materialize the document view at an admitted Frontier.
    pub fn text_view(
        &self,
        doc: DocId,
        frontier: &Frontier,
        branch: BranchId,
    ) -> Result<Option<TextView>> {
        self.count(|r| r.materializations += 1);
        Ok(view_replica::load_text(
            #[cfg(feature = "testkit")]
            self.observations.command_load(),
            self.rows,
            self.versions,
            doc,
            &mut FrontierQuery::new(self.rows, Index::L, frontier),
            branch,
        )?
        .map(|(view, work)| {
            self.count_view_work(work);
            view
        }))
    }

    /// Materialize the tree view at an admitted Frontier.
    pub fn tree_view(&self, frontier: &Frontier, branch: BranchId) -> Result<Option<TreeView>> {
        self.count(|r| r.materializations += 1);
        Ok(view_replica::load_tree(
            #[cfg(feature = "testkit")]
            self.observations.command_load(),
            self.rows,
            self.versions,
            &mut FrontierQuery::new(self.rows, Index::L, frontier),
            branch,
        )?
        .map(|(view, work)| {
            self.count_view_work(work);
            view
        }))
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
        Ok(self.preview_tree_reporting(view, id, op)?.map(drop))
    }

    /// Like [`Self::preview_tree`], with the previous placements of changed
    /// nodes on success. A refusal leaves the view as it was.
    pub fn preview_tree_reporting(
        &self,
        view: &mut TreeView,
        id: OpId,
        op: &Op,
    ) -> Result<std::result::Result<TreeBefore, ReplayError>> {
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

    /// An op's height under both dependency edges, or `None` if it is not
    /// admitted. Whatever depends on an op, directly or not, is higher.
    pub fn height(&self, id: OpId) -> Result<Option<u64>> {
        self.count(|r| r.headers += 1);
        if !self.rows.is_admitted(&id)? {
            return Ok(None);
        }
        height(self.rows, id).map(Some)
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

    /// Reuse an admitted L base during command preparation.
    pub fn frontier_l<'a>(&'a self, members: &'a Frontier) -> super::CommandFrontier<'a> {
        CommandFrontier {
            cut: self,
            query: FrontierQuery::new(self.rows, Index::L, members),
        }
    }

    /// Inclusion-maximal members under L, or `None` if any member is not admitted.
    pub fn maximal_l(&self, set: &Frontier) -> Result<Option<Frontier>> {
        self.count(|r| r.maxima += 1);
        maximal(
            self.rows,
            set,
            Index::L,
            |head, id| self.covers(Index::L, head, id),
            None,
        )
    }

    /// Replay maxima among admitted members met during a descent.
    pub fn maximal_r(&self, set: &Frontier) -> Result<Option<Frontier>> {
        maximal(
            self.rows,
            set,
            Index::R,
            |head, id| self.covers(Index::R, head, id),
            Some(self),
        )
    }

    /// Probe higher heads first. On exhaustion try the map before walking the L past.
    /// Return the first error to the caller of the cut. Further calls on this
    /// query return `StoreStopped` because its walk may have been interrupted.
    pub fn control_membership_l<'a>(
        &'a self,
        base: &'a Frontier,
        mut probes: usize,
    ) -> impl FnMut(OpId) -> Result<bool> + 'a {
        let cut = self;
        #[cfg(feature = "testkit")]
        let mut original = self
            .rows
            .pre_d78
            .then(|| super::pre_d78::membership(cut, base, probes));
        let mut query = FrontierQuery::new(self.rows, Index::L, base);
        let height = |id| {
            cut.height(id)?
                .ok_or(StoreError::StoreCorrupt("missing base dependency"))
        };
        // B from the highest down, until the walk takes it over.
        let mut heads = Vec::new();
        let mut above = BinaryHeap::new();
        let mut seen = HashSet::new();
        let mut ask = move |id| {
            #[cfg(feature = "testkit")]
            if let Some(old) = &mut original {
                return old(id);
            }
            if base.contains(&id) {
                return Ok(query.contains(id)? == Some(true));
            }
            let floor = height(id)?;
            if seen.is_empty() {
                if heads.is_empty() {
                    for &head in base.iter() {
                        heads.push((height(head)?, head));
                    }
                    heads.sort_unstable_by(|a, b| b.cmp(a));
                }
                let higher = heads.iter().take_while(|head| head.0 > floor).map(|x| x.1);
                let before = probes;
                let answer = query.control(id, higher, &mut probes);
                cut.count(|c| c.membership += (before - probes) as u64);
                if let Some(answer) = answer? {
                    return Ok(answer);
                }
                seen.extend(base.iter().copied());
                above = std::mem::take(&mut heads).into();
            }
            while !seen.contains(&id)
                && let Some(&(top, next)) = above.peek()
                && top > floor
            {
                above.pop();
                let op = cut
                    .op(next)?
                    .ok_or(StoreError::StoreCorrupt("missing base dependency"))?;
                for &dep in op.parents.iter().chain(op.auth_deps.iter()) {
                    if seen.insert(dep) {
                        above.push((height(dep)?, dep));
                    }
                }
            }
            Ok(seen.contains(&id))
        };
        let mut failed = false;
        move |id| {
            if failed {
                return Err(StoreError::StoreStopped);
            }
            // An error can come after a pop or halfway through adding a
            // node's dependencies. Never resume from that incomplete queue.
            let answer = ask(id);
            failed = answer.is_err();
            answer
        }
    }

    /// Per-target visible R heads at the cut.
    pub fn heads(&self, target: Target, branch: BranchId) -> Result<Frontier> {
        self.count(|r| r.heads += 1);
        branch_heads(self.rows, target, branch, |head, id| {
            self.covers(Index::R, head, id)
        })
    }

    /// Visit admitted intent members in raw (DAG, OpId) order. Return true
    /// to skip the remaining members of this DAG, false to keep scanning.
    pub fn intents(
        &self,
        author: ActorId,
        intent: IntentId,
        mut visit: impl FnMut(Target, OpId) -> Result<bool>,
    ) -> Result<()> {
        use std::ops::Bound::{Excluded, Unbounded};

        self.count(|r| r.intents += 1);
        let mut prefix = [0; 48];
        prefix[..32].copy_from_slice(&author.0);
        prefix[32..].copy_from_slice(&intent.0);
        let table = &self.rows[Tab::Intents];
        let mut range = table.range(prefix.as_slice()..)?;
        while let Some(row) = range.next() {
            let (key, _) = row?;
            let Some(tail) = key.value().strip_prefix(&prefix) else {
                break;
            };
            let tail = bytes::fixed::<65>(tail)?;
            let target = bytes::target(bytes::fixed(&tail[..33])?)?;
            let id = OpId(bytes::fixed(&tail[33..])?);
            if visit(target, id)? {
                let mut last = [0xff; 113];
                last[..81].copy_from_slice(&key.value()[..81]);
                range = table.range((Excluded(last.as_slice()), Unbounded))?;
            }
        }
        Ok(())
    }

    /// Admitted control level and original author.
    pub fn control_level(&self, id: OpId) -> Result<Option<(Level, ActorId)>> {
        self.count(|r| r.levels += 1);
        self.rows.level(&id)
    }

    /// Recheck the special author of a held agent key in this transaction.
    pub fn agent_author(&self, key: SignerKey) -> Result<Option<ActorId>> {
        let mut reads = self.reads.get();
        let result =
            super::identity::TipGrants::new(self.rows, self.versions, &mut reads).agent(key);
        self.reads.set(reads);
        result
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

pub(super) fn height<T: ReadableTable<Key, Value>>(rows: &Rows<T>, id: OpId) -> Result<u64> {
    if let Some(&(_, height)) = rows.staged(&id) {
        return Ok(height);
    }
    let row = rows.required(Tab::Heights, &id.0)?;
    Ok(u64::from_be_bytes(bytes::fixed(bytes::payload(
        row.value(),
    )?)?))
}

pub(super) fn maximal<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    set: &Frontier,
    index: Index,
    mut covers: impl FnMut(OpId, OpId) -> Result<bool>,
    replay: Option<&CommandCut<'_>>,
) -> Result<Option<Frontier>> {
    #[cfg(feature = "testkit")]
    if rows.pre_d78 {
        if let Some(cut) = replay {
            return super::pre_d78::reduce(cut, set.iter().copied().collect()).map(Some);
        }
        return super::pre_d78::maximal(rows, set, covers);
    }
    for id in set.iter() {
        if !rows.is_admitted(id)? {
            return Ok(None);
        }
    }
    let mut by_height = Vec::with_capacity(set.len());
    for &id in set.iter() {
        by_height.push((height(rows, id)?, id));
    }
    if by_height.iter().all(|x| x.0 == by_height[0].0) {
        return Ok(Some(set.clone()));
    }
    if set.len() > 64 {
        if let Some(found) = FrontierQuery::new(rows, index, set).maxima()? {
            return Ok(Some(found));
        }
        if let Some(cut) = replay {
            let mut below = HashSet::new();
            let mut stack: Vec<_> = set.iter().copied().collect();
            while let Some(id) = stack.pop() {
                let op = cut
                    .op(id)?
                    .ok_or(StoreError::StoreCorrupt("missing replay dependency"))?;
                stack.extend(op.parents.iter().filter(|p| below.insert(**p)));
            }
            return Ok(Some(
                set.iter()
                    .copied()
                    .filter(|id| !below.contains(id))
                    .collect(),
            ));
        }
    }
    by_height.sort_unstable_by(|a, b| b.cmp(a));
    let mut maximal = Vec::new();
    'candidate: for (height, candidate) in by_height {
        for &(head_height, head) in &maximal {
            if head_height == height {
                break;
            }
            if covers(head, candidate)? {
                continue 'candidate;
            }
        }
        maximal.push((height, candidate));
    }
    Ok(Some(maximal.into_iter().map(|(_, id)| id).collect()))
}

pub(super) fn branch_heads<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    target: Target,
    branch: BranchId,
    covers: impl FnMut(OpId, OpId) -> Result<bool>,
) -> Result<Frontier> {
    let heads = |branch| rows.suffixes::<32>(Tab::Heads, &disk::heads_prefix(target, branch));
    let proposal = heads(branch)?;
    if branch == BranchId::MAIN {
        return Ok(proposal.into_iter().map(OpId).collect());
    }
    proposal_heads::<BTreeSet<_>, _, _>(
        || proposal.iter().copied().map(OpId),
        || Ok(heads(BranchId::MAIN)?.into_iter().map(OpId)),
        covers,
    )
}

/// Visible replay heads for a non-MAIN proposal at one cut of a text or
/// tree DAG. Governance has no view and supplies two empty sets (S1 §4).
/// In v1 MAIN cannot have a proposal parent, so only MAIN heads can
/// cease to be maximal. Only R counts here, even for a head known via L.
///
/// Revisit the original proposal names in memory for each MAIN head.
/// Collect them before fetching MAIN, as in the original disk read. Each
/// caller keeps its collection strategy and gets only a complete result.
pub(super) fn proposal_heads<H, P, M>(
    proposal: impl Fn() -> P,
    read_main: impl FnOnce() -> Result<M>,
    mut covers: impl FnMut(OpId, OpId) -> Result<bool>,
) -> Result<Frontier>
where
    H: FromIterator<OpId> + Extend<OpId> + IntoIterator<Item = OpId>,
    P: Iterator<Item = OpId>,
    M: Iterator<Item = OpId>,
{
    let mut result = H::from_iter(proposal());
    'main: for main in read_main()? {
        for head in proposal() {
            if covers(head, main)? {
                continue 'main;
            }
        }
        result.extend([main]);
    }
    Ok(result.into_iter().collect())
}
