//! Containment precedes any reduction or projection of a command base.
use crate::version::visible_header;
use deve_ledger::store::{CommandCut, Result, StoreError};
use deve_model::{Frontier, OpId, request::CommandBase};
use std::collections::{BinaryHeap, HashSet};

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
    if met.len() == seen.len() {
        // No descent: B has every current head.
        return Ok(current.clone());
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

/// Coverage probes one control may spend before it walks B's history.
pub(super) const PROBES: usize = 1 << 16;

/// Membership in B for the many IDs one control asks about. Whatever covers an
/// op lies higher, so only B's higher members are probed, and none for an op
/// above them all. Past `probes` in all, B's ops are walked from the highest
/// down instead, keeping their IDs: to the lowest height asked for, and no op
/// is read twice.
pub(super) fn membership<'a>(
    cut: &'a CommandCut<'_>,
    base: &'a Frontier,
    mut probes: usize,
) -> impl FnMut(OpId) -> Result<bool> + 'a {
    let height = |id| {
        cut.height(id)?
            .ok_or(StoreError::StoreCorrupt("missing base dependency"))
    };
    // B from the highest down, until the walk takes it over.
    let mut heads = Vec::new();
    let mut above = BinaryHeap::new();
    let mut seen = HashSet::new();
    move |id| {
        if base.contains(&id) {
            return Ok(true);
        }
        let floor = height(id)?;
        if seen.is_empty() {
            if heads.is_empty() {
                for &head in base.iter() {
                    heads.push((height(head)?, head));
                }
                heads.sort_unstable_by(|a, b| b.cmp(a));
            }
            let mut higher = heads.iter().take_while(|head| head.0 > floor);
            loop {
                let Some(&(_, head)) = higher.next() else {
                    return Ok(false);
                };
                if probes == 0 {
                    break;
                }
                probes -= 1;
                if cut.covers_l(head, id)? == Some(true) {
                    return Ok(true);
                }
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
    }
}
