use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixListener;
use std::path::Path;

use deve_model::wire::EndpointReason;

use super::{CheckedDirectory, Refusal, SocketName};
use deve_local::key_file::uid;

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
    // Only a refusal says that nobody listens. The probe never waits: the
    // host holds its store here, and a blocking connect waits on Linux for
    // room in a full accept queue. macOS refuses on a full queue as on a dead
    // name, so there it cannot tell the two apart. No host of ours is such a
    // listener: the name is of one store, and a host holds its database lock
    // from before it publishes until after it has removed the name. A foreign
    // listener of this user at our name can lose it.
    match connect_without_waiting(path) {
        Err(e) if e.raw_os_error() == Some(libc::ECONNREFUSED) => {}
        _ => return Err(in_use()),
    }
    before_unlink();
    if !remove_if_same(path, meta.dev(), meta.ino())? {
        return Err(in_use());
    }
    Ok(())
}

/// A stream socket connected to `path`, or why not, at once.
fn connect_without_waiting(path: &Path) -> io::Result<OwnedFd> {
    let name = path.as_os_str().as_bytes();
    // SAFETY: a `sockaddr_un` of zeros is a valid one.
    #[allow(unsafe_code)]
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    // The zeros after the name end it.
    if name.len() >= address.sun_path.len() || name.contains(&0) {
        return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (to, &from) in address.sun_path.iter_mut().zip(name) {
        *to = from as libc::c_char;
    }
    // SAFETY: `socket` gives a new descriptor or -1.
    #[allow(unsafe_code)]
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the descriptor is new, and nothing else owns it.
    #[allow(unsafe_code)]
    let socket = unsafe { OwnedFd::from_raw_fd(raw) };
    let fd = socket.as_raw_fd();
    let length = size_of_val(&address) as libc::socklen_t;
    // SAFETY: `fd` is ours, the flags are integers, and `address` is a
    // `sockaddr_un` of `length` bytes.
    #[allow(unsafe_code)]
    let failed = unsafe {
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0
            || libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) < 0
            || libc::connect(fd, (&raw const address).cast(), length) < 0
    };
    if failed {
        return Err(io::Error::last_os_error());
    }
    Ok(socket)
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
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_full_accept_queue_is_not_waited_for() {
        let base = tempfile::tempdir_in("/tmp").unwrap();
        let path = base.path().join("full");
        let listener = UnixListener::bind(&path).unwrap();
        // SAFETY: the listener's own descriptor; a second `listen` sets the
        // length of its queue. macOS reads 0 as the longest.
        #[allow(unsafe_code)]
        let listening = unsafe { libc::listen(listener.as_raw_fd(), 1) };
        assert_eq!(listening, 0);
        let mut held = Vec::new();
        let full = loop {
            match connect_without_waiting(&path) {
                Ok(socket) => held.push(socket),
                Err(e) => break e.raw_os_error(),
            }
            assert!(held.len() < 64, "the queue does not fill");
        };
        let old = path.symlink_metadata().unwrap();
        let (done, outcome) = mpsc::channel();
        let probed = path.clone();
        std::thread::spawn(move || done.send(clear_stale(&probed, uid(), || {})));
        let outcome = outcome
            .recv_timeout(Duration::from_secs(10))
            .expect("the probe waited");
        if cfg!(target_os = "macos") {
            // As on a dead name: macOS cannot tell them apart.
            assert_eq!(full, Some(libc::ECONNREFUSED));
            outcome.unwrap();
            assert!(!path.exists());
        } else {
            assert_eq!(full, Some(libc::EAGAIN));
            assert_eq!(outcome.unwrap_err().reason, EndpointReason::NameInUse);
            assert_eq!(path.symlink_metadata().unwrap().ino(), old.ino());
        }
    }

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
