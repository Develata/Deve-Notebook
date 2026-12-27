//! The per-instance Unix socket and the directory trusted to hold it.

#[path = "../../../../crates/deve-local/src/endpoint/dir.rs"]
mod dir;
#[path = "../../../../crates/deve-local/src/endpoint/name.rs"]
mod name;
mod socket;

use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use deve_model::code::Code;
use deve_model::wire::{Bytes, EndpointReason, StartDetail, StartFailure};

pub use dir::{CheckedDirectory, check, check_with, default_directory, ensure_default, resolve};
pub use name::{MAX_PATH_BYTES, SocketName, socket_path};
pub(crate) use socket::publish_tracked;
pub use socket::remove_if_same;

/// Publish the listener, discarding the identity if no shutdown cleanup is needed.
pub fn publish(
    dir: &CheckedDirectory,
    name: &SocketName,
    before_unlink: impl FnOnce(),
) -> Result<std::os::unix::net::UnixListener, Refusal> {
    publish_tracked(dir, name, before_unlink).map(|(listener, _)| listener)
}

/// A refusal with the precise directory or socket path for the CLI.
#[derive(Debug, thiserror::Error)]
#[error("endpoint refused at {path:?} ({reason:?}, errno {errno:?})")]
pub struct Refusal {
    /// Raw filesystem path at fault.
    pub path: PathBuf,
    /// Classification shared with the readiness pipe.
    pub reason: EndpointReason,
    /// System error number for `Io` only.
    pub errno: Option<u32>,
}

impl Refusal {
    fn new(path: &Path, reason: EndpointReason) -> Self {
        Self {
            path: path.to_owned(),
            reason,
            errno: None,
        }
    }

    pub(crate) fn io(path: &Path, error: io::Error) -> Self {
        Self {
            path: path.to_owned(),
            reason: EndpointReason::Io,
            errno: Some(error.raw_os_error().unwrap_or(libc::EINVAL) as u32),
        }
    }
}

impl From<Refusal> for StartFailure {
    fn from(error: Refusal) -> Self {
        Self {
            code: Code::EndpointRefused,
            detail: StartDetail {
                path: Some(Bytes(error.path.into_os_string().into_vec())),
                reason: Some(error.reason),
                errno: error.errno,
                found: None,
            },
        }
    }
}
