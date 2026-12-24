//! From `--store` to the instance, its configuration directory and the pin (P7,
//! "Naming the repository"). It only reads.

use super::{StateError, checked};
use crate::key_file::{check_private_file, placed};
use deve_model::RepoId;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

/// Why a store names no repository.
#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    /// Nothing is there, and nothing could be created there.
    #[error("StoreMissing: {}", path.display())]
    StoreMissing {
        /// The store as given.
        path: PathBuf,
    },
    /// The store's real path could not be found out.
    #[error("StoreIo: {}: {source}", path.display())]
    StoreIo {
        /// The store as given.
        path: PathBuf,
        /// The system's error.
        source: io::Error,
    },
    /// The state root cannot be used.
    #[error(transparent)]
    State(#[from] StateError),
    /// The configuration holds a pin that is none.
    #[error("RepoConfigCorrupt: {}", path.display())]
    Corrupt {
        /// The file.
        path: PathBuf,
    },
    /// There is no configuration, and no repository was given.
    #[error("RepositoryUnknown")]
    Unknown,
    /// Another repository was given than the configuration's.
    #[error("PinMismatch")]
    PinMismatch,
}

/// The store's real path (S2 §1.1). A store that is not there yet is its parent's real
/// path and its name, so the instance is the same before and after it is created.
pub fn instance(store: &Path) -> Result<PathBuf, LookupError> {
    let missing = || LookupError::StoreMissing {
        path: store.to_owned(),
    };
    let failed = |source: io::Error| match source.kind() {
        io::ErrorKind::NotFound => missing(),
        _ => LookupError::StoreIo {
            path: store.to_owned(),
            source,
        },
    };
    match store.canonicalize() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let path = placed(store).map_err(failed)?;
            match path.symlink_metadata() {
                // A link that leads nowhere is there itself.
                Ok(_) => Err(missing()),
                Err(_) => Ok(path),
            }
        }
        result => result.map_err(failed),
    }
}

/// The configuration directory of an instance.
pub fn configuration(root: &Path, instance: &Path) -> PathBuf {
    let mut name = String::with_capacity(64);
    for byte in Sha256::digest(instance.as_os_str().as_bytes()) {
        use std::fmt::Write;
        write!(name, "{byte:02x}").expect("a string takes everything");
    }
    root.join("repos").join(name)
}

/// The repository of an instance: the pin of its configuration, which `given` must equal,
/// or `given` where there is no configuration.
pub fn repository(
    root: &Path,
    instance: &Path,
    given: Option<RepoId>,
) -> Result<RepoId, LookupError> {
    match (configured(root, instance)?, given) {
        (Some(pin), Some(given)) if pin != given => Err(LookupError::PinMismatch),
        (Some(pin), _) => Ok(pin),
        (None, Some(given)) => Ok(given),
        (None, None) => Err(LookupError::Unknown),
    }
}

