use std::fs;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

use deve_model::wire::EndpointReason;

use super::{CheckedDirectory, Refusal, SocketName};
use crate::key_file::uid;

/// Publish under the store lock with the caller's private umask. Pass
/// `|| {}` in production. The hook precedes the final stale-name check.
pub(crate) fn publish_tracked(
    dir: &CheckedDirectory,
    name: &SocketName,
    before_unlink: impl FnOnce(),
) -> Result<(UnixListener, fs::Metadata), Refusal> {
    let path = dir.socket_path(name)?;
    let in_use = || Refusal::new(&path, EndpointReason::NameInUse);
    clear_stale(&path, uid(), before_unlink)?;

    let listener = UnixListener::bind(&path).map_err(|e| {
        if e.kind() == io::ErrorKind::AddrInUse {
            in_use()
        } else {
            Refusal::io(&path, e)
        }
    })?;
    let bound = fs::symlink_metadata(&path).map_err(|e| Refusal::io(&path, e))?;
    if !bound.file_type().is_socket() || bound.uid() != uid() {
        return Err(in_use());
    }
    if bound.mode() & 0o077 != 0 {
        remove_if_same(&path, bound.dev(), bound.ino())?;
        return Err(Refusal::new(&path, EndpointReason::Mode));
    }
    Ok((listener, bound))
}

fn clear_stale(
    path: &Path,
    expected_uid: u32,
    before_unlink: impl FnOnce(),
) -> Result<(), Refusal> {
    let in_use = || Refusal::new(path, EndpointReason::NameInUse);
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Refusal::io(path, e)),
    };
    if !meta.file_type().is_socket() || meta.uid() != expected_uid {
        return Err(in_use());
    }
    match UnixStream::connect(path) {
        Err(e) if e.raw_os_error() == Some(libc::ECONNREFUSED) => {}
        _ => return Err(in_use()),
    }
    before_unlink();
    if !remove_if_same(path, meta.dev(), meta.ino())? {
        return Err(in_use());
    }
    Ok(())
}

/// Remove only the observed socket. Absence or replacement returns false.
/// The caller holds the publication lock through this check and unlink.
pub fn remove_if_same(path: &Path, dev: u64, ino: u64) -> Result<bool, Refusal> {
    let current = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(Refusal::io(path, e)),
    };
    if !current.file_type().is_socket() || (current.dev(), current.ino()) != (dev, ino) {
        return Ok(false);
    }
    fs::remove_file(path).map_err(|e| Refusal::io(path, e))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leave_another_users_dead_socket_alone() {
        let base = tempfile::tempdir_in("/tmp").unwrap();
        let path = base.path().join("other");
        drop(UnixListener::bind(&path).unwrap());
        let old = path.symlink_metadata().unwrap();
        let err = clear_stale(&path, old.uid() + 1, || panic!("wrong owner")).unwrap_err();
        assert_eq!(err.reason, EndpointReason::NameInUse);
        assert_eq!(path.symlink_metadata().unwrap().ino(), old.ino());
    }
}
