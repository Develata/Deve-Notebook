//! Containment precedes any reduction or projection of a command base.
use crate::version::visible_header;
use deve_ledger::store::{CommandCut, Result, StoreError};
use deve_model::{Frontier, OpId, request::CommandBase};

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