fn configured(root: &Path, instance: &Path) -> Result<Option<RepoId>, LookupError> {
    let path = configuration(root, instance);
    // Each is checked like the root itself.
    for directory in [root, &root.join("repos")] {
        if checked(directory)?.is_none() {
            return Ok(None);
        }
    }
    let Some(configuration) = checked(&path)? else {
        return Ok(None);
    };
    let pin = path.join("repo.pin");
    let read = || -> io::Result<_> {
        let file = match configuration.open_read(c"repo.pin") {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        check_private_file(&file)?;
        pin_of(file).map(Some)
    };
    match read() {
        // `init` was stopped before it published the pin.
        Ok(None) => Ok(None),
        Ok(Some(Some(repo))) => Ok(Some(repo)),
        Ok(Some(None)) => Err(LookupError::Corrupt { path: pin }),
        Err(source) => Err(StateError::io(pin)(source).into()),
    }
}

fn pin_of(file: File) -> io::Result<Option<RepoId>> {
    let mut bytes = Vec::with_capacity(33);
    file.take(33).read_to_end(&mut bytes)?;
    Ok(bytes.try_into().ok().map(RepoId))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{self, DirBuilder},
        os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    };

    const PIN: RepoId = RepoId([7; 32]);

    fn configured(root: &Path, instance: &Path, pin: &[u8]) {
        let path = configuration(root, instance);
        let mut private = DirBuilder::new();
        private.mode(0o700).recursive(true).create(&path).unwrap();
        let path = path.join("repo.pin");
        fs::write(&path, pin).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    #[test]
    fn the_instance_is_the_same_before_and_after_the_store_is_there() {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        symlink(&base, base.join("link")).unwrap();
        let store = base.join("link/store");
        assert_eq!(instance(&store).unwrap(), base.join("store"));
        fs::create_dir(&store).unwrap();
        assert_eq!(instance(&store).unwrap(), base.join("store"));
        assert_eq!(instance(&base.join("store/")).unwrap(), base.join("store"));

        symlink(base.join("nowhere"), base.join("dangling")).unwrap();
        for missing in ["dangling", "dangling/", "absent/store", "absent/.."] {
            let error = instance(&base.join(missing)).unwrap_err();
            assert!(
                matches!(error, LookupError::StoreMissing { .. }),
                "{missing}: {error}"
            );
        }
        fs::write(base.join("file"), []).unwrap();
        let error = instance(&base.join("file/store")).unwrap_err();
        assert!(matches!(error, LookupError::StoreIo { .. }), "{error}");
    }

    /// D107: the pin only names a repository, and nothing is written below these.
    #[test]
    fn a_lookup_fsyncs_nothing() {
        let scratch = tempfile::tempdir().unwrap();
        let (root, store) = (scratch.path().join("root"), Path::new("/a/store"));
        configured(&root, store, &PIN.0);
        let stages = crate::test_support::traced(|| {
            assert_eq!(repository(&root, store, None).unwrap(), PIN);
        });
        assert!(stages.is_empty(), "{stages:?}");
    }

    #[test]
    fn the_pin_comes_from_the_configuration_or_from_the_user() {
        let scratch = tempfile::tempdir().unwrap();
        let (root, store) = (scratch.path().join("root"), Path::new("/a/store"));
        let find = |given| repository(&root, store, given);
        assert!(matches!(find(None), Err(LookupError::Unknown)));
        assert_eq!(find(Some(PIN)).unwrap(), PIN);
        assert!(!root.exists(), "a lookup creates nothing");

        configured(&root, store, &PIN.0);
        assert_eq!(find(None).unwrap(), PIN);
        assert_eq!(find(Some(PIN)).unwrap(), PIN);
        let other = find(Some(RepoId([8; 32])));
        assert!(matches!(other, Err(LookupError::PinMismatch)));
        // A store at another path has no configuration.
        let moved = repository(&root, Path::new("/b/store"), None);
        assert!(matches!(moved, Err(LookupError::Unknown)));

        for damaged in [&[7; 31][..], &[7; 33], b""] {
            configured(&root, store, damaged);
            let error = find(Some(PIN)).unwrap_err();
            assert!(matches!(error, LookupError::Corrupt { .. }), "{error}");
        }
    }

    #[test]
    fn every_directory_on_the_way_is_checked() {
        let scratch = tempfile::tempdir().unwrap();
        let (root, store) = (scratch.path().join("root"), Path::new("/a/store"));
        configured(&root, store, &PIN.0);
        let pin = configuration(&root, store).join("repo.pin");
        fs::set_permissions(&pin, fs::Permissions::from_mode(0o640)).unwrap();
        let error = repository(&root, store, None).unwrap_err();
        assert!(
            matches!(&error, LookupError::State(StateError::Insecure { path }) if *path == pin),
            "{error}"
        );
        configured(&root, store, &PIN.0);
        for open in [
            root.clone(),
            root.join("repos"),
            configuration(&root, store),
        ] {
            let mode = |mode| fs::set_permissions(&open, fs::Permissions::from_mode(mode));
            mode(0o710).unwrap();
            let error = repository(&root, store, Some(PIN)).unwrap_err();
            assert!(
                matches!(&error, LookupError::State(StateError::Insecure { path }) if *path == open),
                "{error}"
            );
            mode(0o700).unwrap();
        }
    }
}
