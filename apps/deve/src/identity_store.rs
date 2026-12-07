//! Ledger calls shared by init and ordinary signed entries. In P4b one
//! exclusive Store handle covers status, emptiness and settlement.

use deve_ledger::store::{
    Clock, Options, Receipt, RequestStatus, Settlement, Store, StoreError,
    codec::RequestKey,
    identity::{AuthorRead, Cut, Grants, IdentityCut, IdentityError},
};
use deve_ledger::{Descriptor, parse_frame, verify_op};
use deve_model::{
    Payload, RepoId, SignerKey,
    request::{RequestError, RequestV1},
};
use std::path::Path;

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
    /// A new genesis grant requires a completely empty ledger.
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
    /// Whether the ledger contains neither operations nor requests nor claims.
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
        self.identity_empty()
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
        if self.repo() == entry.repo {
            match self.status(entry.key, entry.digest)? {
                RequestStatus::Receipt(receipt) => return Ok(Settlement::Receipt(receipt)),
                RequestStatus::RequestConflict => return Ok(Settlement::RequestConflict),
                _ => {}
            }
            if entry
                .frames
                .iter()
                .any(|frame| genesis(frame, self.root_key()))
                && !self.empty()?
            {
                return Err(SubmitError::InitLedgerNotEmpty);
            }
        }
        let refs: Vec<_> = entry.frames.iter().map(Vec::as_slice).collect();
        Ok(self.settle_signed_entry(entry.key, entry.repo, entry.digest, &refs, clock)?)
    }
}

fn genesis(frame: &[u8], root: SignerKey) -> bool {
    let Ok(frame) = parse_frame(frame) else {
        return false;
    };
    let Ok(decoded) = deve_ledger::decode_body(frame.body) else {
        return false;
    };
    let op = decoded.op;
    op.signer == root
        && op.parents.is_empty()
        && op.auth_deps.is_empty()
        && matches!(op.payload, Payload::Grant(_))
        && verify_op(frame.body, &root, frame.signature).is_ok()
}
