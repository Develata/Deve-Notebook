use std::fmt::Write;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use deve_model::{RepoId, wire::EndpointReason};
use sha2::{Digest, Sha256};

use super::{CheckedDirectory, Refusal, resolve};

/// Shared by macOS and Linux, excluding the terminating NUL.
pub const MAX_PATH_BYTES: usize = 103;

/// A basename derived from a database instance. Cannot contain a separator.
#[derive(Debug, PartialEq, Eq)]
pub struct SocketName(String);

impl SocketName {
    /// Resolve the store directory as in S2 §1.1 before hashing its raw bytes.
    pub fn new(repo: RepoId, store: &Path) -> io::Result<Self> {
        Ok(Self::from_instance(repo, &store.canonicalize()?))
    }

    pub(crate) fn from_instance(repo: RepoId, resolved: &Path) -> Self {
        let digest = Sha256::new()
            .chain_update(b"deve-notebook.endpoint\0")
            .chain_update(repo.0)
            .chain_update(resolved.as_os_str().as_bytes())
            .finalize();
        let mut name = String::with_capacity(32);
        for byte in &digest[..16] {
            write!(name, "{byte:02x}").unwrap();
        }
        Self(name)
    }

    /// The 32 lowercase hexadecimal characters, without an extension.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Resolve the client's socket path using the same byte limit as the listener.
pub fn socket_path(directory: &Path, name: &SocketName) -> Result<PathBuf, Refusal> {
    resolved_socket_path(resolve(directory)?, name)
}

fn resolved_socket_path(mut path: PathBuf, name: &SocketName) -> Result<PathBuf, Refusal> {
    path.push(name.as_str());
    if path.as_os_str().len() > MAX_PATH_BYTES {
        return Err(Refusal::new(&path, EndpointReason::TooLong));
    }
    Ok(path)
}

impl CheckedDirectory {
    /// Check the whole resolved path before opening the store and at publication.
    pub fn socket_path(&self, name: &SocketName) -> Result<PathBuf, Refusal> {
        resolved_socket_path(self.path().to_owned(), name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn raw_store_path_vector() {
        // Python hashlib.sha256(b"deve-notebook.endpoint\0" + bytes(range(32))
        //     + b"/var/deve/\xffstore").hexdigest()[:32]
        let repo = RepoId(std::array::from_fn(|i| i as u8));
        let store = Path::new(OsStr::from_bytes(b"/var/deve/\xffstore"));
        assert_eq!(
            SocketName::from_instance(repo, store).as_str(),
            "d89da0d6f30d695a7d2ccec49c18fc32"
        );
    }
}
