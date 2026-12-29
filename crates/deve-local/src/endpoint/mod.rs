//! The device Unix socket and the directory trusted to hold it.

mod dir;
mod name;

use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use deve_model::code::Code;
use deve_model::wire::{Bytes, EndpointReason, StartDetail, StartFailure};

pub use dir::{CheckedDirectory, check, check_with, default_directory, ensure_default, resolve};
pub use name::{InstanceName, MAX_PATH_BYTES, SocketName, socket_path};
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
    /// Classify an endpoint refusal.
    pub fn new(path: &Path, reason: EndpointReason) -> Self {
        Self {
            path: path.to_owned(),
            reason,
            errno: None,
        }
    }

    /// Preserve the system error for the readiness pipe.
    pub fn io(path: &Path, error: io::Error) -> Self {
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
