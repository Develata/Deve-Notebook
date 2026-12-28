//! An open file can still receive a late write, even with only a mapping.
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

use super::{Disk, Hold, READ, blocked, check};

pub(in crate::folder) struct Guard {
    file: Option<File>,
    locked: bool,
    mapping: Option<*mut libc::c_void>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        // A fork on another thread can keep the open file description
        // alive until exec. Release the lock before closing our copy.
        if self.locked
            && let Some(file) = &self.file
        {
            let _ = file.unlock();
        }
        if let Some(addr) = self.mapping {
            // SAFETY: this guard owns the single successful mmap of one byte.
            unsafe {
                libc::munmap(addr, 1);
            }
        }
    }
}

// Status only. A PID is a hint for the user, never permission to
// unlink. Other accounts, mappings, aliases and process exit can all
// leave it unknown even while the lease check says busy.
#[cfg(target_os = "linux")]
fn first_holder(disk: &Disk, path: &Path) -> io::Result<Option<u32>> {
    use super::Files;
    use std::{fs, os::unix::fs::MetadataExt};
    let wanted = disk.location()?.join(path);
    let uid = fs::metadata("/proc/self")?.uid();
    let mut budget = 16_384usize;
    for process in fs::read_dir("/proc")?.take(4_096).flatten() {
        let Some(pid) = process
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if !process.metadata().is_ok_and(|m| m.uid() == uid) {
            continue;
        }
        let Ok(fds) = fs::read_dir(process.path().join("fd")) else {
            continue;
        };
        for entry in fds.take(budget).flatten() {
            budget -= 1;
            if fs::read_link(entry.path()).is_ok_and(|p| p == wanted) {
                return Ok(Some(pid));
            }
        }
        if budget == 0 {
            break;
        }
    }
    Ok(None)
}

#[cfg(target_os = "macos")]
fn first_holder(disk: &Disk, path: &Path) -> io::Result<Option<u32>> {
    query(disk, path).map(|(_, pid)| pid)
}

impl Disk {
    pub(in crate::folder) fn holder(&self, path: &Path) -> Option<u32> {
        first_holder(self, path).ok().flatten()
    }
}

#[cfg(test)]
#[test]
fn dropping_the_guard_releases_the_lock_even_with_a_duplicate() {
    let dir = tempfile::tempdir().unwrap();
    let disk = Disk::open(dir.path()).unwrap();
    let path = Path::new("lock");
    for how in [Hold::NewLock, Hold::Lock] {
        let guard = hold(&disk, path, how).unwrap();
        let duplicate = guard.file.as_ref().unwrap().try_clone().unwrap();
        assert!(hold(&disk, path, Hold::Lock).is_err());
        drop(guard);
        let _again = hold(&disk, path, Hold::Lock).unwrap();
        drop(duplicate);
    }
}

#[cfg(test)]
#[test]
fn the_pid_for_status_is_only_a_hint() {
    use std::fs::{File, Permissions};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = Path::new("visible");
    let file = File::create(dir.path().join(path)).unwrap();
    file.set_permissions(Permissions::from_mode(0o600)).unwrap();
    let disk = Disk::open(dir.path()).unwrap();
    // libproc can skip our process when another test closes a lower
    // descriptor during enumeration. Keep the holder's fd table still.
    // cat waits on its input pipe with the file open as stdout.
    use std::process::{Command, Stdio};
    let mut holder = Command::new("cat")
        .stdin(Stdio::piped())
        .stdout(file)
        .spawn()
        .unwrap();
    let found = disk.holder(path);
    // wait closes the only writer of the input pipe before reaping.
    assert!(holder.wait().unwrap().success());
    assert_eq!(found, Some(holder.id()));
    assert_eq!(disk.holder(path), None);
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
    let locked = matches!(how, Hold::Lock | Hold::NewLock);
    if locked {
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
        // probe does not touch the byte. Only the controlled late-write test
        // accesses it. Drop unmaps this exact region.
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
            file: None,
            locked: false,
            mapping: Some(addr),
        });
    }
    Ok(Guard {
        file: Some(file),
        locked,
        mapping: None,
    })
}

#[cfg(target_os = "linux")]
pub(super) fn open(disk: &Disk, path: &Path) -> io::Result<bool> {
    with_lease(disk, path, |_| {})
}

// Linux UAPI (asm-generic/fcntl.h). libc exposes the lease calls but
// does not export this flag on x86_64 or aarch64.
#[cfg(target_os = "linux")]
const F_SETSIG: libc::c_int = 10;

