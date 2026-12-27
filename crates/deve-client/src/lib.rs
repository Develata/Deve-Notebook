//! A shared host-signed client for one repository (`docs/work/6a-client.md`).

mod backup;
mod connection;
mod delivery;
mod disk;
mod files;
mod identity;
mod policy;
mod proof;
mod seal;
mod shell;
mod submission;
mod tree;
pub use tree::{Tree, TreeCommand, TreeEntry, TreeEvent, TreeState};

pub use connection::{Attempt, ConnectError};
pub use shell::{Client, Document, Driver, Waiting, client};

use deve_model::{BranchId, DocId};
pub use files::{
    FileError, Files, Overview, Record, Refusal, RejectedRequest, Saved, SavedDocument, TextSize,
    TreeCommands,
};

/// Which document to open. Opening this address twice creates two sessions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Address {
    /// Branch in the connected repository.
    pub branch: BranchId,
    /// Immutable document ID, also after a rename.
    pub doc: DocId,
}

/// A local opening, event-order or file error. Host answers for an editor
/// go through its event queue, including a permanent loss of access.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The four streams share the connection's 8 MiB of stream credit.
    #[error("ClientDocumentLimit")]
    Limit,
    /// A request did not belong to this session or its last event.
    #[error("ClientRequestOrder")]
    Order,
    /// Identity creation failed. No substitute ID can safely be used.
    #[error("ClientRandom")]
    Random,
    /// The connection or the document ended before the first snapshot.
    #[error("{}", .0.as_str())]
    Closed(deve_editor::Code),
    /// The application's local storage needs attention.
    #[error(transparent)]
    Files(#[from] FileError),
}
