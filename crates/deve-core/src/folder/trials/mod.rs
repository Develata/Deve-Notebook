//! An attach tests the actual volume. A name or configuration flag is
//! not evidence that it supports a particular rename or lock.
use std::io;
use std::path::Path;
use std::time::Duration;

use super::SameFile;
use super::files::{Files, Hold, Move};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Capabilities {
    pub exchange: bool,
    pub identity: bool,
    pub can_ask: bool,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("FolderUnsupported ({filesystem}, {operation}): {source}")]
    Unsupported {
        filesystem: String,
        operation: &'static str,
        source: io::Error,
    },
    #[error("FolderInUse")]
    InUse,
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn unsupported(files: &impl Files, operation: &'static str, source: io::Error) -> Error {
    Error::Unsupported {
        filesystem: files.filesystem().unwrap_or_else(|_| "unknown".into()),
        operation,
        source,
    }
}

/// This trial is repeated on each start. A trial name is fresh and
/// private. Losing the race for the real lock is an ordinary busy folder.
pub(super) fn lock<F: Files>(
    files: &F,
    admin: &Path,
    nonce: u128,
    wait: impl FnOnce(Duration),
) -> Result<F::Guard, Error> {
    let name = admin.join(format!("trial-lock-{nonce:032x}"));
    let first = files
        .hold(&name, Hold::NewLock)
        .map_err(|e| unsupported(files, "lock", e))?;
    wait(Duration::from_secs(1));
    // Model a volume that forgot the first lock. Use a second
    // real handle so the complete host refusal is exercised.
    #[cfg(feature = "testkit")]
    let first = super::probe::at("LockLost").ok().map(|()| first);
    let second = files.hold(&name, Hold::Lock);
    drop(first);
    let cleanup = files.remove(&name, false);
    match second {
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
        Err(e) => return Err(unsupported(files, "second lock", e)),
        Ok(_) => {
            return Err(unsupported(
                files,
                "second lock",
                io::Error::other("both handles locked"),
            ));
        }
    }
    cleanup?;
    let path = admin.join("lock");
    let locked = match files.hold(&path, Hold::NewLock) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => files.hold(&path, Hold::Lock),
        result => result,
    };
    locked.map_err(|e| {
        if e.kind() == io::ErrorKind::WouldBlock {
            Error::InUse
        } else {
            Error::Io(e)
        }
    })
}

pub(super) fn probe(files: &impl Files, admin: &Path, nonce: u128) -> Result<Capabilities, Error> {
    // Only remove files below a directory we just made. No names from
    // before this attempt, even if an old attempt used the same nonce.
    let dir = admin.join("new").join(format!("trial-{nonce:032x}"));
    files.mkdir(&dir, 0o700)?;
    let result = files
        .sync(&dir, true)
        .and_then(|_| files.sync(&admin.join("new"), true))
        .map_err(|e| unsupported(files, "sync", e))
        .and_then(|_| try_files(files, &dir));
    let mut cleanup = Ok(());
    for name in [
        #[cfg(target_os = "macos")]
        "question",
        "one",
        "two",
        "moved",
    ] {
        if let Err(e) = files.remove(&dir.join(name), false)
            && e.kind() != io::ErrorKind::NotFound
        {
            cleanup = Err(e);
        }
    }
    cleanup = cleanup.and(files.sync(&dir, true));
    cleanup = cleanup.and(files.remove(&dir, true));
    cleanup = cleanup.and(files.sync(&admin.join("new"), true));
    let caps = result?;
    cleanup?;
    Ok(caps)
}

fn try_files(files: &impl Files, dir: &Path) -> Result<Capabilities, Error> {
    let (a, b, c) = (dir.join("one"), dir.join("two"), dir.join("moved"));
    let first = files.create(&a, b"A", 0o600, None)?.id;
    let second = files.create(&b, b"B", 0o600, None)?.id;
    let refused = files.rename(&a, &b, Move::Exclusive);
    match refused {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(unsupported(files, "exclusive rename", e)),
        Ok(()) => {
            return Err(unsupported(
                files,
                "exclusive rename",
                io::Error::other("replaced an existing file"),
            ));
        }
    }
    files
        .rename(&a, &c, Move::Exclusive)
        .map_err(|e| unsupported(files, "exclusive rename", e))?;
    let mut identity = first.matches(files.stat(&c)?.id);
    let exchange = match files.rename(&c, &b, Move::Exchange) {
        Ok(()) => true,
        Err(e)
            if e.kind() == io::ErrorKind::Unsupported
                || matches!(
                    e.raw_os_error(),
                    Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)
                ) =>
        {
            false
        }
        Err(e) => return Err(e.into()),
    };
    let (one, two) = if exchange { (&b, &c) } else { (&c, &b) };
    let (f, bytes) = files.read(one, 1)?;
    let (s, other) = files.read(two, 1)?;
    if bytes != b"A" || other != b"B" {
        return Err(unsupported(
            files,
            "rename contents",
            io::Error::other("unexpected contents"),
        ));
    }
    identity &= first.matches(f.id) && second.matches(s.id);
    #[cfg(target_os = "macos")]
    let ask = || super::files::ask(files, one, &dir.join("question"));
    #[cfg(target_os = "linux")]
    let ask = || files.open_elsewhere(one);
    let held = |how| -> io::Result<bool> {
        let _guard = files.hold(one, how)?;
        ask()
    };
    let descriptor = held(Hold::Descriptor);
    let mapping = held(Hold::Mapping);
    let closed = ask();
    let can_ask = matches!(
        (&descriptor, &mapping, &closed),
        (Ok(true), Ok(true), Ok(false))
    );
    #[cfg(test)]
    if !can_ask
        && !descriptor
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::Unsupported)
    {
        eprintln!("open trial: {descriptor:?}, mapping: {mapping:?}, closed: {closed:?}");
    }
    for (path, directory) in [(one.as_path(), false), (two.as_path(), false), (dir, true)] {
        files
            .sync(path, directory)
            .map_err(|e| unsupported(files, "sync", e))?;
    }
    Ok(Capabilities {
        exchange,
        identity,
        can_ask,
    })
}

#[cfg(test)]
pub(super) mod tests;
