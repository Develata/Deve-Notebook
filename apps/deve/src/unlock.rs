//! Cross-process serialization of root key unlocks (P4 §A.4).

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use crate::key_file::uid;

/// The exclusive lock for a root-key derivation. Dropping it releases the lock.
pub struct UnlockLock {
    _file: File,
}

impl UnlockLock {
    /// Wait for the machine's unlock lock. All contenders must use the same
    /// caller-controlled path and leave the lock file in place.
    pub fn acquire(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.uid() != uid() || metadata.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the unlock lock must be a private regular file owned by the current UID",
            ));
        }
        file.lock()?;
        Ok(Self { _file: file })
    }
}
