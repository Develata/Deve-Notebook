//! Bloom changes mode only. Packing and filtering share one ordered pass.
use super::*;
pub(super) mod exchange;
use sha2::{Digest, Sha256};

struct Bloom<'a> {
    salt: [u8; 16],
    bits: Vec<u8>,
    exceptions: Option<&'a [OpId]>,
}

fn positions(salt: [u8; 16], id: OpId, len: usize) -> impl Iterator<Item = usize> {
    let hash = Sha256::new()
        .chain_update(salt)
        .chain_update(id.0)
        .finalize();
    (0..7).map(move |i| {
        u32::from_be_bytes(hash[i * 4..i * 4 + 4].try_into().unwrap()) as usize % (8 * len)
    })
}

impl Bloom<'_> {
    fn contains(&self, id: OpId) -> bool {
        !self.bits.is_empty()
            && positions(self.salt, id, self.bits.len())
                .all(|i| self.bits[i / 8] & (1 << (i % 8)) != 0)
    }
}

impl Cut {
    fn hint(&self, common: &Frontier, budget: &mut Budget) -> Result<Option<Bloom<'_>>> {
        let Some(pending) = self.pending.as_deref() else {
            return Ok(None);
        };
        let cap = self.limits.bitmap * 8 / 10;
        let Some(outside) = self.outside(common, budget, cap - pending.len())? else {
            return Ok(None);
        };
        let size = ((pending.len() + outside.len()) * 10).div_ceil(8);
        budget.charge(size)?;
        let mut salt = [0; 16];
        (store::Options::default().entropy)(&mut salt)?;
        let mut bits = vec![0; size];
        for id in pending
            .iter()
            .copied()
            .chain(outside.into_iter().map(|(_, id)| id))
        {
            for i in positions(salt, id, size) {
                bits[i / 8] |= 1 << (i % 8);
            }
        }
        Ok(Some(Bloom {
            salt,
            bits,
            exceptions: (pending.len() <= self.limits.exceptions).then_some(pending),
        }))
    }

    /// Freeze the whole initial plan, including the empty end.
    pub fn plan<'a>(&'a self, receiver: &'a Cut) -> Result<Plan<'a>> {
        let mut search = self.compare(receiver)?;
        let hint = if search.residual.is_empty() {
            None
        } else {
            receiver.hint(&search.common, &mut search.budget)?
        };
        self.ordered(
            receiver,
            search,
            hint.as_ref().and_then(|b| b.exceptions),
            |id| hint.as_ref().map(|b| b.contains(id)),
        )
    }

    pub(super) fn ordered<'a>(
        &'a self,
        receiver: &'a Cut,
        search: Search,
        exceptions: Option<&[OpId]>,
        hit: impl Fn(OpId) -> Option<bool>,
    ) -> Result<Plan<'a>> {
        let mut budget = search.budget;
        budget.charge(4096)?;
        budget.charge(search.residual.len().saturating_mul(640))?;
        let mut plan = Plan::new(
            &self.reader,
            &receiver.reader,
            self.limits,
            self.position,
            budget,
        );
        plan.initial_heads = Some(&self.heads);
        let mut marked = BTreeSet::new();
        for chunk in search.residual.chunks(self.limits.slots) {
            let fits = self.reader.at_cut(|view| {
                for &(_, id) in chunk {
                    let op = required(view.op(id)?)?;
                    let mode = choose(
                        hit(id),
                        exceptions,
                        &mut marked,
                        id,
                        op.parents.iter().chain(op.auth_deps.iter()),
                    );
                    if receiver
                        .reader
                        .supported_versions()
                        .binary_search(&op.rules)
                        .is_err()
                    {
                        plan.skipped.insert(op.rules);
                    } else if !plan.push(mode, slot(&view, id)?) {
                        return Ok(false);
                    }
                }
                Ok(true)
            })?;
            if !fits {
                return Err(Error::Limit);
            }
        }
        Ok(plan)
    }
}

pub(super) fn choose<'a>(
    hit: Option<bool>,
    exceptions: Option<&[OpId]>,
    marked: &mut BTreeSet<OpId>,
    id: OpId,
    mut deps: impl Iterator<Item = &'a OpId>,
) -> Mode {
    if hit == Some(false) {
        marked.insert(id);
        return Mode::Direct;
    }
    if let (Some(true), Some(list)) = (hit, exceptions)
        && deps.any(|d| marked.contains(d))
    {
        marked.insert(id);
        if list.binary_search(&id).is_err() {
            return Mode::Direct;
        }
    }
    Mode::Exact
}

/// How to serve every slot on a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Ask which records are absent.
    Exact,
    /// Send all originals.
    Direct,
}

/// A single consecutive run, split at either page bound.
#[derive(Debug)]
pub struct Page {
    /// Mode common to the whole page.
    pub mode: Mode,
    /// Ordered offers.
    pub slots: Vec<Slot>,
    /// Total original bytes before any requests.
    pub bytes: usize,
}

/// Immutable offers bound to the two open ledgers.
pub struct Plan<'a> {
    source: &'a Reader,
    receiver: &'a Reader,
    limits: Limits,
    initial_heads: Option<&'a Frontier>,
    pub(super) position: DeliveryPosition,
    _budget: Budget,
    pages: Vec<Page>,
    skipped: BTreeSet<u16>,
    slots: usize,
    bytes: u64,
}

impl<'a> Plan<'a> {
    fn new(
        source: &'a Reader,
        receiver: &'a Reader,
        limits: Limits,
        position: DeliveryPosition,
        budget: Budget,
    ) -> Self {
        Self {
            source,
            receiver,
            limits,
            initial_heads: None,
            position,
            _budget: budget,
            pages: Vec::new(),
            skipped: BTreeSet::new(),
            slots: 0,
            bytes: 0,
        }
    }

    fn push(&mut self, mode: Mode, offer: Slot) -> bool {
        let limits = self.limits;
        if offer.bytes > limits.bytes {
            return false;
        }
        if self.pages.last().is_none_or(|page| {
            page.mode != mode
                || page.slots.len() == limits.slots
                || page.bytes + offer.bytes > limits.bytes
        }) {
            self.pages.push(Page {
                mode,
                slots: Vec::new(),
                bytes: 0,
            });
        }
        let page = self.pages.last_mut().unwrap();
        page.slots.push(offer);
        page.bytes += offer.bytes;
        self.slots += 1;
        self.bytes += offer.bytes as u64;
        true
    }

    /// Complete ordered offer list.
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }
    /// Total number of offers and their bytes before requests.
    pub fn totals(&self) -> (usize, u64) {
        (self.slots, self.bytes)
    }
    /// Versions filtered after marking.
    pub fn skipped(&self) -> &BTreeSet<u16> {
        &self.skipped
    }
    /// Proposed end of this plan.
    pub fn position(&self) -> DeliveryPosition {
        self.position
    }

    /// Current R, never frozen A. The ordered subset is constructed
    /// directly from the immutable page, so foreign IDs cannot enter.
    pub fn requests(&self, index: usize) -> Result<Vec<Slot>> {
        let page = self.pages.get(index).ok_or(Error::Invalid)?;
        Ok(self.receiver.at_cut(|v| {
            let mut wanted = Vec::with_capacity(page.slots.len());
            for &slot in &page.slots {
                if page.mode == Mode::Direct || v.record_state(slot.id)?.is_none() {
                    wanted.push(slot)
                }
            }
            Ok(wanted)
        })?)
    }
}

#[cfg(test)]
mod tests;
