//! The user's private state root (P7, "The state root and the places").
//!
//! Every directory is checked before use. One that is written below, or whose journal is
//! read, is durable in its parent first: whoever creates it, or finds it, fsyncs the
//! parent, since its creator may have died before that (S2 §1.8). A lookup only passes
//! through its directories, and fsyncs nothing (D107). Which repository's files lie where
//! is not decided here.

mod repository;

pub use repository::{LookupError, configuration, instance, name, present, repository};

use crate::key_file::{Directory, filename, parent_directory, placed, sync_parent};
#[cfg(any(test, feature = "testkit"))]
use crate::test_support::checkpoint;
use std::{
    io,
    path::{Path, PathBuf},
};

/// A directory of the state root that cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    /// It is not a directory of this user alone. Nothing is repaired.
    #[error("StateInsecure: {}", path.display())]
    Insecure {
        /// The directory.
        path: PathBuf,
    },
    /// What has to survive the store is in it, or is the store itself.
    #[error("StateInsecure: {} is inside the store", path.display())]
    InsideStore {
        /// The directory.
        path: PathBuf,
    },
    /// Another failure under the state root.
    #[error("StateIo: {}: {source}", path.display())]
    Io {
        /// The file or directory.
        path: PathBuf,
        /// The system's error.
        source: io::Error,
    },
}

impl StateError {
    /// An error at this path. A refusal that is not the system's own is the private check's.
    pub fn io(path: PathBuf) -> impl FnOnce(io::Error) -> Self {
        |source| match (source.raw_os_error(), source.kind()) {
            (None, io::ErrorKind::PermissionDenied) => Self::Insecure { path },
            _ => Self::Io { path, source },
        }
    }

    /// An error at a path that is to be this user's alone.
    pub fn opening(path: &Path, source: io::Error) -> Self {
        match source.raw_os_error() {
            // Something other than a directory, another user's, or one with a wrong mode. If
            // nothing is to be seen at the path, that is what is above it.
            Some(libc::ENOTDIR | libc::ELOOP | libc::EACCES) => {
                let mut seen = path.ancestors();
                let seen = seen.find(|path| path.symlink_metadata().is_ok());
                let path = seen.unwrap_or(path).to_owned();
                Self::Insecure { path }
            }
            _ => Self::io(path.to_owned())(source),
        }
    }
}

/// `~/.deve` from the account record, never from `HOME`.
pub fn default_root() -> io::Result<PathBuf> {
    Ok(crate::unlock::account_home()?.join(".deve"))
}

/// The root's path as its directories are checked: without `..`, and without a slash at
/// its end. Nothing need be there yet.
pub fn root(path: &Path) -> Result<PathBuf, StateError> {
    let root = planned(path).map_err(StateError::io(path.to_owned()))?;
    // The root of the file system is nobody's own.
    if root.parent().is_none() {
        return Err(StateError::Insecure { path: root });
    }
    Ok(root)
}

/// The real path of what is there, and the names of the rest. `..` behind a directory that
/// is not there leads nowhere.
fn planned(path: &Path) -> io::Result<PathBuf> {
    match (placed(path), path.file_name()) {
        (Err(error), Some(name)) if error.kind() == io::ErrorKind::NotFound => {
            Ok(planned(parent_directory(path))?.join(name))
        }
        (placed, _) => placed,
    }
}

/// Refuse a directory that is the store at `instance`, or is in it: the journal survives the
/// loss, the move and the restore of a store because it is not in one (S2 §1.8). `path` is
/// below one that [`root`] gave, and need not be there yet.
pub fn outside(path: &Path, instance: &Path) -> Result<(), StateError> {
    let mut there = path;
    let directory = loop {
        match Directory::open_followed(there) {
            Err(error) if error.kind() == io::ErrorKind::NotFound && there.parent().is_some() => {
                there = parent_directory(there);
            }
            opened => break opened.map_err(|source| StateError::opening(there, source))?,
        }
    };
    match directory.inside(&[instance]) {
        Ok(false) => Ok(()),
        Ok(true) => Err(StateError::InsideStore {
            path: path.to_owned(),
        }),
        Err(source) => Err(StateError::opening(there, source)),
    }
}

/// Open the root after its check, if it is there. It may not be durable yet.
fn checked(path: &Path) -> Result<Option<Directory>, StateError> {
    found(path, Directory::open_private(path))
}

