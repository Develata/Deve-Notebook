//! Version resolution and projections over the ledger and replay orders.

use crate::ReadError;
use deve_ledger::store::{AdmittedHeader, AdmittedKind, ReadCut, StoreError};
use deve_model::{BranchId, Frontier, NodeId, NodeKind, Op, OpId, Payload, Target};
use std::borrow::Cow;

/// A version selector. The connection resolves frontier references before calling core.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum At {
    /// The scope's current version in the first page's transaction.
    Tip,
    /// An explicit version.
    Frontier(Frontier),
    /// The payload of an admitted anchor.
    Anchor(OpId),
}

/// The two projections of a request-level base onto one target.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Projection {
    /// The L-maximal elements in the target view.
    pub base: Frontier,
    /// The exact own-DAG replay heads, which can be wider than the base.
    pub parents: Frontier,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum ViewTarget {
    Tree,
    Doc(NodeId),
}

impl ViewTarget {
    pub(crate) fn target(self) -> Target {
        match self {
            Self::Tree => Target::Tree,
            Self::Doc(doc) => Target::Doc(doc),
        }
    }
    pub(crate) fn from_target(target: Target) -> Option<Self> {
        match target {
            Target::Tree => Some(Self::Tree),
            Target::Doc(doc) => Some(Self::Doc(doc)),
            Target::Repository => None,
        }
    }
}

pub(crate) fn visible_header(header: &AdmittedHeader, branch: BranchId) -> bool {
    header.target != Target::Repository
        && (header.branch == BranchId::MAIN || header.branch == branch)
}

pub(crate) fn op(cut: &ReadCut<'_>, id: OpId) -> deve_ledger::store::Result<Op> {
    cut.op(id)?
        .ok_or(StoreError::StoreCorrupt("missing admitted op"))
}

pub(crate) fn header(cut: &ReadCut<'_>, id: OpId) -> deve_ledger::store::Result<AdmittedHeader> {
    cut.header(id)?
        .ok_or(StoreError::StoreCorrupt("missing admitted header"))
}

pub(crate) fn maximal(cut: &ReadCut<'_>, ids: &Frontier) -> deve_ledger::store::Result<Frontier> {
    cut.maximal_l(ids)?
        .ok_or(StoreError::StoreCorrupt("missing version member"))
}

pub(crate) fn check_frontier(
    cut: &ReadCut<'_>,
    frontier: &Frontier,
    branch: Option<BranchId>,
) -> Result<(), ReadError> {
    for &id in frontier.iter() {
        if !cut
            .header(id)?
            .is_some_and(|h| branch.is_none_or(|b| visible_header(&h, b)))
        {
            return Err(ReadError::UnknownBase);
        }
    }
    Ok(())
}

fn anchor_frontier(
    cut: &ReadCut<'_>,
    id: OpId,
    branch: Option<BranchId>,
) -> Result<Frontier, ReadError> {
    let Some(op) = cut.op(id)? else {
        return Err(ReadError::UnknownAnchor);
    };
    let Payload::Anchor(anchor) = op.payload else {
        return Err(ReadError::UnknownAnchor);
    };
    if branch.is_some_and(|b| b != op.branch) {
        return Err(ReadError::AnchorBranchMismatch(op.branch));
    }
    Ok(anchor.frontier)
}

pub(crate) fn repository_version<'v>(
    cut: &ReadCut<'_>,
    at: &'v At,
    governance_only: bool,
) -> Result<Cow<'v, Frontier>, ReadError> {
    match at {
        At::Tip => Ok(Cow::Owned(repository_heads(cut, None, governance_only)?)),
        At::Frontier(f) => {
            check_frontier(cut, f, None)?;
            Ok(Cow::Borrowed(f))
        }
        At::Anchor(id) => anchor_frontier(cut, *id, None).map(Cow::Owned),
    }
}

pub(crate) fn contains(
    cut: &ReadCut<'_>,
    frontier: &Frontier,
    id: OpId,
) -> deve_ledger::store::Result<bool> {
    Ok(cut.contains_l(frontier, id)? == Some(true))
}

#[cfg(feature = "testkit")]
#[path = "pre_d78.rs"]
mod pre_d78;

/// Stage 9 (WrongParentDag, BranchViolation) keeps each visible op's R
/// parents on the same target and visible on the read branch. R edges are
/// also L edges, so closure_L(F) contains those parents. Thus removing
/// direct parents leaves exactly the R-maximal visible ops. L paths may
/// cross invisible dependencies.
pub(crate) fn replay_heads(
    cut: &ReadCut<'_>,
    frontier: &Frontier,
    branch: BranchId,
    target: Target,
) -> deve_ledger::store::Result<Frontier> {
    if target == Target::Repository || frontier.is_empty() {
        return Ok(Frontier::root());
    }
    #[cfg(feature = "testkit")]
    if cut.test_pre_d78() {
        return pre_d78::replay_heads(cut, frontier, branch, target);
    }
    replay(cut, &mut cut.frontier_l(frontier), branch, target)
}

