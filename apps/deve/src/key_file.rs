//! Descriptor-relative Unix key-file publication.

use std::ffi::{CStr, CString};
use std::fs::{DirBuilder, File, Metadata, OpenOptions, Permissions, TryLockError};
use std::io::{self, Seek};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::ptr::NonNull;
use std::thread;
use std::time::{Duration, Instant};

/// How often a waiting process looks at a lock again. `flock` has no time limit of its own.
const POLL: Duration = Duration::from_millis(20);

/// What this module says itself, inside the `io::Error` that carries it.
#[derive(Clone, Copy, Debug, thiserror::Error)]
pub(crate) enum Refused {
    /// A key path, or the source of a restore (P4 §A.3).
    #[error("{0}")]
    Path(&'static str),
    /// The time was over before a lock was free, or before a file got its name.
    #[error("the time ran out")]
    Time,
}

impl Refused {
    pub(crate) fn of(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref().copied()
    }
}

impl From<Refused> for io::Error {
    fn from(refused: Refused) -> Self {
        let kind = match refused {
            Refused::Path(_) => io::ErrorKind::InvalidInput,
            Refused::Time => io::ErrorKind::TimedOut,
        };
        Self::new(kind, refused)
    }
}

/// Refuse to begin a step once the time is over.
pub(crate) fn in_time(until: Option<Instant>) -> io::Result<()> {
    match until {
        Some(until) if Instant::now() >= until => Err(Refused::Time.into()),
        _ => Ok(()),
    }
}

/// Take the exclusive lock if it is free.
pub(crate) fn try_lock(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Take the exclusive lock, waiting for it until the deadline. It is tried once in any case,
/// and never again when that has passed.
pub(crate) fn wait_lock(file: &File, deadline: Instant) -> io::Result<bool> {
    loop {
        if try_lock(file)? {
            return Ok(true);
        }
        #[cfg(test)]
        crate::test_support::checkpoint("blocked");
        thread::sleep(deadline.saturating_duration_since(Instant::now()).min(POLL));
        if Instant::now() >= deadline {
            return Ok(false);
        }
    }
}

pub(crate) fn uid() -> u32 {
    // SAFETY: getuid takes no arguments and reads process state only.
    #[allow(unsafe_code)]
    unsafe {
        libc::getuid()
    }
}

pub(crate) fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// The real path of the directory that holds `path`, and the name in it. A link at the
/// name itself is not followed, also not for a trailing slash.
pub(crate) fn placed(path: &Path) -> io::Result<PathBuf> {
    let path: PathBuf = path.components().collect();
    match path.file_name() {
        Some(name) => Ok(parent_directory(&path).canonicalize()?.join(name)),
        None => path.canonicalize(),
    }
}

/// Make a directory's own name durable.
pub(crate) fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = File::open(parent_directory(path))?;
    parent.sync_all()?;
    #[cfg(test)]
    crate::test_support::synced(&parent, Some(Directory(parent.try_clone()?).names()?));
    #[cfg(test)]
    crate::test_support::checkpoint("parent-synced");
    Ok(())
}

pub(crate) fn filename(path: &Path) -> io::Result<CString> {
    let name = path
        .file_name()
        .ok_or(Refused::Path("expected a key filename"))?;
    CString::new(name.as_bytes()).map_err(io::Error::other)
}

/// Whether a directory was made, or was there.
fn made(result: io::Result<()>) -> io::Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}

/// Refuse an open file that is not a regular one of this user alone, mode 0600.
pub(crate) fn check_private_file(file: &File) -> io::Result<()> {
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.uid() != uid()
        || metadata.mode() & 0o7777 != 0o600
        || crate::acl::allows_others(file)?
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "expected a private regular file owned by the current UID",
        ));
    }
    Ok(())
}

pub(crate) fn check_path(path: &Path) -> io::Result<()> {
    // Inspect the spelling before path normalization or kernel resolution.
    let bytes = path.as_os_str().as_bytes();
    if bytes.ends_with(b"/") || bytes.ends_with(b"/.") {
        return Err(Refused::Path("a key path must not end with '/' or '/.'").into());
    }
    if path
        .components()
        .any(|component| component == Component::ParentDir)
    {
        return Err(Refused::Path("a key path must not contain '..'").into());
    }
    Ok(())
}

