//! §2–3. A single FIFO across targets. No positive ever proves a successor.

use super::*;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;

type Ids = BTreeSet<OpId>;

/// The common boundary K and the residual in full L order.
pub struct Search {
    pub(super) budget: Budget,
    /// Confirmed admissions, before closing downwards.
    pub common: Frontier,
    /// (Height, ID), including unsupported versions.
    pub residual: Vec<(u64, OpId)>,
    /// IDs in the transmitted part of the directory.
    pub sent_heads: usize,
    /// Nonempty adaptive rounds.
    pub rounds: usize,
    /// Distinct nonhead probes.
    pub probes: usize,
}

fn digests(covers: &Covers) -> [[u8; 32]; 256] {
    let mut groups: [Sha256; 256] = std::array::from_fn(|i| {
        Sha256::new()
            .chain_update(b"deve.sync.heads\0")
            .chain_update([i as u8])
    });
    for (target, ids) in covers {
        let h = &mut groups[target[1] as usize];
        h.update(target);
        h.update((ids.len() as u64).to_be_bytes());
        for id in ids {
            h.update(id.0);
        }
    }
    groups.map(|h| h.finalize().into())
}

struct Vertex {
    height: u64,
    deps: Vec<OpId>,
}

impl Cut {
    /// Compare two complete in-process directories. Both reads are local:
    /// each receiver answer ends its transaction before the next expansion.
    pub fn compare(&self, receiver: &Cut) -> Result<Search> {
        if self.reader.repo() != receiver.reader.repo()
            || self.limits.slots != receiver.limits.slots
            || self.limits.bytes != receiver.limits.bytes
        {
            return Err(Error::Invalid);
        }
        let budget = self.budget.comparison(&receiver.budget)?;
        let mut result = search(
            &self.covers,
            &receiver.covers,
            self.limits.slots,
            budget,
            |id, changed| {
                Ok(self.reader.at_cut(|v| {
                    let op = required(v.op(id)?)?;
                    let mut deps = Vec::new();
                    for &d in op.parents.iter().chain(op.auth_deps.iter()) {
                        if changed.contains(&key(required(v.header(d)?)?.target)) {
                            deps.push(d);
                        }
                    }
                    Ok((
                        Vertex {
                            height: required(v.admitted_height(id)?)?,
                            deps,
                        },
                        op.parents.len() + op.auth_deps.len(),
                    ))
                })?)
            },
            |ids| {
                Ok(receiver.reader.at_cut(|v| {
                    let mut q = v.frontier_l(&receiver.heads);
                    ids.iter()
                        .map(|&id| Ok(q.contains(id)? == Some(true)))
                        .collect()
                })?)
            },
        )?;
        if result.common.len() != self.heads.len()
            || !self.heads.iter().all(|id| result.common.contains(id))
        {
            result.residual = self
                .outside(&result.common, &mut result.budget, usize::MAX)?
                .ok_or(Error::Limit)?;
        }
        Ok(result)
    }

    // Stop at C, including K's own positions. Probe before enqueue so a
    // wide merge into C costs one decoded list, not a second set of C.
    pub(super) fn outside(
        &self,
        common: &Frontier,
        budget: &mut Budget,
        limit: usize,
    ) -> Result<Option<Vec<(u64, OpId)>>> {
        let mut ordered = Vec::new();
        let mut seen = Ids::new();
        let mut todo = Vec::new();
        let mut exhausted = false;
        let complete = self.reader.at_cut(|v| {
            let mut query = v.frontier_l(common);
            let mut add = |id: OpId, todo: &mut Vec<OpId>| -> store::Result<bool> {
                if !seen.contains(&id) && !required(query.contains(id)?)? {
                    if seen.len() == limit {
                        return Ok(false);
                    }
                    if budget.charge(512).is_err() {
                        exhausted = true;
                        return Ok(false);
                    }
                    seen.insert(id);
                    todo.push(id);
                }
                Ok(true)
            };
            for &id in self.heads.iter() {
                if !add(id, &mut todo)? {
                    return Ok(false);
                }
            }
            while let Some(id) = todo.pop() {
                ordered.push((required(v.admitted_height(id)?)?, id));
                let op = required(v.op(id)?)?;
                for &d in op.parents.iter().chain(op.auth_deps.iter()) {
                    if !add(d, &mut todo)? {
                        return Ok(false);
                    }
                }
            }
            Ok(true)
        })?;
        if exhausted {
            return Err(Error::Limit);
        }
        ordered.sort_unstable();
        Ok(complete.then_some(ordered))
    }
}

