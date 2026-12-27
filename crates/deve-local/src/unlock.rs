//! Cross-process serialization of root key derivations (P4 §A.4).

use std::ffi::{CStr, OsStr};
use std::io;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr;

use crate::key_file::uid;

// The OS account record, so that repository paths and changes to HOME or
// XDG_STATE_HOME cannot split the lock (P7, "The state root and the places").
pub(crate) fn account_home() -> io::Result<PathBuf> {
    #[cfg(any(test, feature = "testkit"))]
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
}
