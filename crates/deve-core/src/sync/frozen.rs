//! Local frozen directory. No read transaction crosses a network step.
use super::{
    scratch::{Run, id_at, named},
    *,
};
use deve_model::wire::{
    Bytes,
    sync::{Body, Group, Position},
};
use std::sync::atomic::AtomicBool;

pub(super) fn snapshot<T>(
    reader: &Reader,
    run: impl FnOnce(store::ReadCut<'_>) -> Result<T>,
) -> Result<T> {
    reader.at_cut(|cut| match run(cut) {
        Err(Error::Store(error)) => Err(error),
        other => Ok(other),
    })?
}

// Convert visitor errors without hiding a store failure from at_cut.
pub(super) fn visiting(slot: &mut Result<()>, result: Result<()>) -> store::Result<bool> {
    if let Err(Error::Store(e)) = result {
        return Err(e);
    }
    *slot = result;
    Ok(slot.is_ok())
}

pub(super) fn position(p: DeliveryPosition) -> Position {
    Position {
        generation: Bytes(p.generation.to_vec()),
        number: p.number,
        prefix: p.fingerprint,
    }
}

pub(super) fn head(k: Key, id: OpId) -> Block {
    let mut b = [0; 72];
    b[..33].copy_from_slice(&k);
    b[33..65].copy_from_slice(&id.0);
    b
}
pub(super) fn target(b: Block) -> Key {
    b[..33].try_into().unwrap()
}
pub(super) fn name(b: Block) -> OpId {
    OpId(b[33..65].try_into().unwrap())
}

#[cfg(test)]
thread_local! {pub(super) static LOOKUPS:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};}

impl Run {
    pub(super) fn range(&self, k: Key) -> Result<std::ops::Range<usize>> {
        let lo = self.lower(&k)?;
        let mut end = head(k, OpId([255; 32]));
        end[65] = 1;
        Ok(lo..self.lower(&end)?)
    }

