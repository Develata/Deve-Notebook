//! Receiver state for one incoming cut. No source ledger is available.
use super::{
    frozen::*,
    scratch::{Run, id_at, named},
    source::bit,
    *,
};
use deve_model::wire::{
    Bytes,
    sync::{Bloom, Body, Exceptions, Summary},
};
use sha2::{Digest, Sha256};

pub(super) fn positions(salt: &[u8], id: OpId, len: usize) -> impl Iterator<Item = usize> {
    let hash = Sha256::new()
        .chain_update(salt)
        .chain_update(id.0)
        .finalize();
    (0..7).map(move |i| {
        u32::from_be_bytes(hash[i * 4..i * 4 + 4].try_into().unwrap()) as usize % (8 * len)
    })
}

pub(super) fn mask(n: usize, mut set: impl FnMut(usize) -> Result<bool>) -> Result<Bytes> {
    let mut b = vec![0; n.div_ceil(8)];
    for i in 0..n {
        if set(i)? {
            b[i / 8] |= 1 << (i % 8)
        }
    }
    Ok(Bytes(b))
}

/// One incoming comparison, through the final admission recheck.
pub struct Receiver {
    pub(super) end: super::Terminal,
    cut: Arc<Frozen>,
    common: Run,
    positives: Option<Positives>,
    heads: Run,
    seen: IdSet,
    diff: Option<Bytes>,
    digests: Option<Vec<[u8; 32]>>,
    left: u64,
    targets: Option<u64>,
    last: Option<Key>,
    previous: Option<OpId>,
    offset: u64,
    total: u64,
    rounds: u64,
    probes: u64,
    negative: bool,
    missing: bool,
    ended: bool,
}
impl Receiver {
    /// Compare group digests, seeding inferred heads before Dir.
    pub fn start(cut: Arc<Frozen>, peer: &Body) -> Result<(Self, Option<Body>)> {
        peer.check().map_err(|_| Error::Invalid)?;
        let Body::Cut { heads, digests, .. } = peer else {
            return Err(Error::Invalid);
        };
        let diff = digests
            .as_ref()
            .map(|d| mask(256, |i| Ok(cut.groups[i].0 != d[i])))
            .transpose()?;
        let mut seen = IdSet::new(&cut.pool);
        let mut common = cut.pool.run();
        let directory = cut.pool.run();
        if let Some(m) = &diff {
            for i in 0..cut.heads.len {
                let b = cut.heads.get(i)?;
                if !bit(m, b[1] as usize) {
                    seen.add(named(name(b)))?;
                    common.push(b)?;
                }
            }
        }
        let left = heads.checked_sub(common.len as u64).ok_or(Error::Invalid)?;
        Ok((
            Self {
                end: Default::default(),
                positives: Some(Positives::new(&cut.pool)),
                cut,
                common,
                heads: directory,
                seen,
                diff: diff.clone(),
                digests: digests.clone(),
                left,
                targets: None,
                last: None,
                previous: None,
                offset: 0,
                total: 0,
                rounds: 0,
                probes: 0,
                negative: false,
                missing: false,
                ended: false,
            },
            diff.map(|mask| Body::Diff { mask }),
        ))
    }

    /// Dir has no reply. Each Heads or Probe returns Have.
    pub fn answer(&mut self, b: &Body) -> Result<Option<Body>> {
        self.end.check()?;
        let result = self.try_answer(b);
        self.end.record(result)
    }
    fn try_answer(&mut self, b: &Body) -> Result<Option<Body>> {
        b.check().map_err(|_| Error::Invalid)?;
        if self.ended {
            return Err(Error::Invalid);
        }
        let (k, total, offset, ids) = match b {
            Body::Dir { targets, heads }
                if self.targets.is_none()
                    && *heads == self.left
                    && targets <= heads
                    && (*targets == 0) == (*heads == 0) =>
            {
                self.targets = Some(*targets);
                return Ok(None);
            }
            Body::Heads {
                target,
                total,
                offset,
                ids,
            } if self.targets.is_some_and(|n| n > 0) => {
                let k: Key = target.0.as_slice().try_into().unwrap();
                if self.diff.as_ref().is_some_and(|m| !bit(m, k[1] as usize))
                    || if self.offset == 0 {
                        self.last.is_some_and(|last| last >= k)
                            || *total > self.left - (self.targets.unwrap() - 1)
                    } else {
                        self.last != Some(k)
                    }
                {
                    return Err(Error::Invalid);
                }
                self.last = Some(k);
                (Some(k), *total, *offset, ids)
            }
            Body::Probe {
                round,
                total,
                offset,
                ids,
            } if *round == self.rounds
                && self.targets == Some(0)
                && self.left == 0
                && self.cut.heads.len != 0 =>
            {
                if self.offset == 0 && !std::mem::take(&mut self.negative) {
                    return Err(Error::Invalid);
                }
                self.probes = self
                    .probes
                    .checked_add(ids.len() as u64)
                    .ok_or(Error::Invalid)?;
                (None, *total, *offset, ids)
            }
            _ => return Err(Error::Invalid),
        };
        if self.offset == 0 {
            self.total = total;
            self.previous = None
        }
        let end = offset.checked_add(ids.len() as u64).ok_or(Error::Invalid)?;
        if offset != self.offset || total != self.total || end > total {
            return Err(Error::Invalid);
        }
        let mask = mask(ids.len(), |i| {
            let id = ids[i];
            if self.previous.is_some_and(|p| p >= id) || !self.seen.insert(id)? {
                return Err(Error::Invalid);
            }
            self.previous = Some(id);
            if let Some(k) = k {
                if self
                    .cut
                    .reader
                    .at_cut(|v| v.header(id))?
                    .is_some_and(|h| key(h.target) != k)
                {
                    return Err(Error::Invalid);
                }
                self.heads.push(head(k, id))?
            }
            let yes = self.cut.contains(id)?;
            if yes {
                self.positives
                    .as_mut()
                    .ok_or(Error::Invalid)?
                    .push(&self.cut, k, id)?
            } else {
                self.negative = true;
                self.missing = true
            }
            Ok(yes)
        })?;
        self.offset = end;
        if end == total {
            self.offset = 0;
            if k.is_some() {
                self.left -= total;
                *self.targets.as_mut().unwrap() -= 1
            } else {
                self.rounds += 1
            }
        }
        Ok(Some(Body::Have { mask }))
    }

