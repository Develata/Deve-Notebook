//! Shared Unix key-file publication and no-follow opens.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub(crate) fn uid() -> u32 {
    // SAFETY: getuid takes no arguments and reads process state only.
    #[allow(unsafe_code)]
    unsafe {
        libc::getuid()
    }
}

pub(crate) fn open_directory(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(path)
}

pub(crate) fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

pub(crate) fn open_input(path: &Path) -> io::Result<File> {
    // Opening a FIFO must not block before the caller can check the file type.
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

pub(crate) enum Publication {
    Created,
    Existing,
}

pub(crate) fn publish<E: From<io::Error>>(
    parent: &File,
    path: &Path,
    write: impl FnOnce(&mut File) -> Result<(), E>,
) -> Result<Publication, E> {
    // Precondition: the caller controls the directory namespace and passes
    // its open handle. The temp lock is held through the namespace fsync.
    let (temp, mut file) = create_temp(path)?;
    let mut temp = Temp(Some(temp));
    file.lock()?;
    file.set_permissions(Permissions::from_mode(0o600))?;
    write(&mut file)?;
    file.sync_all()?;

    let result = match fs::hard_link(temp.path(), path) {
        Ok(()) => Publication::Created,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Publication::Existing,
        Err(error) => return Err(error.into()),
    };
    temp.remove()?;
    parent.sync_all()?;
    // Postcondition: final was never replaced. A link we created points to
    // synced content, and the directory is synced with the temp name gone.
    Ok(result)
}

fn create_temp(path: &Path) -> io::Result<(PathBuf, File)> {
    let final_name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected a key filename"))?;
    loop {
        let mut suffix = [0; 8];
        getrandom::getrandom(&mut suffix).map_err(io::Error::other)?;
        let mut name = OsString::from(".");
        name.push(final_name);
        name.push(".");
        for byte in suffix {
            name.push(format!("{byte:02x}"));
        }
        name.push(".tmp");
        let temp = path.with_file_name(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(&temp)
        {
            Ok(file) => return Ok((temp, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

struct Temp(Option<PathBuf>);

impl Temp {
    fn path(&self) -> &Path {
        self.0.as_deref().expect("temporary name is present")
    }

    fn remove(&mut self) -> io::Result<()> {
        fs::remove_file(self.path())?;
        self.0 = None;
        Ok(())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}
