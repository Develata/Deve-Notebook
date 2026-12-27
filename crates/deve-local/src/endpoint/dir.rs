use std::ffi::CString;
use std::fs::DirBuilder;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use deve_model::wire::EndpointReason;

use super::Refusal;
use crate::key_file::Directory;
use crate::{acl, unlock::account_home};

/// A snapshot of the resolved runtime directory. Repeat the check before bind.
#[derive(Debug)]
pub struct CheckedDirectory(PathBuf, Directory);

impl CheckedDirectory {
    /// Open handle for the host log.
    pub fn directory(&self) -> &Directory {
        &self.1
    }

    /// Recheck identity before publication.
    pub fn same_as(&self, earlier: &Self) -> Result<bool, Refusal> {
        let metadata = |dir: &Self| {
            dir.1
                .file()
                .metadata()
                .map_err(|e| Refusal::io(dir.path(), e))
        };
        let a = metadata(self)?;
        let b = metadata(earlier)?;
        Ok(self.path() == earlier.path() && (a.dev(), a.ino()) == (b.dev(), b.ino()))
    }
    /// The canonical directory used for both the client and the listener.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

fn open_error(path: &Path, error: io::Error) -> Refusal {
    match error.raw_os_error() {
        Some(libc::ENOENT) => Refusal::new(path, EndpointReason::Missing),
        Some(libc::ENOTDIR | libc::ELOOP) => Refusal::new(path, EndpointReason::NotADirectory),
        _ => Refusal::io(path, error),
    }
}

/// Resolve aliases above the runtime directory without following a final link.
/// This does not check permissions or require a normal leaf to exist.
pub fn resolve(directory: &Path) -> Result<PathBuf, Refusal> {
    // A trailing slash or "/." must not turn a final link into an ancestor.
    let path: PathBuf = directory.components().collect();
    let Some(leaf) = path.file_name() else {
        return path.canonicalize().map_err(|e| open_error(&path, e));
    };
    if leaf.as_bytes().contains(&0) {
        return Err(Refusal::io(
            &path,
            io::Error::from_raw_os_error(libc::EINVAL),
        ));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut resolved = parent.canonicalize().map_err(|e| open_error(&path, e))?;
    resolved.push(leaf);
    Ok(resolved)
}

// Directory::child opens one component at a time with openat and O_NOFOLLOW.
fn walk(resolved: &Path, expected_uid: u32) -> Result<Directory, Refusal> {
    let mut prefix = PathBuf::from("/");
    let mut dir = Directory::open_nofollow(&prefix).map_err(|e| open_error(&prefix, e))?;
    for component in resolved.iter().skip(1) {
        let meta = dir.file().metadata().map_err(|e| Refusal::io(&prefix, e))?;
        if meta.uid() != 0 && meta.uid() != expected_uid {
            return Err(Refusal::new(&prefix, EndpointReason::Owner));
        }
        let sticky = meta.mode() & 0o1000 != 0;
        if !sticky && meta.mode() & 0o022 != 0 {
            return Err(Refusal::new(&prefix, EndpointReason::Mode));
        }
        // The sticky bit excuses the mode, not an ACL that overrides it.
        if !matches!(
            acl::allows_writes_by_others(dir.file(), expected_uid, sticky),
            Ok(false)
        ) {
            return Err(Refusal::new(&prefix, EndpointReason::Acl));
        }
        prefix.push(component);
        // realpath and the leaf check in resolve exclude interior NULs.
        let name = CString::new(component.as_bytes()).unwrap();
        dir = dir.child(&name).map_err(|e| open_error(&prefix, e))?;
    }
    Ok(dir)
}

// A file or inaccessible ancestor can block realpath itself. Walk the longest
// resolvable prefix only to diagnose the failing open, never to accept a path.
fn resolution_error(error: Refusal, expected_uid: u32) -> Refusal {
    if error.reason == EndpointReason::NotADirectory || error.errno == Some(libc::EACCES as u32) {
        let mut parents = error.path.ancestors().skip(1);
        if let Some(prefix) = parents.find_map(|p| p.canonicalize().ok())
            && let Err(fault) = walk(&prefix, expected_uid)
        {
            return fault;
        }
    }
    error
}

/// Validate the directory itself on its descriptor and all resolved ancestors.
/// Does not create or repair anything.
pub fn check(directory: &Path, expected_uid: u32) -> Result<CheckedDirectory, Refusal> {
    check_with(directory, expected_uid, || {})
}

/// Like [`check`], with a test hook between resolution and the descriptor walk.
pub fn check_with(
    directory: &Path,
    expected_uid: u32,
    between: impl FnOnce(),
) -> Result<CheckedDirectory, Refusal> {
    let resolved = resolve(directory).map_err(|e| resolution_error(e, expected_uid))?;
    between();
    let dir = validate(&resolved, expected_uid).map_err(|mut error| {
        // Keep the caller's spelling for leaf errors and resolved ancestor paths.
        if error.path == resolved {
            error.path = directory.components().collect();
        }
        error
    })?;
    Ok(CheckedDirectory(resolved, dir))
}

fn validate(path: &Path, expected_uid: u32) -> Result<Directory, Refusal> {
    let dir = walk(path, expected_uid)?;
    let meta = dir.file().metadata().map_err(|e| Refusal::io(path, e))?;
    if meta.uid() != expected_uid {
        return Err(Refusal::new(path, EndpointReason::Owner));
    }
    if meta.mode() & 0o7777 != 0o700 {
        return Err(Refusal::new(path, EndpointReason::Mode));
    }
    if !matches!(acl::has_entries(dir.file()), Ok(false)) {
        return Err(Refusal::new(path, EndpointReason::Acl));
    }
    Ok(dir)
}

/// Provisional P6 location from the OS account record.
pub fn default_directory() -> io::Result<PathBuf> {
    account_home().map(default_under)
}

fn default_under(home: PathBuf) -> PathBuf {
    home.join(".deve/run")
}

/// Create only the default location. Existing permissions and ACLs are left
/// intact. The caller still runs `check` before the store and before bind.
pub fn ensure_default() -> Result<PathBuf, Refusal> {
    let path = default_directory().map_err(|e| Refusal::io(Path::new(".deve/run"), e))?;
    create_default(&path)?;
    Ok(path)
}

fn create_default(path: &Path) -> Result<(), Refusal> {
    let parent = path.parent().unwrap();
    for dir in [parent, path] {
        match DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if dir == parent && !dir.metadata().map_err(|e| open_error(dir, e))?.is_dir() {
                    return Err(Refusal::new(dir, EndpointReason::NotADirectory));
                }
            }
            Err(e) => return Err(open_error(dir, e)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key_file::uid;
    use std::fs;

    #[test]
    fn create_missing_levels_only_and_recheck() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir_in("/tmp").unwrap();
        // tempfile follows the umask, and a group-writable ancestor is refused.
        fs::set_permissions(home.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let path = default_under(home.path().to_owned());
        assert_eq!(path, home.path().join(".deve/run"));
        create_default(&path).unwrap();
        assert_eq!(
            path.parent().unwrap().metadata().unwrap().mode() & 0o7777,
            0o700
        );
        check(&path, uid()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        create_default(&path).unwrap();
        assert_eq!(
            check(&path, uid()).unwrap_err().reason,
            EndpointReason::Mode
        );
    }
}
