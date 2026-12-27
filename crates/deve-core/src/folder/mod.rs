//! Decisions for the Markdown folder.
pub(super) mod base;
mod bridge;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod controls;
mod jobs;
#[cfg(feature = "testkit")]
#[doc(hidden)]
pub mod probe;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use controls::{Controls, Status};
#[cfg(test)]
mod tests;
pub(crate) use bridge::Notify;
pub use bridge::{Connection, Job};

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod binding;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod drive;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod files;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod intake;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod kept;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod library;
mod names;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod publish;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod scan;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use drive::{Clock, Directory, Problem, Progress, Run, Unknown};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use library::{Note, Page, Proposal};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use scan::Preview;
mod state;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod trials;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod walk;

type Digest = [u8; 32];

use deve_ledger::store::folder::{FileId, Time};
trait SameFile {
    fn matches(self, now: Self) -> bool;
}
impl SameFile for FileId {
    fn matches(self, now: Self) -> bool {
        self.inode == now.inode
            && matches!((self.birth, now.birth),
            (Some(old), Some(new)) if old == new || cfg!(target_os = "macos") && new < old)
    }
}

use deve_model::code::Code;

/// A local failure is confined to the folder. Storage errors retain their
/// original cause and follow the engine's normal stop policy.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A decision was based on a changed record or a stale MAIN.
    #[error("folder changed during the operation")]
    Stale,
    /// The named operation is unavailable here.
    #[error("{0}")]
    Code(Code),
    /// The first invalid line, skipped while loading the folder's ignore rules.
    #[error("{code} in .deveignore line {line}")]
    Ignore {
        /// NotUtf8 for invalid bytes, FolderIo for pattern syntax.
        code: Code,
        /// Physical line, starting at one.
        line: u64,
    },
    /// The folder's filesystem did not complete an operation.
    #[error("FolderIo: {0}")]
    Io(#[from] std::io::Error),
    /// A failed capability trial, including the filesystem's own name.
    #[error("FolderUnsupported ({filesystem}, {operation}): {source}")]
    Unsupported {
        /// Filesystem description.
        filesystem: String,
        /// Operation tried.
        operation: &'static str,
        /// OS failure.
        source: std::io::Error,
    },
    /// An older repository needs an explicit grant from its root.
    #[error("FolderAuthorMissing")]
    MissingAuthor {
        /// Local signing key. Never supplied by the attaching client.
        device: deve_model::SignerKey,
        /// A returning folder must keep the recorded actor.
        author: Option<deve_model::ActorId>,
    },
    /// A detached prefix contains old names or unfinished work.
    #[error("NeedsConfirmation")]
    Confirm(deve_ledger::store::folder::Inventory),
    /// A rejection not yet known to this builder. Preserve the original name.
    #[error("ledger rejected a folder entry: {0}")]
    Rejected(String),
    /// The store rejected the operation.
    #[error(transparent)]
    Store(#[from] deve_ledger::store::StoreError),
}

impl Error {
    /// Stable spelling on the CLI and wire.
    pub fn code(&self) -> Code {
        match self {
            Self::Code(code) | Self::Ignore { code, .. } => *code,
            Self::Rejected(_) | Self::Store(deve_ledger::store::StoreError::FolderRefused(_)) => {
                Code::BuilderDefect
            }
            Self::Io(_) | Self::Stale => Code::FolderIo,
            Self::Unsupported { .. } => Code::FolderUnsupported,
            Self::MissingAuthor { .. } => Code::FolderAuthorMissing,
            Self::Confirm(_) => Code::NeedsConfirmation,
            Self::Store(deve_ledger::store::StoreError::FolderCorrupt(_)) => Code::FolderCorrupt,
            Self::Store(deve_ledger::store::StoreError::FolderVersionUnsupported(_)) => {
                Code::FolderVersionUnsupported
            }
            Self::Store(e) => match e.class() {
                deve_ledger::store::ErrorClass::Corrupt => Code::StoreCorrupt,
                deve_ledger::store::ErrorClass::CounterOverflow => Code::CounterOverflow,
                _ => Code::StoreIo,
            },
        }
    }
}
type Result<T> = std::result::Result<T, Error>;