// The in-process caller owns both ordered sets, so no untrusted counts,
// offsets or ends enter here. Require a complete answer for each page.
fn negatives(
    ids: &Ids,
    slots: usize,
    answer: &mut impl FnMut(&[OpId]) -> Result<Vec<bool>>,
    known: &mut Ids,
) -> Result<Ids> {
    let mut missing = Ids::new();
    let mut iter = ids.iter().copied();
    for _ in 0..ids.len().div_ceil(slots) {
        let page = iter.by_ref().take(slots).collect::<Vec<_>>();
        let bits = answer(&page)?;
        if bits.len() != page.len() {
            return Err(Error::Invalid);
        }
        for (id, yes) in page.into_iter().zip(bits) {
            if yes {
                known.insert(id);
            } else {
                missing.insert(id);
            }
        }
    }
    Ok(missing)
}

fn search(
    source: &Covers,
    receiver: &Covers,
    slots: usize,
    mut budget: Budget,
    mut read: impl FnMut(OpId, &BTreeSet<Key>) -> Result<(Vertex, usize)>,
    mut answer: impl FnMut(&[OpId]) -> Result<Vec<bool>>,
) -> Result<Search> {
    let heads = source.values().map(Ids::len).sum::<usize>();
    // Per distinct vertex: seen, queue, work, probes, K, certifications,
    // height run and transient page subsets (not all live together).
    const ENTRY: usize = 1280;
    budget.charge(8192)?;
    if heads > 256 {
        budget.charge(65536)?;
    }
    budget.charge(heads.saturating_mul(ENTRY))?;
    let masks = (heads > 256).then(|| (digests(source), digests(receiver)));
    let mut seen = Ids::new();
    let mut known = Ids::new();
    let mut work = Ids::new();
    let mut changed = BTreeSet::new();
    let mut sent_heads = 0;
    for (target, ids) in source {
        seen.extend(ids);
        let group = target[1] as usize;
        if masks.as_ref().is_some_and(|(a, b)| a[group] == b[group]) {
            known.extend(ids);
        } else {
            sent_heads += ids.len();
            let absent = negatives(ids, slots, &mut answer, &mut known)?;
            if !absent.is_empty() {
                changed.insert(*target);
                work.extend(absent);
            }
        }
    }
    if receiver.is_empty() {
        work.clear();
    }
    let (mut rounds, mut probes, mut expanded, mut missing, mut paid) = (0, 0, 0, 0, 0usize);
    while !work.is_empty() {
        let mut queue = VecDeque::new();
        let mut reserved = Ids::new();
        for &id in &work {
            let (v, degree) = read(id, &changed)?;
            missing += 1;
            expanded += 1;
            paid = paid.checked_add(degree).ok_or(Error::Limit)?;
            for d in v.deps {
                if !seen.contains(&d) {
                    budget.charge(ENTRY)?;
                    seen.insert(d);
                    queue.push_back(d);
                }
            }
            debug_assert!(expanded < 2 * missing && probes + queue.len() <= paid);
        }
        let mut skipped = Vec::new();
        while expanded + 1 < 2 * missing && !queue.is_empty() {
            let id = queue.pop_front().unwrap();
            let (mut v, degree) = read(id, &changed)?;
            v.deps.retain(|d| !seen.contains(d));
            if degree == 0 || probes + reserved.len() + queue.len() + v.deps.len() > paid {
                reserved.insert(id);
            } else {
                expanded += 1;
                skipped.push((v.height, id));
                for d in v.deps {
                    budget.charge(ENTRY)?;
                    seen.insert(d);
                    queue.push_back(d);
                }
            }
            debug_assert!(expanded < 2 * missing && probes + reserved.len() + queue.len() <= paid);
        }
        reserved.extend(queue);
        if reserved.is_empty() {
            break;
        }
        probes += reserved.len();
        rounds += 1;
        work = negatives(&reserved, slots, &mut answer, &mut known)?;
        if work.is_empty() {
            break;
        }
        // Increasing height proves all joins, including paths back into
        // an earlier FIFO entry. Unproved expansions stay charged.
        skipped.sort_unstable();
        let mut proved = Ids::new();
        for (_, id) in skipped {
            let (v, degree) = read(id, &changed)?;
            if v.deps
                .iter()
                .any(|d| work.contains(d) || proved.contains(d))
            {
                proved.insert(id);
                missing += 1;
                paid = paid.checked_add(degree).ok_or(Error::Limit)?;
            }
        }
    }
    Ok(Search {
        budget,
        common: known.into_iter().collect(),
        residual: Vec::new(),
        sent_heads,
        rounds,
        probes,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod fixture;
