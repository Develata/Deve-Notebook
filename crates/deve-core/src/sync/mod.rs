//! Peer comparison and transfer workers (Phase 5). The in-process oracle is test-only.
use deve_ledger::store::{self, DeliveryPosition, Reader, StoreError};
#[cfg(test)]
use deve_model::Frontier;
use deve_model::{OpId, Target};
mod follow;
mod offers;
pub use follow::Follow;
pub use offers::{Offers, want};
#[cfg(test)]
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
#[cfg(test)]
use std::sync::atomic::Ordering::Relaxed;

mod frozen;
mod receiver;
mod source;
pub use frozen::Frozen;
pub use receiver::Receiver;
pub use source::Source;
#[cfg(test)]
mod coverage;
#[cfg(test)]
mod differential;
#[cfg(test)]
mod halves;
mod scratch;
pub use scratch::{Block, IdSet, MemoryShare, Reservation, Scratch, Spill, Tape};
#[cfg(test)]
mod cut;
#[cfg(test)]
mod plan;
#[cfg(test)]
mod search;
#[cfg(test)]
pub use plan::{Mode, Page, Plan};
#[cfg(test)]
pub use search::Search;
#[cfg(test)]
mod suffix;
#[cfg(test)]
pub use cut::Cut;
#[cfg(test)]
pub use plan::exchange::{Done, States};

#[cfg(test)]
mod tests;

/// One comparison stops on exhaustion. No partial result authorizes a skip.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The original ledger error.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A local or negotiated bound was reached.
    #[error("comparison budget exhausted or original cannot fit")]
    Limit,
    /// Cut or delivery prefix lost.
    #[error("fresh comparison required")]
    Reset,
    /// Wrong repository, limits or answer.
    #[error("inconsistent exchange")]
    Invalid,
    #[error(transparent)]
    /// Entropy was unavailable.
    Io(#[from] std::io::Error),
}

// Remember the first terminal outcome even for shared read methods.
// Non-cloneable store errors reach the gate once. Later calls see a
// stopped store, never a retry against partly consumed state.
#[derive(Default)]
struct Terminal(std::sync::OnceLock<Failure>);
enum Failure {
    Store,
    Corrupt(&'static str),
    Invalid,
    Limit,
    Reset,
    Io(std::io::ErrorKind),
}
impl Terminal {
    fn check(&self) -> Result<()> {
        Err(match self.0.get() {
            None => return Ok(()),
            Some(Failure::Store) => Error::Store(StoreError::StoreStopped),
            Some(Failure::Corrupt(why)) => Error::Store(StoreError::StoreCorrupt(why)),
            Some(Failure::Invalid) => Error::Invalid,
            Some(Failure::Limit) => Error::Limit,
            Some(Failure::Reset) => Error::Reset,
            Some(Failure::Io(kind)) => Error::Io((*kind).into()),
        })
    }
    fn record<T>(&self, result: Result<T>) -> Result<T> {
        if let Err(e) = &result {
            self.0.get_or_init(|| match e {
                Error::Store(StoreError::StoreCorrupt(why)) => Failure::Corrupt(why),
                Error::Store(_) => Failure::Store,
                Error::Invalid => Failure::Invalid,
                Error::Limit => Failure::Limit,
                Error::Reset => Failure::Reset,
                Error::Io(e) => Failure::Io(e.kind()),
            });
        }
        result
    }
}

type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
/// Page and hint limits may be lowered. Scratch is a local, per-job
/// allowance until external runs are available.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Maximum slots per page.
    pub slots: usize,
    /// Maximum offered bytes per page.
    pub bytes: usize,
    /// Bitmap allowance in bytes.
    pub bitmap: usize,
    /// Maximum complete exception list length.
    pub exceptions: usize,
    /// In-memory scratch budget in bytes.
    pub scratch: usize,
}

#[cfg(test)]
impl Default for Limits {
    fn default() -> Self {
        Self {
            slots: 256,
            bytes: 2 << 20,
            bitmap: 64 << 10,
            exceptions: 256,
            scratch: 64 << 20,
        }
    }
}

#[cfg(test)]
impl Limits {
    fn budget(self) -> Result<Budget> {
        let max = Self::default();
        if !(1..=max.slots).contains(&self.slots)
            || !(1..=max.bytes).contains(&self.bytes)
            || self.bitmap > max.bitmap
            || self.exceptions > max.exceptions
        {
            return Err(Error::Limit);
        }
        Ok(Budget::new(self.scratch))
    }
}

#[cfg(test)]
/// Conservative reservations before growth. A B-tree node can have
/// eleven keys and twelve edges. Charge a whole root per new collection,
/// then allow splits, spare vector capacity and temporary copies.
struct Budget {
    used: Arc<AtomicUsize>,
    limit: usize,
    held: usize,
}

#[cfg(test)]
impl Budget {
    fn new(limit: usize) -> Self {
        Self {
            used: Arc::default(),
            limit,
            held: 0,
        }
    }

    // One source can have multiple outstanding results. The other cut
    // was captured independently, so account for its live storage here.
    fn comparison(&self, other: &Self) -> Result<Self> {
        let mut budget = Self {
            used: self.used.clone(),
            limit: self.limit.min(other.limit),
            held: 0,
        };
        if !Arc::ptr_eq(&self.used, &other.used) {
            budget.charge(other.held)?;
        }
        Ok(budget)
    }

    fn charge(&mut self, bytes: usize) -> Result<()> {
        // Only the byte count is shared, no data is published through it.
        self.used
            .fetch_update(Relaxed, Relaxed, |used| {
                used.checked_add(bytes).filter(|&n| n <= self.limit)
            })
            .map_err(|_| Error::Limit)?;
        self.held += bytes;
        Ok(())
    }

    fn release(&mut self, bytes: usize) {
        self.held -= bytes;
        self.used.fetch_sub(bytes, Relaxed);
    }
}

#[cfg(test)]
impl Drop for Budget {
    fn drop(&mut self) {
        self.release(self.held);
    }
}

type Key = [u8; 33];
#[cfg(test)]
type Covers = BTreeMap<Key, BTreeSet<OpId>>;

fn key(target: Target) -> Key {
    let mut raw = [0; 33];
    match target {
        Target::Repository => {}
        Target::Tree => raw[0] = 1,
        Target::Doc(doc) => {
            raw[0] = 2;
            raw[1..].copy_from_slice(&doc.0);
        }
    }
    raw
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// One ordered offer, before the receiver requests bodies.
pub struct Slot {
    /// Body identifier.
    pub id: OpId,
    /// Full original length including framing and signature.
    pub bytes: usize,
}

fn required<T>(value: Option<T>) -> store::Result<T> {
    value.ok_or(StoreError::StoreCorrupt("missing admitted sync input"))
}

#[cfg(test)]
fn slot(view: &store::ReadCut<'_>, id: OpId) -> store::Result<Slot> {
    Ok(Slot {
        id,
        bytes: required(view.original(id, <[u8]>::len)?)?,
    })
}
