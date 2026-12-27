//! In-process history comparison (Phase 5 §§1–6). No persistent peer cursor.

use deve_ledger::store::{self, DeliveryPosition, Reader, StoreError};
use deve_model::{Frontier, OpId, Target};
use std::collections::{BTreeMap, BTreeSet};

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
        Ok(Budget(self.scratch))
    }
}

/// Conservative reservations before growth. A B-tree node can have
/// eleven keys and twelve edges. Charge a whole root per new collection,
/// then allow splits, spare vector capacity and temporary copies.
#[derive(Clone, Copy)]
struct Budget(usize);
impl Budget {
    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.0 = self.0.checked_sub(bytes).ok_or(Error::Limit)?;
        Ok(())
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
