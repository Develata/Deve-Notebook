//! Publishing a file, the leftovers of those who died at it, and the lock (S2 §1.8).

use crate::key_file::{Directory, is_temp_name};
#[cfg(test)]
use crate::test_support::{checkpoint, synced};
use std::{
    ffi::{CStr, CString},
    fs::{File, Permissions, TryLockError},
    io::{self, Write},
    ops::Deref,
    os::unix::fs::{MetadataExt, PermissionsExt},
    thread,
    time::{Duration, Instant},
};

/// How often a waiting command looks at the lock again. `flock` has no time limit of
/// its own.
const POLL: Duration = Duration::from_millis(20);

/// An open file. Its lock ends with it, also while a child process that another thread is
/// starting still has a copy of the descriptor.
#[derive(Debug)]
pub(super) struct Opened(File);

impl Deref for Opened {
    type Target = File;

    fn deref(&self) -> &File {
        &self.0
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Take the exclusive lock if it is free.
pub(super) fn try_lock(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Take the exclusive lock, waiting for it until the deadline.
pub(super) fn wait_lock(file: &File, deadline: Instant) -> io::Result<bool> {
    loop {
        if try_lock(file)? {
            return Ok(true);
        }
        #[cfg(test)]
        checkpoint("blocked");
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        thread::sleep(left.min(POLL));
    }
}

/// Open a file for reading, or `None` if there is no such name. It may be anything.
pub(super) fn open(directory: &Directory, name: &CStr) -> io::Result<Option<Opened>> {
    found(directory.open_read(name))
}

/// The same for a file whose exclusive lock is to be taken. Over NFS, Linux gives that
/// only to a descriptor that can write (`flock(2)`).
pub(super) fn open_to_lock(directory: &Directory, name: &CStr) -> io::Result<Option<Opened>> {
    found(directory.open_at(name, libc::O_RDWR | libc::O_NONBLOCK))
}

fn found(opened: io::Result<File>) -> io::Result<Option<Opened>> {
    match opened {
        Ok(file) => Ok(Some(Opened(file))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether the name leads to this open file.
pub(super) fn leads_to(directory: &Directory, name: &CStr, file: &File) -> io::Result<bool> {
    let Some(named) = open(directory, name)? else {
        return Ok(false);
    };
    let (named, file) = (named.metadata()?, file.metadata()?);
    Ok((named.dev(), named.ino()) == (file.dev(), file.ino()))
}

/// Remove a name. One that is gone already is no error.
pub(super) fn unlink(directory: &Directory, name: &CStr) -> io::Result<()> {
    match directory.unlink(name) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// A file on its way to its name. It is locked exclusively for as long as it is open, so
/// nobody takes it for a leftover.
#[derive(Debug)]
pub(crate) struct Publication<'d> {
    directory: &'d Directory,
    temp: Option<CString>,
    file: Option<File>,
}

impl<'d> Publication<'d> {
    /// Remove the leftovers of others, and create an empty file, mode 0600.
    pub(crate) fn create(directory: &'d Directory) -> io::Result<Self> {
        remove_leftovers(directory)?;
        loop {
            let mut random = [0; 8];
            getrandom::getrandom(&mut random).map_err(io::Error::other)?;
            let name = format!(".{}.tmp", super::format::Hex(&random));
            let temp = CString::new(name).expect("hex and ASCII");
            let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL;
            let file = match directory.open_at(&temp, flags) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            };
            #[cfg(test)]
            checkpoint("temp-created");
            // Between its creation and its lock the file looks like a leftover. Whoever
            // took it for one holds its lock now, or has removed its name.
            if !try_lock(&file)? {
                continue;
            }
            #[cfg(test)]
            checkpoint("temp-locked");
            if !leads_to(directory, &temp, &file)? {
                continue;
            }
            #[cfg(test)]
            checkpoint("temp-checked");
            file.set_permissions(Permissions::from_mode(0o600))?;
            return Ok(Self {
                directory,
                temp: Some(temp),
                file: Some(file),
            });
        }
    }

    fn file(&mut self) -> &mut File {
        self.file.as_mut().expect("open until it has its name")
    }

    fn temp(&self) -> &CStr {
        self.temp.as_deref().expect("present until it is removed")
    }

    /// Make the contents durable. A file has its name only after this.
    pub(crate) fn sync(&mut self) -> io::Result<()> {
        self.file().sync_all()?;
        #[cfg(test)]
        synced(self.file(), None);
        #[cfg(test)]
        checkpoint("temp-synced");
        #[cfg(feature = "testkit")]
        crate::steps::reached("temp-synced");
        Ok(())
    }

    /// Give it a name that must be free. The caller fsyncs the directory, and keeps the
    /// lock by keeping the file.
    pub(super) fn link(mut self, name: &CStr) -> io::Result<Opened> {
        self.directory.link(self.temp(), name)?;
        #[cfg(test)]
        checkpoint("linked");
        unlink(self.directory, self.temp())?;
        self.temp = None;
        Ok(Opened(
            self.file.take().expect("open until it has its name"),
        ))
    }

    /// Give it a name, in place of any file that has it. The caller fsyncs the directory.
    pub(crate) fn rename(mut self, name: &CStr) -> io::Result<()> {
        self.directory.rename(self.temp(), name)?;
        self.temp = None;
        Ok(())
    }
}

impl Write for Publication<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.file().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file().flush()
    }
}

impl Drop for Publication<'_> {
    fn drop(&mut self) {
        // The lock is still held: the file closes after this.
        if let Some(temp) = self.temp.take() {
            let _ = self.directory.unlink(&temp);
        }
    }
}

/// Remove the temporary files of publishers who died. A living one holds its file, or
/// will notice that its name is gone.
fn remove_leftovers(directory: &Directory) -> io::Result<()> {
    for name in directory.names()? {
        if !is_temp_name(name.to_bytes(), b".") {
            continue;
        }
        #[cfg(test)]
        checkpoint("leftover-seen");
        let Some(file) = open(directory, &name)? else {
            continue;
        };
        #[cfg(test)]
        checkpoint("leftover-opened");
        match file.try_lock_shared() {
            Ok(()) => {
                #[cfg(test)]
                checkpoint("leftover-locked");
                unlink(directory, &name)?;
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
    Ok(())
}
