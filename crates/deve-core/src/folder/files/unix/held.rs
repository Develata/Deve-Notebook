//! An open file can still receive a late write, even with only a mapping.
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

use super::{Disk, Hold, READ, blocked, check};

pub(in crate::folder) struct Guard {
    _file: Option<File>,
    mapping: Option<*mut libc::c_void>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(addr) = self.mapping {
            // SAFETY: this guard owns the single successful mmap of one byte.
            unsafe {
                libc::munmap(addr, 1);
            }
        }
    }
}

pub(super) fn hold(disk: &Disk, path: &Path, how: Hold) -> io::Result<Guard> {
    let flags = match how {
        Hold::Mapping => libc::O_RDWR,
        Hold::Descriptor => READ,
        Hold::NewLock | Hold::Lock => {
            let mut flags = libc::O_RDWR;
            if how == Hold::NewLock {
                flags |= libc::O_CREAT | libc::O_EXCL;
            }
            #[cfg(target_os = "macos")]
            {
                flags |= libc::O_EXLOCK;
            }
            flags
        }
    };
    let (file, s) = disk.regular(path, flags)?;
    if matches!(how, Hold::Lock | Hold::NewLock) {
        if s.links != 1 || !s.ours {
            return Err(blocked());
        }
        // Linux has no O_EXLOCK. Use a fresh exclusive create in the
        // same Files call. A contending handle never waits.
        #[cfg(target_os = "linux")]
        // SAFETY: flock takes the open file and integer flags.
        check(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) })?;
    }
    if how == Hold::Mapping {
        if s.size == 0 {
            return Err(super::invalid());
        }
        // SAFETY: the kernel chooses an address for a nonempty file. The
        // pointer is never dereferenced. Drop unmaps this exact region.
        let addr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                1,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if addr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        // The trial must test a mapping *without* a descriptor.
        return Ok(Guard {
            _file: None,
            mapping: Some(addr),
        });
    }
    Ok(Guard {
        _file: Some(file),
        mapping: None,
    })
}

#[cfg(target_os = "linux")]
pub(super) fn open(disk: &Disk, path: &Path) -> io::Result<bool> {
    let (file, _) = disk.regular(path, READ)?;
    let fd = file.as_raw_fd();
    // SAFETY: an open fd, F_SETLEASE takes an int. No lease survives
    // this check, even on error (the descriptor closes).
    unsafe {
        if libc::fcntl(fd, libc::F_SETLEASE, libc::F_WRLCK) == 0 {
            check(libc::fcntl(fd, libc::F_SETLEASE, libc::F_UNLCK))?;
            return Ok(false);
        }
    }
    let e = io::Error::last_os_error();
    if e.kind() == io::ErrorKind::WouldBlock {
        Ok(true)
    } else {
        Err(e)
    }
}

#[cfg(target_os = "macos")]
pub(super) fn open(disk: &Disk, path: &Path) -> io::Result<bool> {
    use super::{Files, Kind};
    use std::ffi::{CStr, CString};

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

    // libproc only accepts an absolute path. Resolve the open parent,
    // not a link through a user-supplied prefix. The host itself must
    // have closed this file by now. A positive answer includes us.
    let before = disk.stat(path)?;
    if before.kind != Kind::File || !before.ours {
        return Err(blocked());
    }
    let (parent, name) = disk.parent(path)?;
    let mut dir = [0u8; libc::PATH_MAX as usize];
    // SAFETY: F_GETPATH writes a NUL-terminated path of at most PATH_MAX.
    check(unsafe { libc::fcntl(parent.as_raw_fd(), libc::F_GETPATH, dir.as_mut_ptr()) })?;
    let mut full = CStr::from_bytes_until_nul(&dir)
        .map_err(|_| blocked())?
        .to_bytes()
        .to_vec();
    full.push(b'/');
    full.extend_from_slice(name.to_bytes());
    let whole = CString::new(full).map_err(|_| blocked())?;
    let mut pids = [0i32; 64];
    // SAFETY: PROC_ALL_PIDS (1), a terminated path, and a writable
    // buffer of the indicated size. We only need to know if it is empty.
    let size = unsafe {
        proc_listpidspath(
            1,
            0,
            whole.as_ptr(),
            0,
            pids.as_mut_ptr().cast(),
            std::mem::size_of_val(&pids) as i32,
        )
    };
    check(size)?;
    if before != disk.stat(path)? {
        return Err(blocked());
    }
    Ok(size > 0)
}
