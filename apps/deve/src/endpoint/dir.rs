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
pub struct CheckedDirectory(PathBuf);

impl CheckedDirectory {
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

// After resolving aliases, walk from root without following any
// further links. The last descriptor must still be the directory checked.
fn walk(resolved: &Path, expected_uid: u32) -> Result<Directory, Refusal> {
    let mut prefix = PathBuf::from("/");
    let mut dir = Directory::open_nofollow(&prefix).map_err(|e| open_error(&prefix, e))?;
    for component in resolved.iter().skip(1) {
        let meta = dir.file().metadata().map_err(|e| Refusal::io(&prefix, e))?;
        if meta.uid() != 0 && meta.uid() != expected_uid {
            return Err(Refusal::new(&prefix, EndpointReason::Owner));
        }
        if meta.mode() & 0o022 != 0 && meta.mode() & 0o1000 == 0 {
            return Err(Refusal::new(&prefix, EndpointReason::Mode));
        }
        prefix.push(component);
        // realpath never returns an interior NUL.
        let name = CString::new(component.as_bytes()).unwrap();
        dir = dir.child(&name).map_err(|e| open_error(&prefix, e))?;
    }
    Ok(dir)
}

// A failed open of the leaf may actually be a failure higher up. Walk the
// deepest resolvable parent to identify a non-directory or unreadable prefix.
fn leaf_error(path: &Path, uid: u32, error: io::Error) -> Refusal {
    if matches!(error.raw_os_error(), Some(libc::EACCES | libc::ENOTDIR)) {
        for parent in path.ancestors().skip(1) {
            if let Ok(real) = parent.canonicalize() {
                if let Err(fault) = walk(&real, uid) {
                    return fault;
                }
                break;
            }
        }
    }
    open_error(path, error)
}

/// Validate the directory itself on its descriptor and all resolved ancestors.
/// Does not create or repair anything.
pub fn check(directory: &Path, expected_uid: u32) -> Result<CheckedDirectory, Refusal> {
    // A trailing slash or "/." must not turn a final link into an ancestor.
    let path: PathBuf = directory.components().collect();
    let dir = Directory::open_nofollow(&path).map_err(|e| leaf_error(&path, expected_uid, e))?;
    let meta = dir.file().metadata().map_err(|e| Refusal::io(&path, e))?;
    if meta.uid() != expected_uid {
        return Err(Refusal::new(&path, EndpointReason::Owner));
    }
    if meta.mode() & 0o7777 != 0o700 {
        return Err(Refusal::new(&path, EndpointReason::Mode));
    }
    if !matches!(acl::has_entries(dir.file()), Ok(false)) {
        return Err(Refusal::new(&path, EndpointReason::Acl));
    }

    let resolved = path.canonicalize().map_err(|e| open_error(&path, e))?;
    let end = walk(&resolved, expected_uid)?;
    let seen = end
        .file()
        .metadata()
        .map_err(|e| Refusal::io(&resolved, e))?;
    if (meta.dev(), meta.ino()) != (seen.dev(), seen.ino()) {
        return Err(Refusal::io(
            &resolved,
            io::Error::from_raw_os_error(libc::ESTALE),
        ));
    }
    Ok(CheckedDirectory(resolved))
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
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let path = default_under(home.path().to_owned());
        assert_eq!(path, home.path().join(".deve/run"));
        create_default(&path).unwrap();
        assert_eq!(
            path.parent().unwrap().metadata().unwrap().mode() & 0o7777,
            0o700
        );
        check(&path, uid()).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        create_default(&path).unwrap();
        assert_eq!(
            check(&path, uid()).unwrap_err().reason,
            EndpointReason::Mode
        );
    }
}
