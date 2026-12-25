//! A read may stop the store while a write is finishing.

use super::guard::Failure;
use super::{ErrorClass, Result, StoreError};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct Stop {
    stopped: AtomicBool,
    // redb can discard an early write error and return PreviousIo later.
    // Record the actual failure before releasing the backend's lock.
    pub(super) disk: OnceLock<Failure>,
    // Unit tests distinguish a discarded success from an early read error.
    #[cfg(all(test, feature = "testkit"))]
    pub(super) discarded_read: AtomicBool,
}

impl Stop {
    pub(super) fn active(&self) -> Result<()> {
        if self.stopped.load(Ordering::Acquire) || self.disk.get().is_some() {
            return Err(StoreError::StoreStopped);
        }
        Ok(())
    }

    pub(super) fn set_if(&self, stop: bool) {
        if stop {
            self.stopped.store(true, Ordering::Release);
        }
    }

    /// A caller already admitted may reach a cached page after a disk
    /// failure. Do not turn a suppressed error into a successful answer.
    /// Keep a concrete earlier error (e.g. before undoing a failed trial).
    pub(super) fn checked<T>(&self, result: Result<T>) -> Result<T> {
        match (self.disk.get(), &result) {
            (
                Some(first),
                Ok(_)
                | Err(
                    StoreError::StoreStopped
                    | StoreError::Redb(
                        redb::Error::Io(_)
                        | redb::Error::PreviousIo
                        | redb::Error::TransactionPoisoned,
                    )
                    | StoreError::Commit(
                        redb::CommitError::TransactionPoisoned
                        | redb::CommitError::Storage(redb::StorageError::PreviousIo),
                    ),
                ),
            ) => Err(first.store()),
            _ => result,
        }
    }

    pub(super) fn read_result<T>(&self, result: Result<T>) -> Result<T> {
        #[cfg(all(test, feature = "testkit"))]
        let success = result.is_ok();
        let result = self.checked(result);
        #[cfg(all(test, feature = "testkit"))]
        if success && result.is_err() {
            self.discarded_read.store(true, Ordering::Relaxed);
        }
        self.set_if(matches!(&result, Err(error) if error.class() == ErrorClass::Corrupt));
        result
    }
}
