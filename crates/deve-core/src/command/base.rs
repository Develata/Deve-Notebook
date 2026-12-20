//! Containment precedes any reduction or projection of a command base.
use crate::version::visible_header;
use deve_ledger::store::{CommandCut, Result, StoreError};
use deve_model::{Frontier, OpId, request::CommandBase};
use std::collections::HashSet;

pub(super) fn contained(cut: &CommandCut<'_>, base: &CommandBase) -> Result<bool> {
    for &id in base.base.iter() {
        if !cut
            .header(id)?
            .is_some_and(|h| visible_header(&h, base.branch))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn maxima(cut: &CommandCut<'_>, base: &Frontier) -> Result<Frontier> {
    cut.maximal_l(base)?
        .ok_or(StoreError::StoreCorrupt("missing base member"))
}

pub(super) fn contains(cut: &CommandCut<'_>, base: &Frontier, id: OpId) -> Result<bool> {
    if base.contains(&id) {
        return Ok(true);
    }
    for &head in base.iter() {
        if cut.covers_l(head, id)? == Some(true) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// B is contained in C. Covering every current R head proves equality
/// on this target alone, even for a multi-DAG base.
pub(super) fn covers(cut: &CommandCut<'_>, base: &Frontier, heads: &Frontier) -> Result<bool> {
    for &id in heads.iter() {
        if !contains(cut, base, id)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Up to this many ops, their maxima are found pair by pair.
const PAIRS: usize = 64;

/// The DAG's R heads at B. B is contained in C, so each lies at or
/// below one of C's. On a path down to it no op is in B, or it would not be
/// a head there. So descend from C's heads through the ops outside B, and
/// keep the maxima of the ops of B met first. One op met, the usual case,
/// costs the edits since the base and no history; many cost at most one
/// walk of the DAG's own ops.
/// A visible op's parents are visible.
pub(super) fn parents(
    cut: &CommandCut<'_>,
    current: &Frontier,
    mut included: impl FnMut(OpId) -> Result<bool>,
) -> Result<Frontier> {
    let mut seen = HashSet::new();
    let mut met = Vec::new();
    let mut stack: Vec<_> = current.iter().copied().collect();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if included(id)? {
            met.push(id);
            continue;
        }
        let op = cut
            .op(id)?
            .ok_or(StoreError::StoreCorrupt("missing replay dependency"))?;
        stack.extend(op.parents.iter().copied());
    }
    let mut below = HashSet::new();
    if met.len() > PAIRS {
        let mut stack = met.clone();
        while let Some(id) = stack.pop() {
            let op = cut
                .op(id)?
                .ok_or(StoreError::StoreCorrupt("missing replay dependency"))?;
            stack.extend(op.parents.iter().filter(|p| below.insert(**p)));
        }
    } else {
        for &id in &met {
            for &head in &met {
                if head != id && cut.covers_r(head, id)? == Some(true) {
                    below.insert(id);
                    break;
                }
            }
        }
    }
    met.retain(|id| !below.contains(id));
    Ok(met.into_iter().collect())
}

/// A control can ask membership for many DAGs and many targets. Explicit
/// members cost one lookup. For a wide frontier, walk L at most once across
/// all remaining queries, retaining IDs only, instead of probing every
/// head for every candidate. Stop the walk as soon as a hit is known.
pub(super) fn membership<'a>(
    cut: &'a CommandCut<'_>,
    base: &'a Frontier,
) -> impl FnMut(OpId) -> Result<bool> + 'a {
    let mut seen = HashSet::new();
    let mut pending = Vec::new();
    move |id| {
        if base.len() <= PAIRS {
            return contains(cut, base, id);
        }
        if base.contains(&id) || seen.contains(&id) {
            return Ok(true);
        }
        if seen.is_empty() {
            seen.extend(base.iter().copied());
            pending.extend(base.iter().copied());
        }
        while let Some(next) = pending.pop() {
            let op = cut
                .op(next)?
                .ok_or(StoreError::StoreCorrupt("missing base dependency"))?;
            pending.extend(
                op.parents
                    .iter()
                    .chain(op.auth_deps.iter())
                    .copied()
                    .filter(|p| seen.insert(*p)),
            );
            if seen.contains(&id) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
