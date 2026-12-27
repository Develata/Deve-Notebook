use std::ffi::{CStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::ffi::OsStrExt;
use std::ptr::NonNull;

use super::{READ, open_at};

struct Stream(NonNull<libc::DIR>);

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: we own exactly one successful fdopendir.
        unsafe {
            libc::closedir(self.0.as_ptr());
        }
    }
}

pub(super) fn names(dir: &File) -> io::Result<Vec<OsString>> {
    // dup would share the seek position of the open root.
    let file = open_at(dir, c".", READ | libc::O_DIRECTORY)?;
    // SAFETY: the fd is open. Only success transfers its ownership.
    let ptr = unsafe { libc::fdopendir(file.as_raw_fd()) };
    let stream = Stream(NonNull::new(ptr).ok_or_else(io::Error::last_os_error)?);
    let _ = file.into_raw_fd();
    let mut names = Vec::new();
    loop {
        // SAFETY: errno is thread-local. readdir's entry is live until
        // the next call on this stream. Read just the terminated name,
        // never assume that the whole dirent array exists.
        let name = unsafe {
            #[cfg(target_os = "macos")]
            let errno = libc::__error();
            #[cfg(target_os = "linux")]
            let errno = libc::__errno_location();
            *errno = 0;
            let entry = libc::readdir(stream.0.as_ptr());
            if entry.is_null() {
                if *errno != 0 {
                    return Err(io::Error::last_os_error());
                }
                break;
            }
            CStr::from_ptr(std::ptr::addr_of!((*entry).d_name).cast()).to_bytes()
        };
        if name != b"." && name != b".." {
            names.push(std::ffi::OsStr::from_bytes(name).to_owned());
        }
    }
    names.sort_unstable();
    Ok(names)
}
