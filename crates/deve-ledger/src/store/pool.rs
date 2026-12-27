//! Transaction-local accounting for S1 pending_frames. Only a successful
//! commit publishes the trial. A restored request discards all its wakes.
use super::{
    Result, Store, StoreError, bytes,
    disk::{Key, Rows, Tab, Value},
};
use redb::ReadableTable;

/// All parked, held and terminally rejected originals, or a bound on them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Pending {
    /// Number of frames.
    pub rows: u64,
    /// Framed bytes without S1's value version.
    pub bytes: u64,
}

#[derive(Clone, Default)]
pub(super) struct Pool {
    pub usage: Pending,
}

impl Pool {
    pub fn scan<T: ReadableTable<Key, Value>>(rows: &Rows<T>) -> Result<Self> {
        let mut pool = Self::default();
        for entry in rows[Tab::Pending].iter()? {
            let (_, value) = entry?;
            pool.add(bytes::payload(value.value())?.len())?;
        }
        Ok(pool)
    }
    pub fn add(&mut self, len: usize) -> Result<()> {
        self.usage.rows = self
            .usage
            .rows
            .checked_add(1)
            .ok_or(StoreError::CounterOverflow)?;
        self.usage.bytes = self
            .usage
            .bytes
            .checked_add(len as u64)
            .ok_or(StoreError::CounterOverflow)?;
        Ok(())
    }
    pub fn remove(&mut self, len: usize) -> Result<()> {
        let missing = || StoreError::StoreCorrupt("pending count");
        self.usage.rows = self.usage.rows.checked_sub(1).ok_or_else(missing)?;
        self.usage.bytes = self
            .usage
            .bytes
            .checked_sub(len as u64)
            .ok_or_else(missing)?;
        Ok(())
    }
}
impl Store {
    /// Occupancy at the last committed writer boundary.
    pub fn pending_usage(&self) -> Result<Pending> {
        self.active()?;
        Ok(self.pool.usage)
    }
    pub(super) fn publish_pool(&mut self, pool: Pool) {
        self.pool = pool;
    }
}
