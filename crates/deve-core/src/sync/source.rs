//! §3. The queue retains insertion order. Only work and probes are sorted.
use super::{
    frozen::*,
    scratch::{Run, id_at, named},
    *,
};
use deve_model::wire::{Bytes, sync::Body};

pub(super) fn bit(mask: &Bytes, i: usize) -> bool {
    mask.0[i / 8] & (1 << (i % 8)) != 0
}
pub(super) fn bits(mask: &Bytes, n: usize) -> Result<()> {
    if mask.0.len() != n.div_ceil(8) || (!n.is_multiple_of(8) && mask.0[n / 8] >> (n % 8) != 0) {
        return Err(Error::Invalid);
    }
    Ok(())
}
pub(super) fn ordered(height: u64, id: OpId) -> Block {
    let mut b = named(id);
    b.copy_within(..32, 8);
    b[..8].copy_from_slice(&height.to_be_bytes());
    b
}
pub(super) fn vertex(b: Block) -> OpId {
    OpId(b[8..40].try_into().unwrap())
}

struct Walk {
    positives: Positives,
    seen: IdSet,
    changed: IdSet,
    skipped: IdSet,
    missing: usize,
    expanded: usize,
    paid: usize,
    probes: usize,
}
impl Walk {
    fn new(s: &Scratch) -> Self {
        Self {
            positives: Positives::new(s),
            seen: IdSet::new(s),
            changed: IdSet::new(s),
            skipped: IdSet::new(s),
            missing: 0,
            expanded: 0,
            paid: 0,
            probes: 0,
        }
    }

    fn deps(&self, c: &Frozen, id: OpId) -> Result<(usize, Vec<OpId>)> {
        snapshot(&c.reader, |v| {
            let op = required(v.op(id)?)?;
            let mut deps = Vec::new();
            for &d in op.parents.iter().chain(op.auth_deps.iter()) {
                if self
                    .changed
                    .has(head(key(required(v.header(d)?)?.target), OpId([0; 32])))?
                {
                    deps.push(d)
                }
            }
            Ok((op.parents.len() + op.auth_deps.len(), deps))
        })
    }

    fn pay(&mut self, n: usize) -> Result<()> {
        self.missing += 1;
        self.paid = self.paid.checked_add(n).ok_or(Error::Limit)?;
        Ok(())
    }

    fn expand(&mut self, c: &Frozen, work: IdSet) -> Result<Run> {
        let s = &c.pool;
        let skipped = std::mem::replace(&mut self.skipped, IdSet::new(s)).sorted()?;
        // A join can lead back into any earlier FIFO entry. Increasing full
        // height certifies all paths before the next allowance is spent.
        let mut proved = IdSet::new(s);
        for i in 0..skipped.len {
            let id = vertex(skipped.get(i)?);
            let (degree, deps) = self.deps(c, id)?;
            for d in deps {
                if work.has(named(d))? || proved.has(named(d))? {
                    proved.add(named(id))?;
                    self.pay(degree)?;
                    break;
                }
            }
        }
        let mut queue = s.run();
        let sorted = work.sorted()?;
        for i in 0..sorted.len {
            let (degree, deps) = self.deps(c, id_at(sorted.get(i)?))?;
            self.pay(degree)?;
            self.expanded += 1;
            for d in deps {
                if self.seen.insert(d)? {
                    queue.push(named(d))?
                }
            }
        }
        let mut cursor = 0;
        let mut reserved = IdSet::new(s);
        let mut count = 0;
        // Each turn spends either one expansion or one reserved probe.
        // Reserving a root leaves all expansion room for the next ID.
        let ceiling = self.missing.checked_mul(2).ok_or(Error::Limit)? - 1;
        while cursor < queue.len && self.expanded < ceiling {
            let b = queue.get(cursor)?;
            cursor += 1;
            let id = id_at(b);
            let (degree, deps) = self.deps(c, id)?;
            let mut fresh = Vec::new();
            for d in deps {
                if !self.seen.has(named(d))? {
                    fresh.push(d)
                }
            }
            if degree == 0 || fresh.len() + count + queue.len - cursor > self.paid - self.probes {
                reserved.add(b)?;
                count += 1;
            } else {
                self.expanded += 1;
                let h = c.reader.at_cut(|v| required(v.admitted_height(id)?))?;
                self.skipped.add(ordered(h, id))?;
                for d in fresh {
                    if self.seen.insert(d)? {
                        queue.push(named(d))?
                    }
                }
            }
        }
        for i in cursor..queue.len {
            reserved.add(queue.get(i)?)?
        }
        let r = reserved.sorted()?;
        self.probes += r.len;
        Ok(r)
    }
}

/// One outgoing comparison. Feed only replies from this lane.
pub struct Source {
    pub(super) end: super::Terminal,
    pub(super) cut: Arc<Frozen>,
    pub(super) common: Run,
    walk: Option<Walk>,
    negative: IdSet,
    pub(super) denied: Run,
    listed: Run,
    cursor: usize,
    offset: usize,
    round: u64,
    empty: bool,
    page: usize,
    waiting: Option<(Option<Key>, Vec<OpId>)>,
}