#[cfg(feature = "testkit")]
thread_local! {
    static WALKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Testkit: the history rows this thread has visited to find versions.
#[cfg(feature = "testkit")]
pub fn test_history_rows() -> u64 {
    WALKED.get()
}

fn replay(
    cut: &ReadCut<'_>,
    query: &mut deve_ledger::store::ReadFrontier<'_>,
    branch: BranchId,
    target: Target,
) -> deve_ledger::store::Result<Frontier> {
    let mut heads = std::collections::BTreeSet::new();
    cut.visit_history(target, None, |_, id| {
        #[cfg(feature = "testkit")]
        WALKED.set(WALKED.get() + 1);
        if visible_header(&header(cut, id)?, branch) && query.contains(id)? == Some(true) {
            for &parent in op(cut, id)?.parents.iter() {
                // Another child may already have removed this parent. Check
                // its key on a miss rather than retaining the whole history.
                if !heads.remove(&parent) {
                    cut.require_history(target, parent)?;
                }
            }
            heads.insert(id);
        }
        Ok(true)
    })?;
    Ok(heads.into_iter().collect())
}

/// Visit visible creations, including documents no longer placed in the tree.
/// The caller tests membership in its version using the page's shared query.
pub(crate) fn visit_documents(
    cut: &ReadCut<'_>,
    branch: BranchId,
    mut visit: impl FnMut(NodeId) -> deve_ledger::store::Result<()>,
) -> deve_ledger::store::Result<()> {
    cut.visit_history(Target::Tree, None, |_, id| {
        let h = header(cut, id)?;
        if h.creates == Some(NodeKind::Doc) && visible_header(&h, branch) {
            visit(NodeId(id.0))?;
        }
        Ok(true)
    })
}

pub(crate) fn branch_tip(
    cut: &ReadCut<'_>,
    branch: BranchId,
    docs: impl IntoIterator<Item = NodeId>,
    all: bool,
) -> deve_ledger::store::Result<Frontier> {
    scope_heads(cut, branch, docs, all, None)
}

fn scope_heads(
    cut: &ReadCut<'_>,
    branch: BranchId,
    docs: impl IntoIterator<Item = NodeId>,
    all: bool,
    frontier: Option<&Frontier>,
) -> deve_ledger::store::Result<Frontier> {
    let mut query = frontier.map(|f| cut.frontier_l(f));
    let target_heads =
        |target, query: &mut Option<deve_ledger::store::ReadFrontier<'_>>| match query {
            Some(_) if frontier.is_some_and(Frontier::is_empty) => Ok(Frontier::root()),
            #[cfg(feature = "testkit")]
            Some(_) if cut.test_pre_d78() => {
                pre_d78::replay_heads(cut, frontier.unwrap(), branch, target)
            }
            Some(q) => replay(cut, q, branch, target),
            None => cut.heads(target, branch),
        };
    let tree = target_heads(Target::Tree, &mut query)?;
    let mut docs = docs.into_iter().peekable();
    if !all && docs.peek().is_none() {
        return Ok(tree);
    }
    let mut heads: Vec<_> = tree.iter().copied().collect();
    for doc in docs {
        heads.extend(target_heads(Target::Doc(doc), &mut query)?.iter().copied());
    }
    if all {
        visit_documents(cut, branch, |doc| {
            if let Some(q) = &mut query
                && q.contains(OpId(doc.0))? != Some(true)
            {
                return Ok(());
            }
            heads.extend(target_heads(Target::Doc(doc), &mut query)?.iter().copied());
            Ok(())
        })?;
    }
    maximal(cut, &heads.into_iter().collect())
}

pub(crate) fn branch_version(
    cut: &ReadCut<'_>,
    at: &At,
    branch: BranchId,
    docs: impl IntoIterator<Item = NodeId>,
    all: bool,
) -> Result<Frontier, ReadError> {
    match at {
        At::Tip => Ok(branch_tip(cut, branch, docs, all)?),
        At::Frontier(f) => {
            check_frontier(cut, f, Some(branch))?;
            Ok(scope_heads(cut, branch, docs, all, Some(f))?)
        }
        At::Anchor(id) => {
            let f = anchor_frontier(cut, *id, Some(branch))?;
            Ok(scope_heads(cut, branch, docs, all, Some(&f))?)
        }
    }
}

pub(crate) fn repository_heads(
    cut: &ReadCut<'_>,
    frontier: Option<&Frontier>,
    governance_only: bool,
) -> deve_ledger::store::Result<Frontier> {
    let mut query = frontier.map(|f| cut.frontier_l(f));
    let mut candidates = Vec::new();
    cut.visit_history(Target::Repository, None, |_, id| {
        if (!governance_only
            || matches!(
                header(cut, id)?.kind,
                AdmittedKind::Grant | AdmittedKind::Revocation
            ))
            && match &mut query {
                Some(q) => q.contains(id)? == Some(true),
                None => true,
            }
        {
            candidates.push(id);
        }
        Ok(true)
    })?;
    maximal(cut, &candidates.into_iter().collect())
}
