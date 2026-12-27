//! Cross-process serialization of root key derivations (P4 §A.4).

use std::ffi::{CStr, OsStr};
#[cfg(feature = "owner")]
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr;
#[cfg(feature = "owner")]
use std::time::Instant;

use crate::key_file::uid;
#[cfg(feature = "owner")]
use crate::key_file::{Directory, sync_parent};

/// The exclusive lock for a root-key derivation. Dropping it releases the lock.
#[cfg(feature = "owner")]
pub(crate) struct UnlockLock {
    _file: File,
}

#[cfg(feature = "owner")]
impl UnlockLock {
    /// Waits for it no longer than until then.
    pub(crate) fn acquire(until: Option<Instant>) -> io::Result<Self> {
        #[cfg(not(test))]
        let root = account_home()?.join(".deve");
        #[cfg(test)]
        let root = crate::test_support::state_root();

        let directory = Directory::open_or_create_private(&root)?;
        // The root may be new, or its creator may have died before this (S2 §1.8, r5).
        sync_parent(&root)?;
        let file = directory.lock(c"unlock.lock", until)?;
        Ok(Self { _file: file })
    }
}

// The OS account record, so that repository paths and changes to HOME or
// XDG_STATE_HOME cannot split the lock (P7, "The state root and the places").
pub(crate) fn account_home() -> io::Result<PathBuf> {
    #[cfg(test)]
    crate::test_support::checkpoint("account");
    let mut buffer = vec![0_u8; 1024];
    loop {
        let mut account = MaybeUninit::<libc::passwd>::uninit();
        let mut result = ptr::null_mut();
        // SAFETY: getpwuid_r writes to account and result using the supplied
        // buffer. On success a non-null result owns no separate allocation.
        #[allow(unsafe_code)]
        let status = unsafe {
            libc::getpwuid_r(
                uid(),
                account.as_mut_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut result,
            )
        };
        if status == libc::ERANGE && buffer.len() < 1024 * 1024 {
            buffer.resize(buffer.len() * 2, 0);
            continue;
        }
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status));
        }
        if result.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no OS account for current UID",
            ));
        }
        // SAFETY: successful getpwuid_r supplied a live account in the output.
        // pw_dir is a C string in the buffer and is copied before it is dropped.
        #[allow(unsafe_code)]
        let home = unsafe {
            let path = (*result).pw_dir;
            if path.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "OS account has no home",
                ));
            }
            PathBuf::from(OsStr::from_bytes(CStr::from_ptr(path).to_bytes()))
        };
        if !home.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "OS account home is not absolute",
            ));
        }
        return Ok(home);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn os_account_home_is_absolute() {
        assert!(super::account_home().unwrap().is_absolute());
    }

    #[cfg(feature = "owner")]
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