impl Source {
    /// Both cuts are known. Pass the Diff reply only for a large local cut.
    pub fn start(
        cut: Arc<Frozen>,
        peer: &Body,
        diff: Option<&Body>,
        page: usize,
    ) -> Result<(Self, Body)> {
        let Body::Cut { heads, digests, .. } = peer else {
            return Err(Error::Invalid);
        };
        peer.check().map_err(|_| Error::Invalid)?;
        if !(1..=256).contains(&page) {
            return Err(Error::Limit);
        }
        let mask = match (cut.heads.len > 256, diff) {
            (true, Some(Body::Diff { mask })) if mask.0.len() == 32 => Some(mask),
            (false, None) => None,
            _ => return Err(Error::Invalid),
        };
        let s = &cut.pool;
        // A peer that also advertised digests has already committed to
        // exactly one difference mask. Small cuts only disclose a count.
        if let (Some(m), Some(d)) = (mask, digests)
            && d.iter()
                .enumerate()
                .any(|(i, h)| bit(m, i) != (cut.groups[i].0 != *h))
        {
            return Err(Error::Invalid);
        }
        let mut walk = Walk::new(s);
        let mut common = s.run();
        let mut listed = s.run();
        let mut targets = 0;
        let mut prev = None;
        for i in 0..cut.heads.len {
            let b = cut.heads.get(i)?;
            let k = target(b);
            let id = name(b);
            walk.seen.add(named(id))?;
            if mask.is_some_and(|m| !bit(m, k[1] as usize)) {
                if *heads == 0 {
                    return Err(Error::Invalid);
                }
                common.push(b)?;
            } else {
                if prev != Some(k) {
                    targets += 1;
                    prev = Some(k)
                }
                listed.push(b)?;
            }
        }
        if common.len as u64 > *heads {
            return Err(Error::Invalid);
        }
        let dir = Body::Dir {
            targets,
            heads: listed.len as u64,
        };
        Ok((
            Self {
                end: Default::default(),
                common,
                walk: Some(walk),
                negative: IdSet::new(s),
                denied: s.run(),
                listed,
                cursor: 0,
                offset: 0,
                round: 0,
                empty: *heads == 0,
                page,
                waiting: None,
                cut,
            },
            dir,
        ))
    }

    /// None after Dir, then one Have per page. Stop at Boundary.
    pub fn advance(&mut self, reply: Option<&Body>) -> Result<Body> {
        self.end.check()?;
        let result = self.try_advance(reply);
        self.end.record(result)
    }
    fn try_advance(&mut self, reply: Option<&Body>) -> Result<Body> {
        let s = &self.cut.pool;
        let walk = self.walk.as_mut().ok_or(Error::Invalid)?;
        match (self.waiting.take(), reply) {
            (None, None) => {}
            (Some((k, ids)), Some(Body::Have { mask })) => {
                bits(mask, ids.len())?;
                for (i, id) in ids.into_iter().enumerate() {
                    if bit(mask, i) {
                        if self.empty {
                            return Err(Error::Invalid);
                        }
                        walk.positives.push(&self.cut, k, id)?;
                    } else if !self.empty {
                        self.denied.push(named(id))?;
                        self.negative.add(named(id))?;
                        if let Some(k) = k {
                            let b = head(k, OpId([0; 32]));
                            if !walk.changed.has(b)? {
                                walk.changed.add(b)?
                            }
                        }
                    }
                }
            }
            _ => return Err(Error::Invalid),
        }
        if self.cursor == self.listed.len {
            let work = std::mem::replace(&mut self.negative, IdSet::new(s));
            self.listed = s.run();
            if !work.levels_empty() {
                self.listed = walk.expand(&self.cut, work)?;
            }
            if self.listed.len == 0 {
                let probes = walk.probes as u64;
                let positives = self.walk.take().unwrap().positives;
                self.common = positives.finish(std::mem::replace(&mut self.common, s.run()))?;
                return Ok(Body::Boundary {
                    rounds: self.round,
                    probes,
                });
            }
            self.cursor = 0;
            self.round += 1;
        }
        let (k, end) = if self.round == 0 {
            let k = target(self.listed.get(self.cursor)?);
            (Some(k), self.listed.range(k)?.end)
        } else {
            (None, self.listed.len)
        };
        let total = (end - self.cursor + self.offset) as u64;
        let offset = self.offset as u64;
        let mut ids = Vec::new();
        for i in self.cursor..end.min(self.cursor + self.page) {
            let b = self.listed.get(i)?;
            ids.push(if k.is_some() { name(b) } else { id_at(b) });
        }
        self.cursor += ids.len();
        self.offset = if self.cursor == end {
            0
        } else {
            self.offset + ids.len()
        };
        self.waiting = Some((k, ids.clone()));
        Ok(match k {
            Some(k) => Body::Heads {
                target: Bytes(k.to_vec()),
                total,
                offset,
                ids,
            },
            None => Body::Probe {
                round: self.round - 1,
                total,
                offset,
                ids,
            },
        })
    }

    pub(super) fn all_heads_known(&self) -> bool {
        // Probe positives can make the counts coincide despite missing heads.
        self.round == 0 && self.common.len == self.cut.heads.len
    }
    pub(super) fn finished(&self) -> bool {
        self.walk.is_none()
    }
}