    /// Verify the counted end and compute R minus the downward closure of K.
    pub fn boundary(&mut self, b: &Body) -> Result<Body> {
        self.end.check()?;
        let result = self.try_boundary(b);
        self.end.record(result)
    }
    fn try_boundary(&mut self, b: &Body) -> Result<Body> {
        if self.ended
            || self.left != 0
            || self.targets != Some(0)
            || self.offset != 0
            || *b
                != (Body::Boundary {
                    rounds: self.rounds,
                    probes: self.probes,
                })
        {
            return Err(Error::Invalid);
        }
        if let Some(d) = self.digests.take() {
            // Inferred and listed groups are each ordered but interleaved.
            let mut inferred = self.cut.pool.run();
            for i in 0..self.common.len {
                inferred.push(self.common.get(i)?)?;
            }
            let listed = std::mem::replace(&mut self.heads, self.cut.pool.run());
            self.heads = inferred.merge(listed)?;
            if self.heads.groups()?.iter().map(|p| p.0).ne(d) {
                return Err(Error::Invalid);
            }
        }
        self.ended = true;
        self.seen = IdSet::new(&self.cut.pool);
        let common = self
            .positives
            .take()
            .ok_or(Error::Invalid)?
            .finish(std::mem::replace(&mut self.common, self.cut.pool.run()))?;
        let summary = if self.missing {
            self.cut.hint(&common)?
        } else {
            Summary::Exact
        };
        Ok(Body::Hint { summary })
    }

    /// Recheck actual admission after the last page of the initial unit.
    pub fn head_gap(&self) -> Result<bool> {
        self.end.check()?;
        let result = self.try_head_gap();
        self.end.record(result)
    }
    fn try_head_gap(&self) -> Result<bool> {
        if !self.ended {
            return Err(Error::Invalid);
        }
        let mut gap = false;
        for i in 0..self.heads.len {
            let b = self.heads.get(i)?;
            match self.cut.reader.at_cut(|v| v.header(name(b)))? {
                Some(h) if key(h.target) != target(b) => return Err(Error::Invalid),
                None => gap = true,
                _ => {}
            }
        }
        Ok(gap)
    }
}

impl Frozen {
    fn hint(&self, common: &Run) -> Result<Summary> {
        let cap = 65536 * 8 / 10;
        if self.pending.len > cap {
            return Ok(Summary::Exact);
        }
        let Some(outside) = self.walk(&self.difference(common)?, cap - self.pending.len)? else {
            return Ok(Summary::Exact);
        };
        let mut salt = [0; 16];
        (store::Options::default().entropy)(&mut salt)?;
        let count = outside.len + self.pending.len;
        let mut bitmap = vec![0; (10 * count).div_ceil(8)];
        let mut mark = |id| {
            for i in positions(&salt, id, bitmap.len()) {
                bitmap[i / 8] |= 1 << (i % 8)
            }
        };
        let mut list = Vec::new();
        for i in 0..self.pending.len {
            let id = id_at(self.pending.get(i)?);
            mark(id);
            if self.pending.len <= 256 {
                list.push(id)
            }
        }
        for i in 0..outside.len {
            mark(super::source::vertex(outside.get(i)?))
        }
        let exceptions = if self.pending.len <= 256 {
            Exceptions::List(list)
        } else {
            Exceptions::Overflow
        };
        Ok(Summary::Bloom(Bloom {
            salt: Bytes(salt.to_vec()),
            count: count as u64,
            bitmap: Bytes(bitmap),
            exceptions,
        }))
    }
}
