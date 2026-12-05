//! Fault injection and counters for the persistent settlement tests.

use super::{Result, Store, StoreError};
use std::cell::Cell;

/// One-shot error injection during signed-entry settlement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettlementFault {
    /// The shared writer's insert into requests.
    RequestsInsert,
    /// Immediately before restoring the savepoint.
    BeforeRestore,
    /// Immediately after restoring the savepoint.
    AfterRestore,
    /// After staging all writes and before committing.
    BeforeCommit,
    /// After redb committed, before returning the answer.
    AfterCommit,
}

#[derive(Default)]
pub(super) struct Fault(Option<SettlementFault>);

impl Fault {
    pub(super) fn check(&mut self, point: SettlementFault) -> Result<()> {
        if self.0 == Some(point) {
            self.0 = None;
            return Err(StoreError::InjectedSettlementFault(point));
        }
        Ok(())
    }
}

thread_local! {
    static CHUNK_ACCESSES: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn chunk_access() {
    CHUNK_ACCESSES.with(|n| n.set(n.get() + 1));
}

impl Store {
    /// Schedules one error the next time this handle reaches the point.
    pub fn fail_settlement_at(&mut self, point: SettlementFault) {
        self.settlement_fault.0 = Some(point);
    }

    /// Returns and resets this thread's logical request-chunk access count.
    pub fn take_chunk_accesses() -> usize {
        CHUNK_ACCESSES.with(|n| n.replace(0))
    }

    /// Cached number of retained delivery value bytes.
    pub fn test_retained_delivery_bytes(&self) -> Result<u64> {
        self.active()?;
        Ok(self.retained_delivery_bytes)
    }
}
