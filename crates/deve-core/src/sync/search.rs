//! §2–3. A single FIFO across targets. No positive ever proves a successor.

use super::*;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;

type Ids = BTreeSet<OpId>;

/// The common boundary K and the residual in full L order.
pub struct Search {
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
    // Rust drops fields in declaration order. Return credit after the sets.
    pub(super) budget: Budget,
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

fn vertex(v: &store::ReadCut<'_>, id: OpId, changed: &BTreeSet<Key>) -> Result<(Vertex, usize)> {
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
        let mut result = discover(
            &self.covers,
            &receiver.covers,
            budget,
            |walk, work| {
                snapshot(&self.reader, |v| {
                    walk.expand(work, |id, changed| vertex(&v, id, changed))
                })
            },
            |groups, known| {
                snapshot(&receiver.reader, |v| {
                    let mut q = v.frontier_l(&receiver.heads);
                    negatives(
                        groups,
                        self.limits.slots,
                        &mut |ids| {
                            ids.iter()
                                .map(|&id| Ok(q.contains(id)? == Some(true)))
                                .collect()
                        },
                        known,
                    )
                })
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

// Store failures must reach the reader's stop gate even inside a round.
fn snapshot<T>(reader: &Reader, run: impl FnOnce(store::ReadCut<'_>) -> Result<T>) -> Result<T> {
    reader.at_cut(|cut| match run(cut) {
        Err(Error::Store(error)) => Err(error),
        other => Ok(other),
    })?
}

// The in-process caller owns both ordered sets, so no untrusted counts,
// offsets or ends enter here. Require a complete answer for each page.
fn negatives(
    groups: &[&Ids],
    slots: usize,
    answer: &mut impl FnMut(&[OpId]) -> Result<Vec<bool>>,
    known: &mut Ids,
) -> Result<Ids> {
    let mut missing = Ids::new();
    for ids in groups {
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
    }
    Ok(missing)
}

// The directory and each adaptive answer use one receiver snapshot.
// No source snapshot spans a call to answer.
fn discover(
    source: &Covers,
    receiver: &Covers,
    mut budget: Budget,
    mut expand: impl FnMut(&mut Walk, &Ids) -> Result<Ids>,
    mut answer: impl FnMut(&[&Ids], &mut Ids) -> Result<Ids>,
) -> Result<Search> {
    let heads = source.values().map(Ids::len).sum::<usize>();
    // Per distinct vertex: seen, queue, work, probes, K, certifications,
    // height run and transient page subsets (not all live together).
    budget.charge(8192)?;
    if heads > 256 {
        budget.charge(65536)?;
    }
    budget.charge(heads.saturating_mul(ENTRY))?;
    let masks = (heads > 256).then(|| (digests(source), digests(receiver)));
    let mut seen = Ids::new();
    let mut known = Ids::new();
    let mut groups = Vec::new();
    let mut sent_heads = 0;
    for (target, ids) in source {
        seen.extend(ids);
        let group = target[1] as usize;
        if masks.as_ref().is_some_and(|(a, b)| a[group] == b[group]) {
            known.extend(ids);
        } else {
            sent_heads += ids.len();
            groups.push(ids);
        }
    }
    let mut work = if groups.is_empty() || receiver.is_empty() {
        Ids::new()
    } else {
        answer(&groups, &mut known)?
    };
    let changed = source
        .iter()
        .filter(|(_, ids)| !ids.is_disjoint(&work))
        .map(|(target, _)| *target)
        .collect();
    let mut walk = Walk {
        seen,
        changed,
        budget,
        missing: 0,
        expanded: 0,
        paid: 0,
        probes: 0,
        skipped: Vec::new(),
    };
    let mut rounds = 0;
    while !work.is_empty() {
        let reserved = expand(&mut walk, &work)?;
        if reserved.is_empty() {
            break;
        }
        walk.probes += reserved.len();
        rounds += 1;
        work = answer(&[&reserved], &mut known)?;
    }
    Ok(Search {
        budget: walk.budget,
        common: known.into_iter().collect(),
        residual: Vec::new(),
        sent_heads,
        rounds,
        probes: walk.probes,
    })
}

const ENTRY: usize = 1280;

struct Walk {
    seen: Ids,
    changed: BTreeSet<Key>,
    skipped: Vec<(u64, OpId)>,
    missing: usize,
    expanded: usize,
    probes: usize,
    paid: usize,
    budget: Budget,
}

impl Walk {
    fn expand(
        &mut self,
        work: &Ids,
        mut read: impl FnMut(OpId, &BTreeSet<Key>) -> Result<(Vertex, usize)>,
    ) -> Result<Ids> {
        // Certify the preceding round before spending its new allowance.
        // Increasing height proves all joins, including paths back into
        // an earlier FIFO entry. Unproved expansions stay charged.
        self.skipped.sort_unstable();
        let mut proved = Ids::new();
        for (_, id) in self.skipped.drain(..) {
            let (v, degree) = read(id, &self.changed)?;
            if v.deps
                .iter()
                .any(|d| work.contains(d) || proved.contains(d))
            {
                proved.insert(id);
                self.missing += 1;
                self.paid = self.paid.checked_add(degree).ok_or(Error::Limit)?;
            }
        }
        let mut queue = VecDeque::new();
        let mut reserved = Ids::new();
        for &id in work {
            let (v, degree) = read(id, &self.changed)?;
            self.missing += 1;
            self.expanded += 1;
            self.paid = self.paid.checked_add(degree).ok_or(Error::Limit)?;
            for d in v.deps {
                if !self.seen.contains(&d) {
                    self.budget.charge(ENTRY)?;
                    self.seen.insert(d);
                    queue.push_back(d);
                }
            }
            debug_assert!(
                self.expanded < 2 * self.missing && self.probes + queue.len() <= self.paid
            );
        }
        while self.expanded + 1 < 2 * self.missing && !queue.is_empty() {
            let id = queue.pop_front().unwrap();
            let (mut v, degree) = read(id, &self.changed)?;
            v.deps.retain(|d| !self.seen.contains(d));
            if degree == 0 || self.probes + reserved.len() + queue.len() + v.deps.len() > self.paid
            {
                reserved.insert(id);
            } else {
                self.expanded += 1;
                self.skipped.push((v.height, id));
                for d in v.deps {
                    self.budget.charge(ENTRY)?;
                    self.seen.insert(d);
                    queue.push_back(d);
                }
            }
            debug_assert!(
                self.expanded < 2 * self.missing
                    && self.probes + reserved.len() + queue.len() <= self.paid
            );
        }
        reserved.extend(queue);
        Ok(reserved)
    }
}

#[cfg(test)]
fn search(
    source: &Covers,
    receiver: &Covers,
    slots: usize,
    budget: Budget,
    mut read: impl FnMut(OpId, &BTreeSet<Key>) -> Result<(Vertex, usize)>,
    mut answer: impl FnMut(&[OpId]) -> Result<Vec<bool>>,
) -> Result<Search> {
    discover(
        source,
        receiver,
        budget,
        |walk, work| walk.expand(work, &mut read),
        |groups, known| negatives(groups, slots, &mut answer, known),
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod fixture;
