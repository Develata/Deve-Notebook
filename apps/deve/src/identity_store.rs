//! Ledger calls shared by init and ordinary signed entries. The writer
//! checks the request identity and bootstrap rule in one transaction.

use deve_ledger::Descriptor;
use deve_ledger::store::{
    Clock, Options, Receipt, RequestStatus, Settlement, Store, StoreError,
    codec::RequestKey,
    identity::{AuthorGrants, AuthorRead, Cut, Grants, IdentityCut, IdentityError},
};
use deve_model::{
    ActorId, OpId, RepoId, SignerKey,
    request::{RequestError, RequestV1},
};
use std::{collections::HashSet, path::Path};

/// Frozen submission under its original namespace. The digest is always
/// computed from the frames at construction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    repo: RepoId,
    key: RequestKey,
    digest: [u8; 32],
    frames: Vec<Vec<u8>>,
}

impl Entry {
    /// Freeze a signed entry, retaining occurrences including malformed frames.
    pub fn new(repo: RepoId, key: RequestKey, frames: Vec<Vec<u8>>) -> Result<Self, RequestError> {
        let refs: Vec<_> = frames.iter().map(Vec::as_slice).collect();
        let digest = RequestV1::signed_entry(repo, &refs)?.digest();
        Ok(Self {
            repo,
            key,
            digest,
            frames,
        })
    }
    /// Expected repository.
    pub fn repo(&self) -> RepoId {
        self.repo
    }
    /// The creating key and request ID.
    pub fn key(&self) -> RequestKey {
        self.key
    }
    /// Canonical request digest.
    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }
    /// Frozen frames, in submission order.
    pub fn frames(&self) -> &[Vec<u8>] {
        &self.frames
    }
    /// Exact canonical size without copying frame bytes.
    pub fn encoded_len(&self) -> u64 {
        let refs: Vec<_> = self.frames.iter().map(Vec::as_slice).collect();
        RequestV1::signed_entry(self.repo, &refs)
            .expect("validated entry")
            .encoded_len()
    }
    /// Untagged request bytes for publication.
    pub fn encode(&self) -> Vec<u8> {
        let refs: Vec<_> = self.frames.iter().map(Vec::as_slice).collect();
        RequestV1::signed_entry(self.repo, &refs)
            .expect("validated entry")
            .encode()
    }
    /// Check all four values required for completion.
    pub fn matches(&self, receipt: &Receipt) -> bool {
        receipt.repo == self.repo && receipt.key == self.key && receipt.digest == self.digest
    }
}

