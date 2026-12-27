//! Cross-process serialization of root key derivations (P4 §A.4).

use crate::key_file::Publish;
use deve_local::key_file::{Directory, sync_parent};
use std::{fs::File, io, time::Instant};

/// The exclusive lock for a root-key derivation. Dropping it releases the lock.
pub(crate) struct UnlockLock {
    _file: File,
}

impl UnlockLock {
    /// Waits for it no longer than until then.
    pub(crate) fn acquire(until: Option<Instant>) -> io::Result<Self> {
        #[cfg(not(test))]
        let root = deve_local::state::default_root()?;
        #[cfg(test)]
        let root = crate::test_support::state_root();

        let directory = Directory::open_or_create_private(&root)?;
        // The root may be new, or its creator may have died before this (S2 §1.8, r5).
        sync_parent(&root)?;
        let file = directory.lock(c"unlock.lock", until)?;
        Ok(Self { _file: file })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_state_root_is_durable_before_its_lock_is_used() {
        for _ in 0..2 {
            let stages = crate::test_support::traced(|| {
                super::UnlockLock::acquire(None).unwrap();
            });
            assert_eq!(stages, ["parent-synced"]);
        }
    }
}
