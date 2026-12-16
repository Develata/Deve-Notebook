//! Version resolution and projections over the ledger and replay orders.

use crate::ReadError;
use deve_ledger::store::{AdmittedHeader, AdmittedKind, ReadCut, StoreError};
use deve_model::{BranchId, Frontier, NodeId, NodeKind, Op, OpId, Payload, Target};
use std::collections::{BTreeMap, BTreeSet};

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

pub(crate) fn maximal(cut: &ReadCut<'_>, ids: Frontier) -> deve_ledger::store::Result<Frontier> {
    cut.maximal_l(&ids)?
        .ok_or(StoreError::StoreCorrupt("missing version member"))
}

pub(crate) fn resolve(
    cut: &ReadCut<'_>,
    at: &At,
    branch: Option<BranchId>,
    tip: impl FnOnce() -> deve_ledger::store::Result<Frontier>,
) -> Result<Frontier, ReadError> {
    match at {
        At::Tip => Ok(tip()?),
        At::Frontier(f) => {
            for &id in f.iter() {
                if !cut
                    .header(id)?
                    .is_some_and(|h| branch.is_none_or(|b| visible_header(&h, b)))
                {
                    return Err(ReadError::UnknownBase);
                }
            }
            Ok(f.clone())
        }
        At::Anchor(id) => {
            let Some(op) = cut.op(*id)? else {
                return Err(ReadError::UnknownAnchor);
            };
            let Payload::Anchor(anchor) = op.payload else {
                return Err(ReadError::UnknownAnchor);
            };
            if branch.is_some_and(|b| b != op.branch) {
                return Err(ReadError::AnchorBranchMismatch);
            }
            Ok(anchor.frontier)
        }
    }
}

pub(crate) fn contains(
    cut: &ReadCut<'_>,
    frontier: &Frontier,
    id: OpId,
) -> deve_ledger::store::Result<bool> {
    if frontier.contains(&id) {
        return Ok(true);
    }
    for &head in frontier.iter() {
        if cut.covers_l(head, id)? == Some(true) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Traverses dependencies unconditionally, including through ops invisible
/// on the requested branch. Selection happens in the visitor.
fn visit_closure(
    cut: &ReadCut<'_>,
    frontier: &Frontier,
    mut visit: impl FnMut(OpId, Op),
) -> deve_ledger::store::Result<()> {
    let mut seen = BTreeSet::new();
    let mut todo: Vec<_> = frontier.iter().copied().collect();
    while let Some(id) = todo.pop() {
        if seen.insert(id) {
            let op = op(cut, id)?;
            todo.extend(op.parents.iter().chain(op.auth_deps.iter()).copied());
            visit(id, op);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Dag {
    members: BTreeSet<OpId>,
    parents: BTreeSet<OpId>,
}

pub(crate) fn replay_heads(
    cut: &ReadCut<'_>,
    frontier: &Frontier,
    branch: BranchId,
    target: Option<Target>,
) -> deve_ledger::store::Result<BTreeMap<ViewTarget, Frontier>> {
    let mut dags = BTreeMap::<_, Dag>::new();
    visit_closure(cut, frontier, |id, op| {
        if target.is_none_or(|t| t == op.target)
            && let Some(target) = ViewTarget::from_target(op.target)
            && deve_ledger::visible(&op, branch)
        {
            let dag = dags.entry(target).or_default();
            dag.members.insert(id);
            dag.parents.extend(op.parents.iter().copied());
        }
    })?;
    Ok(dags
        .into_iter()
        .map(|(target, dag)| {
            (
                target,
                dag.members.difference(&dag.parents).copied().collect(),
            )
        })
        .collect())
}

pub(crate) fn branch_tip(
    cut: &ReadCut<'_>,
    branch: BranchId,
    doc: Option<NodeId>,
    all: bool,
) -> deve_ledger::store::Result<Frontier> {
    let tree = cut.heads(Target::Tree, branch)?;
    if !all && doc.is_none() {
        return Ok(tree);
    }
    let mut heads: Vec<_> = tree.iter().copied().collect();
    if let Some(doc) = doc {
        heads.extend(cut.heads(Target::Doc(doc), branch)?.iter().copied());
    }
    if all {
        cut.visit_history(Target::Tree, None, |_, id| {
            let header = header(cut, id)?;
            if header.creates == Some(NodeKind::Doc) && visible_header(&header, branch) {
                heads.extend(
                    cut.heads(Target::Doc(NodeId(id.0)), branch)?
                        .iter()
                        .copied(),
                );
            }
            Ok(true)
        })?;
    }
    maximal(cut, heads.into_iter().collect())
}

pub(crate) fn branch_version(
    cut: &ReadCut<'_>,
    at: &At,
    branch: BranchId,
    doc: Option<NodeId>,
    all: bool,
) -> Result<Frontier, ReadError> {
    let resolved = resolve(cut, at, Some(branch), || branch_tip(cut, branch, doc, all))?;
    if matches!(at, At::Tip) {
        return Ok(resolved);
    }
    let tree_only = !all && doc.is_none();
    let mut heads = replay_heads(cut, &resolved, branch, tree_only.then_some(Target::Tree))?;
    let tree = heads.remove(&ViewTarget::Tree).unwrap_or_default();
    if tree_only {
        return Ok(tree);
    }
    let extra = if all {
        heads.into_values().collect::<Vec<_>>()
    } else {
        vec![
            heads
                .remove(&ViewTarget::Doc(doc.expect("document scope")))
                .unwrap_or_default(),
        ]
    };
    Ok(maximal(
        cut,
        tree.iter()
            .chain(extra.iter().flat_map(Frontier::iter))
            .copied()
            .collect(),
    )?)
}

pub(crate) fn repository_heads(
    cut: &ReadCut<'_>,
    frontier: Option<&Frontier>,
    governance_only: bool,
) -> deve_ledger::store::Result<Frontier> {
    let mut candidates = Vec::new();
    cut.visit_history(Target::Repository, None, |_, id| {
        if (!governance_only
            || matches!(
                header(cut, id)?.kind,
                AdmittedKind::Grant | AdmittedKind::Revocation
            ))
            && match frontier {
                Some(f) => contains(cut, f, id)?,
                None => true,
            }
        {
            candidates.push(id);
        }
        Ok(true)
    })?;
    maximal(cut, candidates.into_iter().collect())
}