#[cfg(target_os = "linux")]
fn with_lease(disk: &Disk, path: &Path, during: impl FnOnce(libc::c_int)) -> io::Result<bool> {
    let (file, _) = disk.regular(path, READ)?;
    let fd = file.as_raw_fd();
    // A competing opener can break even this short lease. Default SIGIO
    // terminates the process. Change only this descriptor's notification.
    // SAFETY: fd is live and both fcntl commands take integer arguments.
    unsafe {
        check(libc::fcntl(fd, F_SETSIG, libc::SIGURG))?;
        if libc::fcntl(fd, libc::F_SETLEASE, libc::F_WRLCK) == 0 {
            during(fd);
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

#[cfg(all(test, target_os = "linux"))]
#[test]
fn competing_open_during_lease_survives() {
    use super::Files;
    const CHILD: &str = "DEVE_FOLDER_LEASE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let child = std::process::Command::new("timeout")
            .args(["-k", "2s", "20s"])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "folder::files::unix::held::competing_open_during_lease_survives",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "lease child {child:?}"
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let disk = Disk::open(tmp.path()).unwrap();
    let name = Path::new("lease.md");
    disk.create(name, b"x", 0o600, None).unwrap();
    let mut entered = false;
    let busy = with_lease(&disk, name, |fd| {
        entered = true;
        // A separate open description with O_NONBLOCK initiates the
        // break immediately, while the writer still holds the lease.
        let e = disk.read(name, 1).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
        // SAFETY: fd is the live leased descriptor, F_GETSIG takes no arg.
        assert_eq!(unsafe { libc::fcntl(fd, 11) }, libc::SIGURG);
    })
    .unwrap();
    assert!(entered && !busy);
    assert_eq!(disk.read(name, 1).unwrap().1, b"x");
}

// A successful process lookup only speaks for the current user's
// processes. An ACL could give write access independently of the mode.
#[cfg(target_os = "macos")]
fn private_writer(disk: &Disk, path: &Path) -> io::Result<super::Stat> {
    use std::ffi::c_void;
    unsafe extern "C" {
        fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut c_void;
        fn acl_free(acl: *mut c_void) -> libc::c_int;
    }
    let (file, stat) = disk.regular(path, READ)?;
    if !stat.ours || stat.mode & 0o022 != 0 {
        return Err(blocked());
    }
    // SAFETY: the descriptor is live. An extended ACL returned by
    // Darwin is owned by the caller and released once, before libproc.
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), 0x100) };
    if !acl.is_null() {
        // SAFETY: non-null pointer returned by acl_get_fd_np above.
        unsafe { acl_free(acl) };
        return Err(blocked());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(libc::ENOENT) {
        return Err(error);
    }
    Ok(stat)
}

#[cfg(target_os = "macos")]
pub(super) fn open(disk: &Disk, path: &Path) -> io::Result<bool> {
    query(disk, path).map(|(any, _)| any)
}

#[cfg(target_os = "macos")]
fn query(disk: &Disk, path: &Path) -> io::Result<(bool, Option<u32>)> {
    use super::Files;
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
    let before = private_writer(disk, path)?;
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
    let any = occupied(|| {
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
        Ok(size > 0)
    })?;
    if before != disk.stat(path)? {
        return Err(blocked());
    }
    let pid = any
        .then(|| u32::try_from(pids[0]).ok())
        .flatten()
        .filter(|pid| *pid != 0);
    Ok((any, pid))
}

#[cfg(target_os = "macos")]
fn occupied(mut query: impl FnMut() -> io::Result<bool>) -> io::Result<bool> {
    // Closing an unrelated descriptor can make libproc skip a process.
    // Confirm an empty result for the quiet period. This still cannot
    // authorize unlink by itself. Darwin checks again at removal.
    Ok(query()? || query()?)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn one_empty_process_list_is_not_a_release() {
    for steps in [[false, true], [false, false], [true, false]] {
        let mut it = steps.into_iter();
        let held = occupied(|| Ok(it.next().expect("unbounded process scans"))).unwrap();
        assert_eq!(held, steps.contains(&true));
        assert_eq!(it.len(), usize::from(steps[0]));
    }
    assert!(occupied(|| Err(blocked())).is_err());
}

#[cfg(test)]
impl Guard {
    /// Simulate a save through the still-live mapping after a rename.
    pub(in crate::folder) fn write_first(&mut self, byte: u8) -> io::Result<()> {
        let addr = self.mapping.expect("a mapped nonempty test file");
        // SAFETY: hold mapped the first byte shared and writable. This
        // test owns the mapping, never truncates the backing file, and
        // keeps the guard alive until the synchronous flush completes.
        unsafe {
            addr.cast::<u8>().write_volatile(byte);
            check(libc::msync(addr, 1, libc::MS_SYNC))
        }
    }
}
