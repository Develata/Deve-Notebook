//! The system calls under trial, as thin as they can be.

use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

fn c(path: &Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).expect("a path has no NUL")
}

fn check(result: i64) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `ENOENT` and the like, which say more in a table than a sentence does.
pub fn errno_name(error: &io::Error) -> String {
    let Some(code) = error.raw_os_error() else {
        return error.to_string();
    };
    let name = match code {
        libc::EPERM => "EPERM",
        libc::ENOENT => "ENOENT",
        libc::EACCES => "EACCES",
        libc::EEXIST => "EEXIST",
        libc::EXDEV => "EXDEV",
        libc::ENOTDIR => "ENOTDIR",
        libc::EISDIR => "EISDIR",
        libc::EINVAL => "EINVAL",
        libc::EROFS => "EROFS",
        libc::ENAMETOOLONG => "ENAMETOOLONG",
        libc::ENOSYS => "ENOSYS",
        libc::EILSEQ => "EILSEQ",
        libc::EBUSY => "EBUSY",
        libc::EAGAIN => "EAGAIN",
        libc::ENOTEMPTY => "ENOTEMPTY",
        libc::ENOSPC => "ENOSPC",
        libc::ELOOP => "ELOOP",
        _ if code == libc::ENOTSUP || code == libc::EOPNOTSUPP => "ENOTSUP",
        _ => return format!("errno {code}"),
    };
    name.to_owned()
}

#[cfg(target_os = "macos")]
fn rename_flags(from: &Path, to: &Path, flags: u32) -> io::Result<()> {
    let (from, to) = (c(from), c(to));
    // SAFETY: both strings are NUL-terminated and live through the call.
    check(i64::from(unsafe {
        libc::renamex_np(from.as_ptr(), to.as_ptr(), flags)
    }))
}

#[cfg(target_os = "linux")]
fn rename_flags(from: &Path, to: &Path, flags: u32) -> io::Result<()> {
    let (from, to) = (c(from), c(to));
    // SAFETY: both strings are NUL-terminated and live through the call.
    check(unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            flags,
        )
    })
}

/// Exchange two names in one step.
pub fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let flag = libc::RENAME_SWAP;
    #[cfg(target_os = "linux")]
    let flag = libc::RENAME_EXCHANGE;
    rename_flags(a, b, flag)
}

/// Rename, but refuse an existing target.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let flag = libc::RENAME_EXCL;
    #[cfg(target_os = "linux")]
    let flag = libc::RENAME_NOREPLACE;
    rename_flags(from, to, flag)
}

#[cfg(target_os = "macos")]
pub fn set_xattr(path: &Path, name: &CStr, value: &[u8]) -> io::Result<()> {
    let path = c(path);
    // SAFETY: the pointers and the length describe live buffers.
    check(i64::from(unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    }))
}

#[cfg(target_os = "linux")]
pub fn set_xattr(path: &Path, name: &CStr, value: &[u8]) -> io::Result<()> {
    let path = c(path);
    // SAFETY: the pointers and the length describe live buffers.
    check(i64::from(unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    }))
}

pub fn has_xattr(path: &Path, name: &CStr) -> bool {
    let path = c(path);
    // SAFETY: a null buffer of length 0 asks for the size only.
    let size = unsafe {
        #[cfg(target_os = "macos")]
        {
            libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0, 0, 0)
        }
        #[cfg(target_os = "linux")]
        {
            libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0)
        }
    };
    size >= 0
}

/// Make a file immutable, or undo it (macOS only).
#[cfg(target_os = "macos")]
pub fn set_immutable(path: &Path, on: bool) -> io::Result<()> {
    let path = c(path);
    // SAFETY: the string is NUL-terminated and lives through the call.
    check(i64::from(unsafe {
        libc::chflags(path.as_ptr(), if on { libc::UF_IMMUTABLE } else { 0 })
    }))
}

/// Does the system say that nobody else has this file open?
///
/// Linux: a write lease is granted only if no other descriptor for the file exists
/// (`fcntl(2)`, F_SETLEASE).
#[cfg(target_os = "linux")]
pub fn others_have_it_open(path: &Path) -> io::Result<bool> {
    let file = std::fs::File::open(path)?;
    let fd = file.as_raw_fd();
    // SAFETY: `fd` is open for the whole block; F_SETLEASE takes an integer.
    let taken = unsafe { libc::fcntl(fd, libc::F_SETLEASE, libc::F_WRLCK) };
    if taken == 0 {
        // SAFETY: as above.
        unsafe { libc::fcntl(fd, libc::F_SETLEASE, libc::F_UNLCK) };
        return Ok(false);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::EAGAIN) {
        Ok(true)
    } else {
        Err(error)
    }
}

/// macOS: `libproc` walks the processes this user may inspect.
#[cfg(target_os = "macos")]
pub fn others_have_it_open(path: &Path) -> io::Result<bool> {
    unsafe extern "C" {
        fn proc_listpidspath(
            kind: u32,
            info: u32,
            path: *const libc::c_char,
            flags: u32,
            buffer: *mut libc::c_void,
            size: libc::c_int,
        ) -> libc::c_int;
    }
    const PROC_ALL_PIDS: u32 = 1;
    let path = c(path);
    let mut pids = vec![0_i32; 8192];
    let bytes = i32::try_from(pids.len() * 4).expect("small");
    // SAFETY: the buffer is `bytes` long and lives through the call.
    let got = unsafe {
        proc_listpidspath(
            PROC_ALL_PIDS,
            0,
            path.as_ptr(),
            0,
            pids.as_mut_ptr().cast(),
            bytes,
        )
    };
    if got < 0 {
        return Err(io::Error::last_os_error());
    }
    let me = i32::try_from(std::process::id()).expect("a pid fits");
    pids.truncate(usize::try_from(got).expect("not negative") / 4);
    Ok(pids.iter().any(|pid| *pid != me && *pid != 0))
}

/// A shared mapping of a file's first bytes, to write through after the
/// descriptor is closed.
pub struct Mapping {
    at: *mut libc::c_void,
    len: usize,
}

impl Mapping {
    pub fn new(file: &std::fs::File, len: usize) -> io::Result<Self> {
        // SAFETY: a fresh mapping at an address the kernel chooses.
        let at = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if at == libc::MAP_FAILED {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self { at, len })
        }
    }

    pub fn write(&mut self, bytes: &[u8]) {
        assert!(bytes.len() <= self.len);
        // SAFETY: the mapping is writable and at least this long.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.at.cast(), bytes.len()) };
    }

    pub fn sync(&self) -> io::Result<()> {
        // SAFETY: the mapping is live.
        check(i64::from(unsafe {
            libc::msync(self.at, self.len, libc::MS_SYNC)
        }))
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: the mapping was made by `new` and is dropped once.
        unsafe { libc::munmap(self.at, self.len) };
    }
}
