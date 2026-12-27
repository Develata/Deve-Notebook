//! Descriptor-relative Unix private files.

use std::ffi::{CStr, CString};
use std::fs::{DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::ptr::NonNull;

/// What this module says itself, inside the `io::Error` that carries it.
#[derive(Clone, Copy, Debug, thiserror::Error)]
pub enum Refused {
    /// A key path, or the source of a restore (P4 §A.3).
    #[error("{0}")]
    Path(&'static str),
    /// The time was over before a lock was free, or before a file got its name.
    #[error("the time ran out")]
    Time,
}

impl Refused {
    /// Extract a local refusal from an I/O error.
    pub fn of(error: &io::Error) -> Option<Self> {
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

/// Current account UID.
pub fn uid() -> u32 {
    // SAFETY: getuid takes no arguments and reads process state only.
    #[allow(unsafe_code)]
    unsafe {
        libc::getuid()
    }
}

/// Parent, including the implicit current directory.
pub fn parent_directory(path: &Path) -> &Path {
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
pub fn sync_parent(path: &Path) -> io::Result<()> {
    Directory(File::open(parent_directory(path))?).flush()?;
    #[cfg(any(test, feature = "testkit"))]
    crate::test_support::checkpoint("parent-synced");
    Ok(())
}

/// The final component as a C string.
pub fn filename(path: &Path) -> io::Result<CString> {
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
pub fn check_private_file(file: &File) -> io::Result<()> {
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

/// Reject parent traversal and ambiguous trailing components.
pub fn check_path(path: &Path) -> io::Result<()> {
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

/// Check a publication basename.
pub fn check_final_name(name: &CStr) -> io::Result<()> {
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

#[derive(Debug)]
/// An open directory. Operations are relative to this handle.
pub struct Directory(File);

impl Directory {
    /// Check the spelling and open without following the last component.
    pub fn open(path: &Path) -> io::Result<Self> {
        check_path(path)?;
        Self::open_nofollow(path)
    }

    /// Open a directory without following its final component.
    pub(crate) fn open_nofollow(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map(Self)
    }

    /// A directory of the user's own, which a link may lead to.
    pub fn open_followed(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(path)
            .map(Self)
    }

    /// Open a child directory without following a symlink.
    pub fn child(&self, name: &CStr) -> io::Result<Self> {
        self.open_at(name, libc::O_RDONLY | libc::O_DIRECTORY)
            .map(Self)
    }

    /// Borrow the directory descriptor.
    pub fn file(&self) -> &File {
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
    pub fn inside(&self, data: &[&Path]) -> io::Result<bool> {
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

    /// The same open directory once more.
    pub fn again(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    /// Open or create a directory for this account alone.
    pub fn open_or_create_private(path: &Path) -> io::Result<Self> {
        check_path(path)?;
        let made = made(DirBuilder::new().mode(0o700).create(path))?;
        Self::open_private(path)?.whole(made)
    }

    /// Open and verify an existing private directory.
    pub fn open_private(path: &Path) -> io::Result<Self> {
        Self::open(path)?.private()
    }

    /// A private directory in this one. No path is looked up for it.
    pub fn private_child(&self, name: &CStr) -> io::Result<Self> {
        self.child(name)?.private()
    }

    /// The same, made if it is missing. It is durable once this directory is.
    pub fn open_or_create_private_child(&self, name: &CStr) -> io::Result<Self> {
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
    pub fn sync(&self) -> io::Result<()> {
        self.flush()?;
        #[cfg(any(test, feature = "testkit"))]
        crate::test_support::checkpoint("directory-synced");
        Ok(())
    }

    fn flush(&self) -> io::Result<()> {
        let result = self.0.sync_all();
        #[cfg(any(test, feature = "testkit"))]
        let result = crate::test_support::synced(self.file(), result, Some(self));
        result
    }

    /// Open a file with a publication basename.
    pub fn open_input(&self, name: &CStr) -> io::Result<File> {
        check_final_name(name)?;
        self.open_read(name)
    }

    /// Open a basename, including a user-named restore source.
    pub fn open_read(&self, name: &CStr) -> io::Result<File> {
        // A FIFO must not block before the caller checks its type.
        self.open_at(name, libc::O_RDONLY | libc::O_NONBLOCK)
    }

    /// Open relative to this handle without following a final link.
    pub fn open_at(&self, name: &CStr, flags: libc::c_int) -> io::Result<File> {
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

    /// Every name in the directory but `.` and `..`, in no order.
    pub fn names(&self) -> io::Result<Vec<CString>> {
        let mut names = Vec::new();
        self.find_map::<()>(|name| {
            names.push(name.to_owned());
            None
        })?;
        Ok(names)
    }

    /// Stop at the first match. Hold only the current directory entry.
    pub fn find_map<T>(&self, mut visit: impl FnMut(&CStr) -> Option<T>) -> io::Result<Option<T>> {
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
}

/// Convert a Unix status to an I/O result.
pub fn status_ok(status: libc::c_int) -> io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn recording_is_opt_in_and_a_failed_sync_is_never_recorded() {
        use crate::test_support::{forget_synced, is_durable};
        use std::os::{fd::OwnedFd, unix::net::UnixStream};
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("child");
        fs::create_dir(&path).unwrap();
        let directory = Directory::open(scratch.path()).unwrap();
        directory.sync().unwrap();
        assert!(!is_durable(scratch.path(), &path, false));
        // A socket rejects fsync. Even with recording disabled the real
        // error must reach the caller.
        let (socket, _peer) = UnixStream::pair().unwrap();
        let invalid = Directory(File::from(OwnedFd::from(socket)));
        let error = invalid.0.sync_all().unwrap_err().raw_os_error();
        assert_eq!(invalid.sync().unwrap_err().raw_os_error(), error);
        forget_synced();
        assert_eq!(invalid.sync().unwrap_err().raw_os_error(), error);
        assert!(!is_durable(scratch.path(), &path, false));
        directory.sync().unwrap();
        assert!(is_durable(scratch.path(), &path, false));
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
}
