//! A read may stop the store while a write is finishing.

use super::{ErrorClass, Result, StoreError};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct Stop(AtomicBool);

impl Stop {
    pub(super) fn active(&self) -> Result<()> {
        if self.0.load(Ordering::Acquire) {
            return Err(StoreError::StoreStopped);
        }
        Ok(())
    }

    pub(super) fn set_if(&self, stop: bool) {
        if stop {
            self.0.store(true, Ordering::Release);
        }
    }

    pub(super) fn read_result<T>(&self, result: Result<T>) -> Result<T> {
        self.set_if(matches!(&result, Err(error) if error.class() == ErrorClass::Corrupt));
        result
    }
}
