//! In-process history comparison (Phase 5 §§1–6). No persistent peer cursor.
//!
//! Scratch is in memory. Each direction charges both cuts and all stages
//! against the smaller allowance. Searches and plans keep their conservative
//! reservations until dropped. Ledger membership has its own 32 MiB pool per
//! read transaction (reach/map.rs). Original frames have a separate page cap.
//!
//! At 64 MiB, capture alone fits at most 34,950 single-head documents
//! ((2^26 - 4096) / (1536 + 384)). Plan storage alone fits at most 104,851
//! missing operations ((2^26 - 4096) / 640). The joint limit is lower. Even
//! one repository chain to an empty peer fits at most 58,235 operations
//! ((2^26 - 2×4096 - 384 - 8192 - 1280 - 4096) / (512 + 640)) after both
//! captures, discovery and the plan header. These are arithmetic
//! ceilings, not measured capacity. The entire plan precedes page one.
//! If the job alone exceeds scratch, retrying cannot advance it. Implement disk
//! spilling before using this on repositories that exceed the allowance.

use deve_ledger::store::{self, DeliveryPosition, Reader, StoreError};
use deve_model::{Frontier, OpId, Target};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

mod scratch;
pub use scratch::{Block, IdSet, Scratch, Spill, Tape};
mod cut;
mod plan;
mod search;
pub use plan::{Mode, Page, Plan};
pub use search::Search;
mod suffix;
pub use cut::Cut;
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

type Result<T> = std::result::Result<T, Error>;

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

/// Conservative reservations before growth. A B-tree node can have
/// eleven keys and twelve edges. Charge a whole root per new collection,
/// then allow splits, spare vector capacity and temporary copies.
struct Budget {
    used: Arc<AtomicUsize>,
    limit: usize,
    held: usize,
}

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

impl Drop for Budget {
    fn drop(&mut self) {
        self.release(self.held);
    }
}

type Key = [u8; 33];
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

fn slot(view: &store::ReadCut<'_>, id: OpId) -> store::Result<Slot> {
    Ok(Slot {
        id,
        bytes: required(view.original(id, <[u8]>::len)?)?,
    })
}
