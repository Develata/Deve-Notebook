//! Rooted, descriptor-relative Unix adapter. Never ask the OS to
//! interpret a multi-component string below the open root.
mod held;
mod listing;
mod stat;

use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use super::{FileId, Files, Fingerprint, Hold, Kind, Move, Stat, Time};

pub(in crate::folder) struct Disk {
    root: File,
    stopping: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    location: PathBuf,
    volume: stat::Volume,
    id: FileId,
}

const READ: i32 = libc::O_RDONLY | libc::O_NONBLOCK;

fn check(ret: i32) -> io::Result<()> {
    if ret == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidInput.into()
}

fn blocked() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "path blocked")
}

fn component(name: &OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes()).map_err(|_| invalid())
}

fn open_at(dir: &File, name: &CStr, flags: i32) -> io::Result<File> {
    // SAFETY: name is a single terminated component. dir remains open.
    // O_CREAT takes a mode promoted to unsigned int. The returned fd is new.
    unsafe {
        let fd = libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o600u32,
        );
        check(fd)?;
        Ok(File::from_raw_fd(fd))
    }
}

#[cfg(test)]
impl Disk {
    pub(super) fn discard(&self, path: &Path, len: u64) -> io::Result<()> {
        let (file, s) = self.regular(path, libc::O_WRONLY)?;
        if s.links != 1 {
            return Err(blocked());
        }
        file.set_len(len)
    }
}

impl Disk {
    pub(in crate::folder) fn open(location: &Path) -> io::Result<Self> {
        let root = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(location)?;
        let (volume, attr) = stat::of(&root)?;
        Ok(Self {
            root,
            stopping: None,
            location: location.to_owned(),
            volume,
            id: attr.id,
        })
    }

    fn here(&self, (volume, attr): (stat::Volume, Stat)) -> io::Result<Stat> {
        if volume != self.volume {
            Err(blocked())
        } else {
            Ok(attr)
        }
    }

    pub(in crate::folder) fn fragment(
        &self,
        path: &Path,
        offset: u64,
        max: usize,
    ) -> io::Result<(Stat, Vec<u8>)> {
        use std::os::unix::fs::FileExt;
        let (file, before) = self.regular(path, READ)?;
        if offset > before.size || max == 0 || max > 65536 {
            return Err(invalid());
        }
        let mut data = vec![0; (before.size - offset).min(max as u64) as usize];
        file.read_exact_at(&mut data, offset)?;
        self.stable(&file, path, before, before.size)?;
        Ok((before, data))
    }

    fn stable(&self, file: &File, path: &Path, before: Stat, count: u64) -> io::Result<()> {
        if count != before.size
            || self.here(stat::of(file)?)? != before
            || self.stat(path)? != before
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "file changed while reading",
            ));
        }
        Ok(())
    }

    fn space(&self) -> io::Result<libc::statfs> {
        self.running()?;
        let mut out = std::mem::MaybeUninit::uninit();
        // SAFETY: fstatfs writes out on success, root is a live descriptor.
        unsafe {
            check(libc::fstatfs(self.root.as_raw_fd(), out.as_mut_ptr()))?;
            Ok(out.assume_init())
        }
    }

    pub(in crate::folder) fn until(
        mut self,
        flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        self.stopping = Some(flag);
        self
    }

    // A drain need not wait for a call already in the kernel. Once
    // it returns, leave the next file step to normal crash recovery.
    fn running(&self) -> io::Result<()> {
        if self
            .stopping
            .as_ref()
            .is_some_and(|stop| stop.load(std::sync::atomic::Ordering::Acquire))
        {
            return Err(io::Error::other("folder stopped"));
        }
        Ok(())
    }

    fn directory(&self, path: &Path) -> io::Result<File> {
        self.running()?;
        let mut parent = self.root.try_clone()?;
        for part in path.components() {
            let Component::Normal(name) = part else {
                return Err(invalid());
            };
            parent = open_at(&parent, &component(name)?, READ | libc::O_DIRECTORY)?;
            self.here(stat::of(&parent)?)?;
        }
        Ok(parent)
    }

    fn private_parent(&self, path: &Path, dir: bool) -> io::Result<(File, CString)> {
        let mut components = path.components();
        let Some(Component::Normal(first)) = components.next() else {
            return Err(invalid());
        };
        let temporary = first.as_bytes().strip_prefix(b".deve-").is_some_and(|hex| {
            hex.len() == 32
                && hex
                    .iter()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        });
        if first != ".deve" && !temporary || components.next().is_none() && !(temporary && dir) {
            return Err(invalid());
        }
        self.parent(path)
    }
    fn unlink(&self, path: &Path, flags: i32) -> io::Result<()> {
        let (parent, name) = self.private_parent(path, flags == libc::AT_REMOVEDIR)?;
        // SAFETY: parent and the single name are live through the call.
        check(unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) })
    }

    fn parent(&self, path: &Path) -> io::Result<(File, CString)> {
        let name = path.file_name().ok_or_else(invalid)?;
        Ok((
            self.directory(path.parent().ok_or_else(invalid)?)?,
            component(name)?,
        ))
    }

    fn regular(&self, path: &Path, flags: i32) -> io::Result<(File, Stat)> {
        let (dir, name) = self.parent(path)?;
        if flags & libc::O_EXCL == 0 && self.here(stat::at(&dir, &name)?)?.kind != Kind::File {
            return Err(blocked());
        }
        let file = open_at(&dir, &name, flags | libc::O_NONBLOCK)?;
        let attr = self.here(stat::of(&file)?)?;
        if attr.kind != Kind::File {
            return Err(blocked());
        }
        Ok((file, attr))
    }
}

