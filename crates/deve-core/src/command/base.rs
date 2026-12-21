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

/// B is contained in C. Covering every current R head proves equality
/// on this target alone, even for a multi-DAG base.
pub(super) fn covers(
    query: &mut deve_ledger::store::CommandFrontier<'_>,
    heads: &Frontier,
) -> Result<bool> {
    for &id in heads.iter() {
        if query.contains(id)? != Some(true) {
            return Ok(false);
        }
    }
    Ok(true)
}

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
    if met.len() == seen.len() {
        // No descent: B has every current head.
        return Ok(current.clone());
    }
    cut.maximal_r(&met.into_iter().collect())?
        .ok_or(StoreError::StoreCorrupt("missing replay dependency"))
}

/// Coverage probes one control may spend before trying the map or walking B.
pub(super) const PROBES: usize = 1 << 16;