/// Refusal of the entry point, distinct from a recorded B5 rejection.
#[derive(Debug, thiserror::Error)]
pub enum SubmitError {
    /// A new genesis grant requires a ledger without admitted operations.
    #[error("InitLedgerNotEmpty")]
    InitLedgerNotEmpty,
    /// A prepared journal batch names a different store instance.
    #[error("JournalCorrupt")]
    JournalCorrupt,
    /// A store operation failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Exclusive repository handle. Submission applies the genesis rule to every caller.
pub trait IdentityStore: Sized {
    /// Open or publish the store using its trusted descriptor and pin.
    fn create(
        path: &Path,
        descriptor: &Descriptor,
        pin: RepoId,
        options: Options<'_>,
        clock: Clock<'_>,
    ) -> Result<Self, StoreError>;
    /// Open only an existing store.
    fn open(
        path: &Path,
        pin: RepoId,
        options: Options<'_>,
        clock: Clock<'_>,
    ) -> Result<Self, StoreError>;
    /// Pin of this handle.
    fn repo(&self) -> RepoId;
    /// Whether the ledger contains no admitted operation.
    fn empty(&self) -> Result<bool, StoreError>;
    /// The recorded status of the given identity.
    fn status(&self, key: RequestKey, digest: [u8; 32]) -> Result<RequestStatus, StoreError>;
    /// One cut of governance heads and selected grants.
    fn cut(&self, at: &Cut, grants: Grants) -> Result<IdentityCut, IdentityError>;
    /// Default author binding at tip.
    fn author(&self, key: SignerKey) -> Result<AuthorRead, StoreError>;
    /// Conditional settlement of any entry, including a raw resend.
    fn settle(&mut self, entry: &Entry, clock: Clock<'_>) -> Result<Settlement, SubmitError>;
    /// Release the exclusive writer.
    fn close(self) -> Result<(), StoreError>;
}

impl IdentityStore for Store {
    fn create(
        path: &Path,
        descriptor: &Descriptor,
        pin: RepoId,
        options: Options<'_>,
        clock: Clock<'_>,
    ) -> Result<Self, StoreError> {
        Store::create(path, descriptor, pin, options, clock)
    }
    fn open(
        path: &Path,
        pin: RepoId,
        options: Options<'_>,
        clock: Clock<'_>,
    ) -> Result<Self, StoreError> {
        Store::open(path, pin, options, clock)
    }
    fn repo(&self) -> RepoId {
        Store::repo(self)
    }
    fn empty(&self) -> Result<bool, StoreError> {
        Ok(!self.initialized()?)
    }
    fn status(&self, key: RequestKey, digest: [u8; 32]) -> Result<RequestStatus, StoreError> {
        self.request_status(key, digest)
    }
    fn cut(&self, at: &Cut, grants: Grants) -> Result<IdentityCut, IdentityError> {
        self.identity_cut(at, grants)
    }
    fn author(&self, key: SignerKey) -> Result<AuthorRead, StoreError> {
        self.identity_author(key)
    }
    fn close(self) -> Result<(), StoreError> {
        Store::close(self)
    }
    fn settle(&mut self, entry: &Entry, clock: Clock<'_>) -> Result<Settlement, SubmitError> {
        let refs: Vec<_> = entry.frames.iter().map(Vec::as_slice).collect();
        match self.settle_entry(entry.key, entry.repo, entry.digest, &refs, clock)? {
            Settlement::InitLedgerNotEmpty => Err(SubmitError::InitLedgerNotEmpty),
            answer => Ok(answer),
        }
    }
}

/// One row of `identity.grants` for one key, as the author read needs it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuthorRow {
    /// A grant to the key, with the actors of its author entries.
    Grant {
        /// The grant's operation ID.
        id: OpId,
        /// The actors of its author entries.
        actors: Vec<ActorId>,
    },
    /// A revocation of a grant of the key.
    Revocation {
        /// The grant it revokes.
        grant: OpId,
    },
}

/// The IPC feeder of N9's one accumulator, [`AuthorGrants`]. It takes the rows
/// of every page of `identity.grants` at one returned version, in any order
/// and split anywhere, and matches revocations to grants by grant ID across
/// pages. The rule is the ledger's alone: a revoked grant is ignored, any
/// other grant counts for `has_grant`, and the author is the one distinct actor
/// of the rest, if there is exactly one. No lease, branch or capability filter.
#[derive(Debug, Default)]
pub struct AuthorRows {
    grants: Vec<(OpId, Vec<ActorId>)>,
    revoked: HashSet<OpId>,
}

impl AuthorRows {
    /// Takes one row. A revocation of a grant that no row names is kept
    /// harmlessly: it can only revoke what it names.
    pub fn push(&mut self, row: AuthorRow) {
        match row {
            AuthorRow::Grant { id, actors } => self.grants.push((id, actors)),
            AuthorRow::Revocation { grant } => {
                self.revoked.insert(grant);
            }
        }
    }

    /// The author read over every row taken so far.
    pub fn read(&self) -> AuthorRead {
        let mut author = AuthorGrants::default();
        for (id, actors) in &self.grants {
            if author
                .add(self.revoked.contains(id), actors.iter().copied())
                .is_break()
            {
                break;
            }
        }
        author.read()
    }
}