fn found(path: &Path, opened: io::Result<Directory>) -> Result<Option<Directory>, StateError> {
    match opened {
        Ok(directory) => Ok(Some(directory)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(StateError::opening(path, source)),
    }
}

/// Open the directory at `path`, which is below the root, if it is there. Each one on the
/// way is opened in the one before it, and checked like the root itself.
pub fn below(root: &Path, path: &Path) -> Result<Option<Directory>, StateError> {
    let names = path.strip_prefix(root).expect("a path below the root");
    let (mut here, mut directory) = (root.to_owned(), checked(root)?);
    for name in names {
        let Some(above) = directory else {
            return Ok(None);
        };
        here.push(name);
        directory = found(&here, above.private_child(&named(&here)?))?;
    }
    Ok(directory)
}

fn named(path: &Path) -> Result<std::ffi::CString, StateError> {
    filename(path).map_err(StateError::io(path.to_owned()))
}

/// The open state root.
#[derive(Debug)]
pub struct StateRoot {
    path: PathBuf,
    directory: Directory,
}

impl StateRoot {
    /// Open the root, creating it if it is missing. Its parent must exist.
    pub fn open(path: &Path) -> Result<Self, StateError> {
        let directory = Directory::open_or_create_private(path)
            .map_err(|source| StateError::opening(path, source))?;
        Self::durable(path, directory)
    }

    /// Open the root for a command that only reads the journal, which creates nothing.
    pub fn find(path: &Path) -> Result<Option<Self>, StateError> {
        let directory = checked(path)?;
        directory
            .map(|directory| Self::durable(path, directory))
            .transpose()
    }

    fn durable(path: &Path, directory: Directory) -> Result<Self, StateError> {
        sync_parent(path).map_err(StateError::io(parent_directory(path).to_owned()))?;
        Ok(Self {
            path: path.to_owned(),
            directory,
        })
    }

    /// Where a name under the root lies.
    pub fn path(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    /// Open a directory of the root, creating it if it is missing.
    pub fn directory(&self, name: &str) -> Result<Directory, StateError> {
        let path = self.path(name);
        let child = self.directory.open_or_create_private_child(&named(&path)?);
        let directory = child.map_err(|source| StateError::opening(&path, source))?;
        #[cfg(any(test, feature = "testkit"))]
        checkpoint("directory-opened");
        self.sync()?;
        Ok(directory)
    }

    /// Open a directory of the root for a command that only reads.
    pub fn find_directory(&self, name: &str) -> Result<Option<Directory>, StateError> {
        let path = self.path(name);
        let directory = found(&path, self.directory.private_child(&named(&path)?))?;
        if directory.is_some() {
            self.sync()?;
        }
        Ok(directory)
    }

    fn sync(&self) -> Result<(), StateError> {
        self.directory
            .sync()
            .map_err(StateError::io(self.path.clone()))?;
        #[cfg(any(test, feature = "testkit"))]
        checkpoint("root-synced");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{Process, forget_synced, is_durable, traced, worker};
    use std::{
        fs::{self, Permissions},
        os::unix::fs::PermissionsExt,
    };

    fn mode(path: &Path) -> u32 {
        path.metadata().unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn a_root_is_one_place_in_every_spelling() {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        fs::create_dir(base.join("other")).unwrap();
        for spelling in ["new", "new/", "./new/.", "other/../new"] {
            assert_eq!(root(&base.join(spelling)).unwrap(), base.join("new"));
        }
        // A parent that is not there: no root, unless nobody can say where it would be.
        let missing = base.join("missing/by far/new");
        for spelling in ["missing/by far/new/", "other/../missing/./by far/new"] {
            assert_eq!(root(&base.join(spelling)).unwrap(), missing);
        }
        assert!(StateRoot::find(&missing).unwrap().is_none());
        for nowhere in ["missing/../new", "missing/../missing/new", "missing/.."] {
            let error = root(&base.join(nowhere)).unwrap_err();
            assert!(
                matches!(&error, StateError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound),
                "{error}"
            );
        }
        let here = Path::new(".").canonicalize().unwrap();
        assert_eq!(
            root(Path::new("missing/new")).unwrap(),
            here.join("missing/new")
        );
        for nobodys in ["/", "/..", "/usr/.."] {
            let error = root(Path::new(nobodys)).unwrap_err();
            assert!(matches!(error, StateError::Insecure { .. }), "{error}");
        }
    }

    #[test]
    fn a_new_root_and_its_directories_are_private_under_any_umask() {
        if let Some((scratch, _)) = worker() {
            // SAFETY: this child process runs no other test, and sets only its own mask.
            #[allow(unsafe_code)]
            unsafe {
                libc::umask(0o200)
            };
            let root = StateRoot::open(&scratch.join("root")).unwrap();
            root.directory("journal").unwrap();
            return;
        }
        let scratch = tempfile::tempdir().unwrap();
        let test = "state::tests::a_new_root_and_its_directories_are_private_under_any_umask";
        Process::spawn(test, scratch.path(), "child", "", "").wait_success();
        assert_eq!(mode(&scratch.path().join("root")), 0o700);
        assert_eq!(mode(&scratch.path().join("root/journal")), 0o700);
    }

    #[test]
    fn a_directory_is_durable_before_it_is_used_also_when_it_was_found() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("root");
        for _ in 0..2 {
            forget_synced();
            let stages = traced(|| {
                let root = StateRoot::open(&path).unwrap();
                assert!(is_durable(scratch.path(), &path, false));
                root.directory("journal").unwrap();
                assert!(is_durable(scratch.path(), &path.join("journal"), false));
            });
            assert_eq!(
                stages,
                [
                    "parent-synced",
                    "directory-opened",
                    "directory-synced",
                    "root-synced"
                ],
                "the root in its parent, then journal/ in the root"
            );
        }
        forget_synced();
        let stages = traced(|| {
            let root = StateRoot::find(&path).unwrap().unwrap();
            root.find_directory("journal").unwrap().unwrap();
            assert!(is_durable(scratch.path(), &path.join("journal"), false));
        });
        assert_eq!(stages, ["parent-synced", "directory-synced", "root-synced"]);
    }

    #[test]
    fn a_read_creates_nothing() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("root");
        assert!(StateRoot::find(&path).unwrap().is_none());
        assert!(!path.exists());
        let root = StateRoot::open(&path).unwrap();
        assert!(root.find_directory("journal").unwrap().is_none());
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
    }

    #[test]
    fn a_directory_that_is_not_the_users_alone_is_refused_and_not_repaired() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("root");
        let root = StateRoot::open(&path).unwrap();
        let insecure = |result: Result<(), StateError>, at: &Path| {
            assert!(
                matches!(&result, Err(StateError::Insecure { path }) if path == at),
                "{result:?}"
            );
        };

        let journal = path.join("journal");
        fs::create_dir(&journal).unwrap();
        for bad in [0o710, 0o701, 0o770, 0o755] {
            fs::set_permissions(&journal, Permissions::from_mode(bad)).unwrap();
            insecure(root.directory("journal").map(drop), &journal);
            insecure(root.find_directory("journal").map(drop), &journal);
            assert_eq!(mode(&journal), bad);
        }

        let elsewhere = scratch.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::set_permissions(&elsewhere, Permissions::from_mode(0o700)).unwrap();
        let link = path.join("rejected");
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        insecure(root.directory("rejected").map(drop), &link);
        let file = path.join("drafts");
        fs::write(&file, []).unwrap();
        insecure(root.directory("drafts").map(drop), &file);

        fs::set_permissions(&path, Permissions::from_mode(0o750)).unwrap();
        insecure(StateRoot::open(&path).map(drop), &path);
        insecure(StateRoot::find(&path).map(drop), &path);
        assert_eq!(mode(&path), 0o750);
    }

    /// What its user cannot open is not as it should be, whatever is wrong with it.
    #[test]
    fn a_directory_that_its_user_cannot_open_is_refused() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("root");
        let root = StateRoot::open(&path).unwrap();
        root.directory("journal").unwrap();
        let journal = path.join("journal");
        for bits in [0o111, 0o311, 0o040, 0o300] {
            fs::set_permissions(&journal, Permissions::from_mode(bits)).unwrap();
            for result in [
                root.directory("journal").map(drop),
                root.find_directory("journal").map(drop),
                below(&path, &journal).map(drop),
            ] {
                match result {
                    Err(StateError::Insecure { path }) => assert_eq!(path, journal),
                    other => panic!("{bits:o}: {other:?}"),
                }
            }
        }
        // One that cannot be seen is the fault of the one above it.
        fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
        let error = outside(&journal, scratch.path()).unwrap_err();
        assert!(matches!(error, StateError::Insecure { path: at } if at == path));
        fs::set_permissions(&path, Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&journal, Permissions::from_mode(0o700)).unwrap();
        // Another user's own, which nobody else may open.
        let theirs = ["/var/root", "/root"].map(Path::new);
        let theirs = theirs.into_iter().find(|path| path.is_dir()).unwrap();
        let error = StateRoot::find(&theirs.canonicalize().unwrap()).unwrap_err();
        assert!(matches!(error, StateError::Insecure { .. }), "{error}");
    }

    /// What was opened and checked is what gets the new directory, and what is fsynced.
    #[test]
    fn a_directory_is_made_in_the_root_that_was_opened() {
        forget_synced();
        let scratch = tempfile::tempdir().unwrap();
        let [path, aside] = ["root", "aside"].map(|name| scratch.path().join(name));
        let root = StateRoot::open(&path).unwrap();
        fs::rename(&path, &aside).unwrap();
        StateRoot::open(&path).unwrap();
        root.directory("journal").unwrap();
        assert!(aside.join("journal").is_dir());
        assert!(is_durable(&aside, &aside.join("journal"), false));
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
        assert!(root.find_directory("journal").unwrap().is_some());
    }

    #[test]
    fn a_missing_parent_is_an_io_error_that_names_the_root() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("missing/root");
        assert!(matches!(
            StateRoot::open(&path),
            Err(StateError::Io { path: at, source })
                if at == path && source.kind() == io::ErrorKind::NotFound
        ));
    }
}
