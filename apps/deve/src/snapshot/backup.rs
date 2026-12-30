//! Publish a verified directory, never individual files under the final name.

use crate::hex;
use deve_ledger::store::{Reader, Result};
use deve_local::key_file::{Directory, filename, parent_directory};
use std::ffi::CStr;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;

/// Back up to an absent name in a stable directory the caller controls.
/// A crash can leave a hidden sibling. An error syncing the parent after
/// publication means that the verified copy is visible but may not persist.
pub fn backup(reader: &Reader, to: &Path) -> Result<()> {
    let target = filename(to)?;
    let parent = parent_directory(to).canonicalize()?;
    let dir = Directory::open_followed(&parent)?;
    // Fail early even for a dangling symlink. The exclusive rename below
    // decides the race if the name turns up later.
    match fs::symlink_metadata(to) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
        Ok(_) => return Err(io::Error::from(io::ErrorKind::AlreadyExists).into()),
    }
    let mut nonce = [0; 16];
    getrandom::getrandom(&mut nonce).map_err(io::Error::other)?;
    let stage = parent.join(format!(".deve-backup-{}.tmp", hex(&nonce)));
    let name = filename(&stage)?;
    DirBuilder::new().mode(0o700).create(&stage)?;
    // Keep the directory open so a replaced name cannot reuse its inode.
    let made = dir.private_child(&name)?;
    let identity = |stat: fs::Metadata| (stat.dev(), stat.ino());
    let ours = identity(made.file().metadata()?);
    let present = || fs::symlink_metadata(&stage).is_ok_and(|stat| identity(stat) == ours);
    let publish = || -> Result<()> {
        reader.write_backup(&stage)?;
        if !present() {
            return Err(io::Error::other("backup staging directory changed").into());
        }
        exclusive(&dir, &name, &target)?;
        Ok(())
    };
    if let Err(error) = publish() {
        // Only the private staging directory we just made. A killed
        // process cannot run this path. No later run reuses its work.
        if present() {
            let _ = fs::remove_dir_all(&stage);
        }
        return Err(error);
    }
    dir.file()
        .sync_all()
        .map_err(|e| io::Error::other(format!("backup published, parent sync failed: {e}")))?;
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn exclusive(dir: &Directory, from: &CStr, to: &CStr) -> io::Result<()> {
    let fd = dir.file().as_raw_fd();
    // SAFETY: both names are live C strings relative to the same open
    // directory. Neither call takes ownership of the names or descriptor.
    #[allow(unsafe_code)]
    let status = unsafe {
        #[cfg(target_os = "macos")]
        {
            libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL)
        }
        #[cfg(target_os = "linux")]
        {
            libc::syscall(
                libc::SYS_renameat2,
                fd,
                from.as_ptr(),
                fd,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            ) as i32
        }
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn exclusive(_: &Directory, _: &CStr, _: &CStr) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}
