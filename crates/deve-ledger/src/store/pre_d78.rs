//! Deletion oracle from 7a45b8a46. The read and command contains loops
//! were identical. Mirror checked_covers with the cut's own indexed query.
//! This module is compiled only for testkit.
use super::command_cut::{CommandCut, height};
use super::disk::{Key, Rows, Value};
use super::reach::Query;
use super::{Result, StoreError};
use deve_model::{Frontier, OpId};
use redb::ReadableTable;
use std::collections::{BinaryHeap, HashSet};

pub(super) fn contains<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    query: &Query<'_, T>,
    base: &Frontier,
    id: OpId,
) -> Result<bool> {
    if base.contains(&id) {
        return Ok(true);
    }
    for &head in base.iter() {
        if rows.is_admitted(&head)? && rows.is_admitted(&id)? && query.head_covers(head, id)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn maximal<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    set: &Frontier,
    mut covers: impl FnMut(OpId, OpId) -> Result<bool>,
) -> Result<Option<Frontier>> {
    for id in set.iter() {
        if !rows.is_admitted(id)? {
            return Ok(None);
        }
    }
    let mut by_height = Vec::with_capacity(set.len());
    for &id in set.iter() {
        by_height.push((height(rows, id)?, id));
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

// view_replica::load used unchecked head_covers on the validated frontier.
pub(super) fn view<T: ReadableTable<Key, Value>>(
    query: &Query<'_, T>,
    frontier: &Frontier,
    id: OpId,
    probes: &mut u64,
) -> Result<bool> {
    for &head in frontier.iter() {
        *probes += 1;
        if query.head_covers(head, id)? {
            return Ok(true);
        }
    }
    Ok(false)
}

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

// The R reduction in command/base.rs::parents had no standalone API.
pub(super) fn reduce(cut: &CommandCut<'_>, mut met: Vec<OpId>) -> Result<Frontier> {
    const PAIRS: usize = 64;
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