fn check_final_name(name: &CStr) -> io::Result<()> {
    let bytes = name.to_bytes();
    if bytes.is_empty()
        || bytes.starts_with(b".")
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(byte))
    {
        return Err(Refused::Path(
            "expected a lowercase ASCII key filename using [a-z0-9._-] without a leading dot",
        )
        .into());
    }
    Ok(())
}

fn publication_stem(name: &CStr) -> Vec<u8> {
    [b".".as_slice(), name.to_bytes(), b"."].concat()
}

pub(crate) fn is_temp_name(name: &[u8], stem: &[u8]) -> bool {
    name.strip_prefix(stem)
        .and_then(|tail| tail.strip_suffix(b".tmp"))
        .is_some_and(|hex| {
            hex.len() == 16
                && hex
                    .iter()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
        })
}

#[derive(PartialEq, Eq)]
pub(crate) enum LeftoverTemps {
    Remove,
    #[cfg(feature = "owner")]
    Preserve,
}

#[derive(Debug)]
pub(crate) struct Directory(File);

impl Directory {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        check_path(path)?;
        Self::open_nofollow(path)
    }

    pub(crate) fn open_nofollow(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map(Self)
    }

    /// A directory of the user's own, which a link may lead to.
    pub(crate) fn open_followed(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(path)
            .map(Self)
    }

    pub(crate) fn child(&self, name: &CStr) -> io::Result<Self> {
        self.open_at(name, libc::O_RDONLY | libc::O_DIRECTORY)
            .map(Self)
    }

    pub(crate) fn file(&self) -> &File {
        &self.0
    }

    /// The directory above. Looking takes no right to read it, which a user may lack.
    fn above(&self) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        let look = libc::O_PATH | libc::O_DIRECTORY;
        #[cfg(not(target_os = "linux"))]
        let look = libc::O_SEARCH;
        self.open_at(c"..", look).map(Self)
    }

    /// Whether it is one of `data`, or below one. Directories are compared by what they are,
    /// not by name, so no link, mount or letter case hides one. The way up is from each open
    /// directory to its own parent: nobody who moves one meanwhile leads it elsewhere.
    pub(crate) fn inside(&self, data: &[&Path]) -> io::Result<bool> {
        let which = |meta: Metadata| (meta.dev(), meta.ino());
        let mut known = Vec::with_capacity(data.len());
        for path in data {
            match path.metadata() {
                Ok(meta) => known.push(which(meta)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        let mut here = self.again()?;
        loop {
            let this = which(here.0.metadata()?);
            if known.contains(&this) {
                return Ok(true);
            }
            let above = here.above()?;
            // Only the top is its own parent.
            if which(above.0.metadata()?) == this {
                return Ok(false);
            }
            here = above;
        }
    }

    /// Make this directory's own name durable in the one above it, which is found from the
    /// open directory: a path can be `.`, or lead through links.
    #[cfg(feature = "owner")]
    pub(crate) fn sync_name(&self) -> io::Result<()> {
        let above = Self(self.open_at(c"..", libc::O_RDONLY | libc::O_DIRECTORY)?);
        #[cfg(feature = "testkit")]
        crate::steps::reached("directory-above");
        above.sync()
    }

    /// The same open directory once more.
    pub(crate) fn again(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    pub(crate) fn open_or_create_private(path: &Path) -> io::Result<Self> {
        check_path(path)?;
        let made = made(DirBuilder::new().mode(0o700).create(path))?;
        Self::open_private(path)?.whole(made)
    }

    pub(crate) fn open_private(path: &Path) -> io::Result<Self> {
        Self::open(path)?.private()
    }

    /// A private directory in this one. No path is looked up for it.
    pub(crate) fn private_child(&self, name: &CStr) -> io::Result<Self> {
        self.child(name)?.private()
    }

    /// The same, made if it is missing. It is durable once this directory is.
    pub(crate) fn open_or_create_private_child(&self, name: &CStr) -> io::Result<Self> {
        // SAFETY: the directory and NUL-terminated name are valid for the call.
        #[allow(unsafe_code)]
        let status = unsafe { libc::mkdirat(self.0.as_raw_fd(), name.as_ptr(), 0o700) };
        let made = made(status_ok(status))?;
        self.private_child(name)?.whole(made)
    }

    fn private(self) -> io::Result<Self> {
        let metadata = self.0.metadata()?;
        if metadata.uid() != uid()
            || metadata.mode() & 0o077 != 0
            || crate::acl::allows_others(&self.0)?
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "expected a private directory owned by the current UID",
            ));
        }
        Ok(self)
    }

    /// Give one that was just made the rights that the umask took.
    fn whole(self, made: bool) -> io::Result<Self> {
        if made {
            self.0.set_permissions(Permissions::from_mode(0o700))?;
        }
        Ok(self)
    }

    /// Make the names in it durable. Here, as wherever this crate writes "fsync", the call is
    /// `File::sync_all`: `fcntl(F_FULLFSYNC)` on macOS, which also empties the drive's own
    /// cache, and `fsync` on Linux (Rust 1.97, `std/src/sys/fs/unix.rs`).
    pub(crate) fn sync(&self) -> io::Result<()> {
        self.0.sync_all()?;
        #[cfg(test)]
        crate::test_support::synced(&self.0, Some(self.names()?));
        #[cfg(test)]
        crate::test_support::checkpoint("directory-synced");
        Ok(())
    }

    pub(crate) fn open_input(&self, name: &CStr) -> io::Result<File> {
        check_final_name(name)?;
        self.open_read(name)
    }

    /// Open a basename, including a user-named restore source.
    pub(crate) fn open_read(&self, name: &CStr) -> io::Result<File> {
        // A FIFO must not block before the caller checks its type.
        self.open_at(name, libc::O_RDONLY | libc::O_NONBLOCK)
    }

    #[cfg(feature = "owner")]
    pub(crate) fn check_restore_source(
        &self,
        final_name: &CStr,
        source_dir: &Self,
        source_name: &CStr,
    ) -> io::Result<()> {
        check_final_name(final_name)?;
        let destination = self.0.metadata()?;
        let source = source_dir.0.metadata()?;
        if (destination.dev(), destination.ino()) == (source.dev(), source.ino()) {
            return Err(Refused::Path(
                "restore source is in the destination directory. Retry from a separate backup directory",
            )
            .into());
        }

        let name = source_name.to_bytes().to_ascii_lowercase();
        let stem = publication_stem(final_name);
        if name.strip_prefix(stem.as_slice()) == Some(b"lock") || is_temp_name(&name, &stem) {
            return Err(
                Refused::Path("restore source uses a name reserved by the destination").into(),
            );
        }
        Ok(())
    }

    pub(crate) fn open_at(&self, name: &CStr, flags: libc::c_int) -> io::Result<File> {
        // SAFETY: the directory and NUL-terminated name are valid for the call.
        // On success openat transfers ownership of a fresh descriptor.
        #[allow(unsafe_code)]
        unsafe {
            let fd = libc::openat(
                self.0.as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                libc::c_uint::from(0o600_u16),
            );
            if fd == -1 {
                Err(io::Error::last_os_error())
            } else {
                Ok(File::from_raw_fd(fd))
            }
        }
    }

    /// Lock the file, making it if it is not there. It waits no longer than until then.
    pub(crate) fn lock(&self, name: &CStr, until: Option<Instant>) -> io::Result<File> {
        let flags = libc::O_RDWR | libc::O_NONBLOCK | libc::O_CREAT;
        let file = match self.open_at(name, flags | libc::O_EXCL) {
            Ok(file) => {
                file.set_permissions(Permissions::from_mode(0o600))?;
                file
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                self.open_at(name, libc::O_RDWR | libc::O_NONBLOCK)?
            }
            Err(error) => return Err(error),
        };
        check_private_file(&file)?;
        #[cfg(test)]
        crate::test_support::observe_contention(name, &file);
        match until {
            None => file.lock()?,
            Some(until) if wait_lock(&file, until)? => {}
            Some(_) => return Err(Refused::Time.into()),
        }
        Ok(file)
    }

    /// A writer supplied as `Err` refuses a missing final under the lock.
    /// Restore preserves leftovers because its source may alias one.
    pub(crate) fn publish<T, S, E: From<io::Error>>(
        &self,
        until: Option<Instant>,
        final_name: &CStr,
        leftovers: LeftoverTemps,
        existing: impl FnOnce(File) -> Result<T, E>,
        write: Result<impl FnOnce(&mut File) -> Result<S, E>, E>,
        verify: impl FnOnce(&mut File, S) -> Result<T, E>,
    ) -> Result<T, E> {
        check_final_name(final_name)?;
        let stem = publication_stem(final_name);
        let lock_name = CString::new([stem.as_slice(), b"lock"].concat()).unwrap();
        let _lock = self.lock(&lock_name, until)?;

        let existing = match self.open_input(final_name) {
            Ok(file) => Some(existing(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => Some(Err(error.into())),
        };
        if let Some(result) = existing {
            if leftovers == LeftoverTemps::Remove {
                self.clean_temps(&stem)?;
            }
            // Persist a final link left by a process killed before fsync.
            self.sync()?;
            return result;
        }

        let write = write?;
        if leftovers == LeftoverTemps::Remove {
            self.clean_temps(&stem)?;
        }
        let (mut temp, mut file) = self.create_temp(&stem)?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        #[cfg(test)]
        crate::test_support::checkpoint("temp-created");
        let state = write(&mut file)?;
        file.sync_all()?;
        #[cfg(test)]
        crate::test_support::synced(&file, None);
        file.rewind()?;
        let result = verify(&mut file, state)?;

        in_time(until)?;
        self.link(temp.name(), final_name)?;
        #[cfg(test)]
        crate::test_support::checkpoint("linked");
        temp.remove()?;
        self.sync()?;
        Ok(result)
    }

    /// A new file `<stem><16 hex digits>.tmp`, mode 0600. It goes with the `Temp`.
    pub(crate) fn create_temp(&self, stem: &[u8]) -> io::Result<(Temp<'_>, File)> {
        loop {
            let mut suffix = [0; 8];
            getrandom::getrandom(&mut suffix).map_err(io::Error::other)?;
            let mut name = stem.to_vec();
            for byte in suffix {
                name.extend(format!("{byte:02x}").bytes());
            }
            name.extend(b".tmp");
            let name = CString::new(name).unwrap();
            let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL;
            match self.open_at(&name, flags) {
                Ok(file) => {
                    return Ok((
                        Temp {
                            directory: self,
                            name: Some(name),
                        },
                        file,
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }

    fn clean_temps(&self, stem: &[u8]) -> io::Result<()> {
        // Leave the directory unchanged during iteration.
        for name in self.names()? {
            if is_temp_name(name.to_bytes(), stem) {
                self.unlink(&name)?;
            }
        }
        Ok(())
    }

    pub(crate) fn link(&self, source: &CStr, target: &CStr) -> io::Result<()> {
        let fd = self.0.as_raw_fd();
        // SAFETY: both names are valid C strings and fd is the live directory.
        #[allow(unsafe_code)]
        let status = unsafe { libc::linkat(fd, source.as_ptr(), fd, target.as_ptr(), 0) };
        status_ok(status)
    }

    /// Replace `target` if it exists.
    pub(crate) fn rename(&self, source: &CStr, target: &CStr) -> io::Result<()> {
        let fd = self.0.as_raw_fd();
        // SAFETY: both names are valid C strings and fd is the live directory.
        #[allow(unsafe_code)]
        let status = unsafe { libc::renameat(fd, source.as_ptr(), fd, target.as_ptr()) };
        status_ok(status)
    }

    /// Every name in the directory but `.` and `..`, in no order.
    pub(crate) fn names(&self) -> io::Result<Vec<CString>> {
        let mut names = Vec::new();
        self.find_map::<()>(|name| {
            names.push(name.to_owned());
            None
        })?;
        Ok(names)
    }

    /// Stop at the first match. Hold only the current directory entry.
    pub(crate) fn find_map<T>(
        &self,
        mut visit: impl FnMut(&CStr) -> Option<T>,
    ) -> io::Result<Option<T>> {
        let mut stream = DirStream::open(self)?;
        while let Some(name) = stream.next()? {
            if name != c"."
                && name != c".."
                && let Some(found) = visit(name)
            {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    pub(crate) fn unlink(&self, name: &CStr) -> io::Result<()> {
        // SAFETY: name is a valid C string and fd is the live directory.
        #[allow(unsafe_code)]
        let status = unsafe { libc::unlinkat(self.0.as_raw_fd(), name.as_ptr(), 0) };
        status_ok(status)
    }
}

pub(crate) fn status_ok(status: libc::c_int) -> io::Result<()> {
    if status == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

struct DirStream(NonNull<libc::DIR>);

impl DirStream {
    fn open(directory: &Directory) -> io::Result<Self> {
        // Open a new file description so each scan has its own read position.
        let fd = directory.open_at(c".", libc::O_RDONLY | libc::O_DIRECTORY)?;
        // SAFETY: fd is live. fdopendir takes ownership only on success.
        #[allow(unsafe_code)]
        let stream = unsafe { libc::fdopendir(fd.as_raw_fd()) };
        let stream = NonNull::new(stream).ok_or_else(io::Error::last_os_error)?;
        let _ = fd.into_raw_fd();
        Ok(Self(stream))
    }

    fn next(&mut self) -> io::Result<Option<&CStr>> {
        errno::set_errno(errno::Errno(0));
        // SAFETY: the stream is open for exclusive iteration. A non-null
        // result holds a NUL-terminated d_name valid until the next read.
        #[allow(unsafe_code)]
        unsafe {
            let entry = libc::readdir(self.0.as_ptr());
            if entry.is_null() {
                return match errno::errno().0 {
                    0 => Ok(None),
                    error => Err(io::Error::from_raw_os_error(error)),
                };
            }
            // POSIX may return a variable-length record. Avoid forming a
            // reference to the full d_name array in libc's Rust definition.
            let name = std::ptr::addr_of!((*entry).d_name).cast::<libc::c_char>();
            Ok(Some(CStr::from_ptr(name)))
        }
    }
}

impl Drop for DirStream {
    fn drop(&mut self) {
        // SAFETY: this stream owns the fd transferred to fdopendir.
        #[allow(unsafe_code)]
        unsafe {
            libc::closedir(self.0.as_ptr());
        }
    }
}

#[derive(Debug)]
pub(crate) struct Temp<'a> {
    directory: &'a Directory,
    name: Option<CString>,
}

impl Temp<'_> {
    pub(crate) fn name(&self) -> &CStr {
        self.name.as_deref().expect("temporary name is present")
    }

    pub(crate) fn remove(&mut self) -> io::Result<()> {
        self.directory.unlink(self.name())?;
        self.name = None;
        Ok(())
    }
}

impl Drop for Temp<'_> {
    fn drop(&mut self) {
        if let Some(name) = self.name.take() {
            let _ = self.directory.unlink(&name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{DeviceKey, DeviceKeyError, KeyStore};
    use crate::test_support::{Process, wait_until, worker};
    use std::fs;
    use std::io::Write;
    use std::os::unix::process::ExitStatusExt;
    use std::path::PathBuf;

    fn create_device_in_worker() -> bool {
        let Some((scratch, slot)) = worker() else {
            return false;
        };
        let key = DeviceKey::open_or_create(&scratch.join("device")).unwrap();
        fs::write(scratch.join(format!("{slot}.pub")), key.public_key().0).unwrap();
        true
    }

    fn temp_names(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "tmp"))
            .collect()
    }

    #[test]
    fn cleaning_temps_preserves_a_sibling_publication() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path();
        let stale = path.join(".root.0123456789abcdef.tmp");
        let unrelated = [
            path.join(".root.age.0123456789abcdef.tmp"),
            path.join(".root.0123456789abcde.tmp"),
            path.join(".root.0123456789abcdef0.tmp"),
            path.join(".root.fedcba987654321A.tmp"),
            path.join(".root.0123456789abcdeg.tmp"),
        ];
        for name in std::iter::once(&stale).chain(&unrelated) {
            fs::write(name, []).unwrap();
        }

        let directory = Directory::open(path).unwrap();
        directory.clean_temps(b".root.").unwrap();

        assert!(!stale.exists());
        for name in unrelated {
            assert!(name.is_file(), "removed {}", name.display());
        }
    }

    #[test]
    fn publication_rejects_names_reserved_for_locks_and_temps() {
        let scratch = tempfile::tempdir().unwrap();
        let directory = Directory::open(scratch.path()).unwrap();
        for name in [c".root.age.lock", c".root.age.0123456789abcdef.tmp"] {
            let result: io::Result<()> = directory.publish(
                None,
                name,
                LeftoverTemps::Remove,
                |_| Ok(()),
                Ok(|_: &mut File| Ok(())),
                |_, ()| Ok(()),
            );
            assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidInput));
        }
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
    }

    #[test]
    fn refuses_parent_component_after_a_directory_symlink() {
        let scratch = tempfile::tempdir().unwrap();
        let target = scratch.path().join("parent").join("child");
        fs::create_dir_all(&target).unwrap();
        let alias = scratch.path().join("alias");
        std::os::unix::fs::symlink(&target, &alias).unwrap();

        let result = Directory::open(&alias.join(".."));
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidInput));
    }

    #[test]
    fn refuses_parent_component_inside_a_relative_directory_path() {
        let result = Directory::open(Path::new("src/../src"));
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidInput));
    }

    #[test]
    fn key_open_and_publication_refuse_a_case_alias() {
        let scratch = tempfile::tempdir().unwrap();
        let alias = c"Device.key";
        // Keep the test independent of the volume's case-sensitivity setting.
        fs::write(scratch.path().join("Device.key"), b"existing key").unwrap();
        let directory = Directory::open(scratch.path()).unwrap();
        let opened = directory.open_input(alias);
        let published: io::Result<()> = directory.publish(
            None,
            alias,
            LeftoverTemps::Remove,
            |_| Ok(()),
            Ok(|_: &mut File| Ok(())),
            |_, ()| Ok(()),
        );
        assert!(
            matches!(&opened, Err(error) if error.kind() == io::ErrorKind::InvalidInput)
                && matches!(&published, Err(error) if error.kind() == io::ErrorKind::InvalidInput),
            "open: {opened:?}, publish: {published:?}"
        );
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 1);
        assert_eq!(
            fs::read(scratch.path().join("Device.key")).unwrap(),
            b"existing key"
        );
    }

    #[test]
    fn device_temp_permissions_are_checked_before_writing() {
        if let Some((scratch, _)) = worker() {
            assert!(matches!(
                DeviceKey::open_or_create(&scratch.join("device")),
                Err(DeviceKeyError::InsecureFile)
            ));
            return;
        }
        let scratch = tempfile::tempdir().unwrap();
        let scratch = scratch.path();
        let device = scratch.join("device");
        let test = "key_file::tests::device_temp_permissions_are_checked_before_writing";
        let mut creator = Process::spawn(test, scratch, "creator", "temp-created", "");
        wait_until(|| scratch.join("creator.temp-created").exists());
        let temps = temp_names(&device);
        assert_eq!(temps.len(), 1);
        let temp = File::open(&temps[0]).unwrap();
        temp.set_permissions(Permissions::from_mode(0o644)).unwrap();
        fs::write(scratch.join("creator.continue"), []).unwrap();
        creator.wait_success();
        // Keep a descriptor open to detect writes even after the temp name is removed.
        assert_eq!(temp.metadata().unwrap().len(), 0);
        assert!(temp_names(&device).is_empty());
        assert!(!device.join("device.key").exists());
    }

    #[test]
    fn each_scan_of_a_directory_sees_its_entries() {
        let scratch = tempfile::tempdir().unwrap();
        fs::write(scratch.path().join("key"), []).unwrap();
        let directory = Directory::open(scratch.path()).unwrap();
        let scan = || {
            let mut stream = DirStream::open(&directory).unwrap();
            let mut entries = Vec::new();
            while let Some(name) = stream.next().unwrap() {
                entries.push(name.to_owned());
            }
            entries.sort_unstable();
            entries
        };

        let first = scan();
        assert!(first.iter().any(|name| name.as_c_str() == c"key"));
        assert_eq!(scan(), first);
    }

    #[test]
    fn a_second_creator_cannot_clean_a_live_temp() {
        if create_device_in_worker() {
            return;
        }
        let scratch = tempfile::tempdir().unwrap();
        let scratch = scratch.path();
        let device = scratch.join("device");
        let test = "key_file::tests::a_second_creator_cannot_clean_a_live_temp";
        let mut first = Process::spawn(test, scratch, "first", "temp-created", "");
        wait_until(|| scratch.join("first.temp-created").exists());
        let temps = temp_names(&device);
        assert_eq!(temps.len(), 1);
        let name = temps[0].file_name().unwrap().to_str().unwrap();
        let random = name
            .strip_prefix(".device.key.")
            .unwrap()
            .strip_suffix(".tmp")
            .unwrap();
        assert_eq!(random.len(), 16);
        assert!(
            random
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
        let mut second = Process::spawn(test, scratch, "second", "", ".device.key.lock");
        wait_until(|| scratch.join("second.blocked").exists());
        assert!(temps[0].is_file());
        assert!(!device.join("device.key").exists());
        fs::write(scratch.join("first.continue"), []).unwrap();
        first.wait_success();
        second.wait_success();
        assert_eq!(
            fs::read(scratch.join("first.pub")).unwrap(),
            fs::read(scratch.join("second.pub")).unwrap()
        );
        assert!(temp_names(&device).is_empty());
    }

    #[test]
    fn retry_cleans_temps_after_sigkill_before_and_after_link() {
        if create_device_in_worker() {
            return;
        }
        for stage in ["temp-created", "linked"] {
            let scratch = tempfile::tempdir().unwrap();
            let scratch = scratch.path();
            let device = scratch.join("device");
            let final_path = device.join("device.key");
            let lock_path = device.join(".device.key.lock");
            let test = "key_file::tests::retry_cleans_temps_after_sigkill_before_and_after_link";
            let mut creator = Process::spawn(test, scratch, "creator", stage, "");
            wait_until(|| scratch.join(format!("creator.{stage}")).exists());
            let temps = temp_names(&device);
            assert_eq!(temps.len(), 1);
            let lock_inode = lock_path.metadata().unwrap().ino();
            let final_inode = if stage == "linked" {
                let inode = final_path.metadata().unwrap().ino();
                assert_eq!(temps[0].metadata().unwrap().ino(), inode);
                assert_eq!(final_path.metadata().unwrap().nlink(), 2);
                Some(inode)
            } else {
                assert!(!final_path.exists());
                None
            };
            assert_eq!(creator.kill().signal(), Some(libc::SIGKILL));
            assert!(temps[0].exists());
            DeviceKey::open_or_create(&device).unwrap();
            assert!(temp_names(&device).is_empty());
            assert_eq!(lock_path.metadata().unwrap().ino(), lock_inode);
            if let Some(inode) = final_inode {
                assert_eq!(final_path.metadata().unwrap().ino(), inode);
                assert_eq!(final_path.metadata().unwrap().nlink(), 1);
            }
        }
    }

    #[test]
    fn publication_follows_the_open_directory_after_rename() {
        let stale = ".key.0123456789abcdef.tmp";
        let scratch = tempfile::tempdir().unwrap();
        let outside = scratch.path().join("original");
        let moved = scratch.path().join("moved");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join(stale), []).unwrap();
        let directory = Directory::open(&outside).unwrap();
        fs::rename(&outside, &moved).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join(stale), b"untouched").unwrap();
        directory
            .publish(
                None,
                c"key",
                LeftoverTemps::Remove,
                |_| panic!("the bound directory has no final key"),
                Ok(|file: &mut File| file.write_all(b"secret")),
                |_, ()| Ok(()),
            )
            .unwrap();
        assert_eq!(fs::read(moved.join("key")).unwrap(), b"secret");
        assert!(!moved.join(stale).exists());
        assert!(!outside.join("key").exists());
        assert_eq!(fs::read(outside.join(stale)).unwrap(), b"untouched");
    }
}
