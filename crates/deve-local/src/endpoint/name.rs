use crate::key_file::Directory;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use deve_model::wire::EndpointReason;

use super::{CheckedDirectory, Refusal, resolve};

/// Shared by macOS and Linux, excluding the terminating NUL.
pub const MAX_PATH_BYTES: usize = 103;

/// The only socket of a device. Neither the spelling of the directory nor
/// the choice of store affects its name.
#[derive(Debug, PartialEq, Eq)]
pub struct SocketName(String);

impl SocketName {
    /// Open the private directory following the same rules as the host.
    pub fn new(device: &Path) -> io::Result<Self> {
        Self::of(&Directory::open_private(device)?)
    }
    /// Take the host name from exactly the descriptor it locked.
    pub fn of(dir: &Directory) -> io::Result<Self> {
        let meta = dir.file().metadata()?;
        Ok(Self(format!("{:016x}{:016x}", meta.dev(), meta.ino())))
    }
    /// The two sixteen-digit hexadecimal numbers, without any extension.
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
