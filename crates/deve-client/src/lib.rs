//! A shared host-signed client for one repository (`docs/work/6a-client.md`).

mod backup;
mod identity;
mod policy;
mod seal;

use deve_model::{BranchId, DocId};

/// Which document to open. Opening this address twice creates two sessions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Address {
    /// Branch in the connected repository.
    pub branch: BranchId,
    /// Immutable document ID, also after a rename.
    pub doc: DocId,
}