impl Files for Disk {
    type Guard = held::Guard;

    fn token(&self) -> io::Result<[u8; 16]> {
        let mut id = [0; 16];
        (deve_ledger::store::Options::default().entropy)(&mut id)?;
        Ok(id)
    }
    fn location(&self) -> io::Result<PathBuf> {
        let path = self.location.canonicalize()?;
        if !self.root_here()? {
            return Err(blocked());
        }
        Ok(path)
    }
    fn nested(&self) -> io::Result<bool> {
        let path = self.location()?;
        for parent in path.ancestors().skip(1) {
            match std::fs::symlink_metadata(parent.join(".deve/folder.json")) {
                Ok(_) => return Ok(true),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(false)
    }
    fn store_space(&self, store: &Path) -> io::Result<(bool, u64)> {
        use std::os::unix::fs::MetadataExt;
        #[cfg(feature = "testkit")]
        if crate::folder::probe::at("StoreSpace").is_err() {
            return Ok((true, 0));
        }
        let other = Self::open(store)?;
        Ok((
            self.root.metadata()?.dev() == other.root.metadata()?.dev(),
            other.free()?,
        ))
    }
    fn ignore_sync(&self, admin: &Path) -> io::Result<()> {
        let dir = self.directory(admin)?;
        let fd = dir.as_raw_fd();
        // Dropbox's two macOS clients check different marks. Some
        // filesystems support neither. Attach can proceed either way.
        // SAFETY: the directory, C strings and byte are live for each call.
        #[cfg(target_os = "macos")]
        unsafe {
            let mark = |name: &CStr| {
                check(libc::fsetxattr(
                    fd,
                    name.as_ptr(),
                    b"1".as_ptr().cast(),
                    1,
                    0,
                    0,
                ))
            };
            let a = mark(c"com.apple.fileprovider.ignore#P");
            let b = mark(c"com.dropbox.ignored");
            a.or(b)
        }
        #[cfg(target_os = "linux")]
        unsafe {
            check(libc::fsetxattr(
                fd,
                c"user.com.dropbox.ignored".as_ptr(),
                b"1".as_ptr().cast(),
                1,
                0,
            ))
        }
    }
    fn root_here(&self) -> io::Result<bool> {
        self.running()?;
        let now = Self::open(&self.location)?;
        // The original directory is pinned, so its inode cannot be reused.
        Ok(self.volume == now.volume && self.id.inode == now.id.inode)
    }

    fn free(&self) -> io::Result<u64> {
        let s = self.space()?;
        Ok(s.f_bavail.saturating_mul(s.f_bsize as u64))
    }

    fn filesystem(&self) -> io::Result<String> {
        let s = self.space()?;
        #[cfg(target_os = "macos")]
        {
            let bytes = s.f_fstypename.map(|b| b as u8);
            Ok(CStr::from_bytes_until_nul(&bytes)
                .map_err(|_| blocked())?
                .to_string_lossy()
                .into_owned())
        }
        #[cfg(target_os = "linux")]
        Ok(format!("{:#x}", s.f_type))
    }

    fn stat(&self, path: &Path) -> io::Result<Stat> {
        self.running()?;
        if path.as_os_str().is_empty() {
            return self.here(stat::of(&self.root)?);
        }
        let (dir, name) = self.parent(path)?;
        self.here(stat::at(&dir, &name)?)
    }

    fn list(&self, path: &Path) -> io::Result<Vec<OsString>> {
        listing::names(&self.directory(path)?)
    }

    fn fingerprint(&self, path: &Path) -> io::Result<(Stat, Fingerprint)> {
        let (file, before) = self.regular(path, READ)?;
        let bytes = Fingerprint::stream((&file).take(before.size.saturating_add(1)))?;
        self.stable(&file, path, before, bytes.len)?;
        Ok((before, bytes))
    }
    fn read(&self, path: &Path, limit: usize) -> io::Result<(Stat, Vec<u8>)> {
        let (file, before) = self.regular(path, READ)?;
        if before.size > limit as u64 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let mut bytes = Vec::with_capacity(before.size as usize);
        (&file)
            .take((limit as u64).saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.stable(&file, path, before, bytes.len() as u64)?;
        Ok((before, bytes))
    }

    fn mkdir(&self, path: &Path, mode: u32) -> io::Result<()> {
        let (dir, name) = self.parent(path)?;
        // SAFETY: the directory and component remain live.
        check(unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) })?;
        let made = open_at(&dir, &name, READ | libc::O_DIRECTORY)?;
        let stat = self.here(stat::of(&made)?)?;
        if !stat.ours {
            return Err(blocked());
        }
        if stat.mode != mode & 0o777 {
            made.set_permissions(Permissions::from_mode(mode & 0o777))?;
        }
        Ok(())
    }

    fn create(
        &self,
        path: &Path,
        bytes: &[u8],
        mode: u32,
        mtime: Option<Time>,
    ) -> io::Result<Stat> {
        let (mut file, _) = self.regular(path, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
        file.write_all(bytes)?;
        file.set_permissions(Permissions::from_mode(mode & 0o777))?;
        if let Some(time) = mtime {
            let times = [
                libc::timespec {
                    tv_sec: 0,
                    tv_nsec: libc::UTIME_OMIT,
                },
                libc::timespec {
                    tv_sec: time.seconds,
                    tv_nsec: time.nanos.into(),
                },
            ];
            // SAFETY: futimens takes two times and the descriptor stays open.
            check(unsafe { libc::futimens(file.as_raw_fd(), times.as_ptr()) })?;
        }
        self.here(stat::of(&file)?)
    }

    fn rename(&self, from: &Path, to: &Path, how: Move) -> io::Result<()> {
        if how == Move::Run
            && (to != Path::new(".deve/run") || from.parent() != Some(Path::new(".deve/new")))
        {
            return Err(invalid());
        }
        let (a, x) = self.parent(from)?;
        let (b, y) = self.parent(to)?;
        let a = a.as_raw_fd();
        let b = b.as_raw_fd();
        #[cfg(target_os = "macos")]
        {
            let flags = match how {
                Move::Exclusive => libc::RENAME_EXCL,
                Move::Exchange => libc::RENAME_SWAP,
                Move::Run => 0,
            };
            // SAFETY: both directory handles and both names remain live.
            check(unsafe { libc::renameatx_np(a, x.as_ptr(), b, y.as_ptr(), flags) })
        }
        #[cfg(target_os = "linux")]
        {
            let flags = match how {
                Move::Exclusive => libc::RENAME_NOREPLACE,
                Move::Exchange => libc::RENAME_EXCHANGE,
                Move::Run => 0,
            };
            // SAFETY: both directory handles and names stay live. Linux
            // renameat2 returns 0 or -1, also via the raw system call.
            check(unsafe {
                libc::syscall(libc::SYS_renameat2, a, x.as_ptr(), b, y.as_ptr(), flags) as i32
            })
        }
    }

    fn sync(&self, path: &Path, dir: bool) -> io::Result<()> {
        let file = if dir {
            self.directory(path)?
        } else {
            self.regular(path, READ)?.0
        };
        #[cfg(target_os = "macos")]
        // SAFETY: F_FULLFSYNC takes a live fd and no additional argument.
        return check(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) });
        #[cfg(target_os = "linux")]
        file.sync_all()
    }