    pub(super) fn below(
        &self,
        v: &store::ReadCut<'_>,
        range: std::ops::Range<usize>,
        id: OpId,
    ) -> Result<bool> {
        // Union of inclusive closures. Even a single huge target need
        // never materialize its entire Frontier.
        for batch in 0..range.len().div_ceil(128) {
            let start = range.start + 128 * batch;
            let mut chunk = Vec::with_capacity(128);
            for i in start..range.end.min(start + 128) {
                let b = self.get(i)?;
                chunk.push(name(b));
            }
            let frontier = chunk.into_iter().collect();
            let mut q = v.frontier_l(&frontier);
            let answer = q.contains(id)?;
            #[cfg(test)]
            {
                let w = q.work();
                LOOKUPS.set(LOOKUPS.get() + w.primary_states + w.op_rows + w.node_rows);
            }
            if answer == Some(true) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn groups(&self) -> Result<Vec<([u8; 32], u64)>> {
        let mut index = 0;
        let mut out = Vec::with_capacity(256);
        for g in 0..256 {
            let start = index;
            let mut digest = Group::new(g as u8);
            for _ in start..self.len {
                if index == self.len {
                    break;
                }
                let k = target(self.get(index)?);
                if k[1] as usize != g {
                    break;
                }
                let end = self.range(k)?.end;
                digest.target(&k, (end - index) as u64);
                for i in index..end {
                    digest.heads(&[name(self.get(i)?)])
                }
                index = end;
            }
            out.push((digest.finish(), (index - start) as u64));
        }
        Ok(out)
    }
}

/// Share this cut between the local source and receiver.
pub struct Frozen {
    pub(super) reader: Reader,
    pub(super) pool: Scratch,
    pub(super) heads: Run,
    pub(super) pending: Run,
    pub(super) position: DeliveryPosition,
    pub(super) groups: Vec<([u8; 32], u64)>,
}

impl Frozen {
    /// Capture on a reader worker. Set cancel to abandon a scan.
    pub fn capture(reader: &Reader, pool: &Scratch, cancel: &AtomicBool) -> Result<Self> {
        let check = || {
            if cancel.load(Relaxed) {
                Err(Error::Reset)
            } else {
                Ok(())
            }
        };
        check()?;
        let mut covers = IdSet::new(pool);
        let mut pending = pool.run();
        let position = snapshot(reader, |v| {
            let mut status = Ok(());
            v.visit_raw_heads(|t, _, id| {
                visiting(
                    &mut status,
                    check().and_then(|_| covers.add(head(key(t), id))),
                )
            })?;
            status?;
            let mut repo = pool.run();
            let mut removed = IdSet::new(pool);
            let mut status = Ok(());
            v.visit_history(Target::Repository, None, |_, id| {
                let op = required(v.op(id)?)?;
                visiting(
                    &mut status,
                    (|| {
                        check()?;
                        for d in op.parents.iter().chain(op.auth_deps.iter()) {
                            removed.insert(*d)?;
                        }
                        repo.push(named(id))
                    })(),
                )
            })?;
            status?;
            for i in 0..repo.len {
                check()?;
                let b = repo.get(i)?;
                if !removed.has(b)? {
                    covers.add(head([0; 33], id_at(b)))?
                }
            }
            let mut status = Ok(());
            v.visit_pending_ids(65536 * 8 / 10, |id| {
                status = check().and_then(|_| pending.push(named(id)));
                status.is_ok()
            })?;
            status?;
            Ok(v.delivery_position()?)
        })?;
        let heads = covers.sorted()?;
        let groups = heads.groups()?;
        check()?;
        Ok(Self {
            reader: reader.clone(),
            pool: pool.clone(),
            heads,
            pending,
            position,
            groups,
        })
    }

    /// Local source announcement after Hello.
    pub fn cut(&self) -> Body {
        Body::Cut {
            position: position(self.position),
            heads: self.heads.len as u64,
            digests: (self.heads.len > 256).then(|| self.groups.iter().map(|p| p.0).collect()),
        }
    }

    /// Frozen admission even when the record has since changed state.
    pub fn contains(&self, id: OpId) -> Result<bool> {
        snapshot(&self.reader, |v| {
            let Some(h) = v.header(id)? else {
                return Ok(false);
            };
            self.heads.below(&v, self.heads.range(key(h.target))?, id)
        })
    }

    /// Check inferred group before seeding a lane's distinctness set.
    pub fn infer(&self, g: u8, digest: [u8; 32], ids: &mut IdSet) -> Result<u64> {
        let (expected, n) = self.groups[g as usize];
        if expected != digest {
            return Err(Error::Invalid);
        }
        let start = self.groups[..g as usize]
            .iter()
            .map(|p| p.1 as usize)
            .sum::<usize>();
        for i in start..start + n as usize {
            if !ids.insert(name(self.heads.get(i)?))? {
                return Err(Error::Invalid);
            }
        }
        Ok(n)
    }
}
// The hint walk and small source differences both stop at C. A rejected
// enqueue never produces a shorter result: the caller must start over.
impl Frozen {
    pub(super) fn walk(&self, diff: &Difference, limit: usize) -> Result<Option<Run>> {
        let mut visited = IdSet::new(&self.pool);
        let mut todo = self.pool.run();
        let mut order = IdSet::new(&self.pool);
        let mut add = |id, todo: &mut Run| -> Result<bool> {
            if visited.insert(id)? && !snapshot(&self.reader, |v| diff.prefixes.covers(&v, id))? {
                if todo.len == limit {
                    return Ok(false);
                }
                todo.push(named(id))?;
            }
            Ok(true)
        };
        for i in 0..diff.candidates.len {
            if !add(name(diff.candidates.get(i)?), &mut todo)? {
                return Ok(None);
            }
        }
        for i in 0..limit {
            if i == todo.len {
                break;
            }
            let id = id_at(todo.get(i)?);
            let (h, op) = self
                .reader
                .at_cut(|v| Ok((required(v.admitted_height(id)?)?, required(v.op(id)?)?)))?;
            order.add(super::source::ordered(h, id))?;
            for d in op.parents.iter().chain(op.auth_deps.iter()) {
                if !add(*d, &mut todo)? {
                    return Ok(None);
                }
            }
        }
        Ok(Some(order.sorted()?))
    }
}
// Equal groups and positive directory answers are already two sorted
// streams. Only probe replies need sorting. Preserve full target + ID.
pub(super) struct Positives {
    listed: Run,
    probes: IdSet,
}
impl Positives {
    pub(super) fn new(pool: &Scratch) -> Self {
        Self {
            listed: pool.run(),
            probes: IdSet::new(pool),
        }
    }
    pub(super) fn push(&mut self, cut: &Frozen, k: Option<Key>, id: OpId) -> Result<()> {
        if let Some(k) = k {
            self.listed.push(head(k, id))
        } else {
            let t = cut.reader.at_cut(|v| Ok(required(v.header(id)?)?.target))?;
            self.probes.add(head(key(t), id))
        }
    }
    pub(super) fn finish(self, inferred: Run) -> Result<Run> {
        inferred.merge(self.listed)?.merge(self.probes.sorted()?)
    }
}

pub(super) struct Difference {
    pub(super) candidates: Run,
    pub(super) prefixes: Run,
}

fn coordinate(chain: u64, pos: u64) -> Block {
    let mut b = [0; 72];
    b[..8].copy_from_slice(&chain.to_be_bytes());
    b[8..16].copy_from_slice(&pos.to_be_bytes());
    b
}

impl Frozen {
    pub(super) fn difference(&self, k: &Run) -> Result<Difference> {
        self.pool.check()?;
        let mut candidates = self.pool.run();
        let mut common = (0..k.len).map(|i| k.get(i));
        let mut next = common.next().transpose()?;
        for i in 0..self.heads.len {
            let b = self.heads.get(i)?;
            while next.is_some_and(|c| c < b) {
                next = common.next().transpose()?;
            }
            if next != Some(b) {
                candidates.push(b)?;
            }
        }
        // B5 §B.3 restricts parents only. Even another document can
        // cover a candidate through auth_deps. Project the full union
        // onto S1 chains (each stays within one DAG), once per side.
        let mut prefixes = IdSet::new(&self.pool);
        if candidates.len != 0 {
            let mut seen = IdSet::new(&self.pool);
            for i in 0..k.len {
                let id = name(k.get(i)?);
                snapshot(&self.reader, |v| {
                    let mut nodes = Ok(());
                    let mut rows = Ok(());
                    let complete = v.visit_sync_prefixes(
                        id,
                        |node| {
                            let mut b = [0; 32];
                            b[..8].copy_from_slice(&node.to_be_bytes());
                            match seen.insert(OpId(b)) {
                                Ok(first) => Some(first),
                                Err(e) => {
                                    nodes = Err(e);
                                    None
                                }
                            }
                        },
                        |chain, pos| {
                            rows = prefixes.add(coordinate(chain, pos));
                            rows.is_ok().then_some(())
                        },
                    )?;
                    nodes?;
                    rows?;
                    if !complete {
                        return Err(Error::Reset);
                    }
                    Ok(())
                })?;
            }
        }
        Ok(Difference {
            candidates,
            prefixes: prefixes.sorted()?,
        })
    }
}

impl Run {
    pub(super) fn covers(&self, v: &store::ReadCut<'_>, id: OpId) -> Result<bool> {
        if self.len == 0 {
            return Ok(false);
        }
        let (chain, pos) = v.sync_coordinate(id)?;
        let i = self.lower(&coordinate(chain, pos))?;
        Ok(i < self.len && self.get(i)?[..8] == chain.to_be_bytes())
    }
}