    fn remove_empty(&self, path: &Path) -> io::Result<()> {
        let (parent, name) = self.parent(path)?;
        // SAFETY: parent and name are live. AT_REMOVEDIR cannot
        // unlink a regular file or follow a last-component symlink.
        check(unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) })
    }

    fn remove(&self, path: &Path, dir: bool) -> io::Result<()> {
        self.unlink(path, if dir { libc::AT_REMOVEDIR } else { 0 })
    }
    #[cfg(target_os = "macos")]
    fn remove_idle(&self, path: &Path) -> io::Result<()> {
        // Older kernels return EINVAL. Probe with actual open files
        // during attach before relying on this flag for retirement.
        const AT_NODELETEBUSY: libc::c_int = 0x4000;
        self.unlink(path, AT_NODELETEBUSY)
    }
    #[cfg(target_os = "macos")]
    fn link(&self, source: &Path, to: &Path) -> io::Result<()> {
        let (a, first) = self.private_parent(source, false)?;
        let (b, second) = self.private_parent(to, false)?;
        // SAFETY: both parents and single names are live. Flags zero
        // requests neither replacement nor following a symlink.
        check(unsafe {
            libc::linkat(
                a.as_raw_fd(),
                first.as_ptr(),
                b.as_raw_fd(),
                second.as_ptr(),
                0,
            )
        })
    }
    fn hold(&self, path: &Path, how: Hold) -> io::Result<Self::Guard> {
        held::hold(self, path, how)
    }

    fn open_elsewhere(&self, path: &Path) -> io::Result<bool> {
        held::open(self, path)
    }
}

#[cfg(test)]
#[test]
fn a_drain_prevents_the_next_rename() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let dir = tempfile::tempdir().unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let fs = Disk::open(dir.path()).unwrap().until(flag.clone());
    std::fs::write(dir.path().join("a"), b"mine").unwrap();
    fs.stat(Path::new("a")).unwrap();
    flag.store(true, Ordering::Release);
    assert!(
        fs.rename(Path::new("a"), Path::new("b"), Move::Exclusive)
            .is_err()
    );
    assert_eq!(std::fs::read(dir.path().join("a")).unwrap(), b"mine");
    assert!(!dir.path().join("b").exists());
}
