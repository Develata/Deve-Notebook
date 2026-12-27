//! Ledger calls shared by init and ordinary signed entries. The writer
//! checks the request identity and bootstrap rule in one transaction.
//!
//! The seam is synchronous. [`Opener`] says how a repository is reached, and
//! [`IdentityStore`] is the handle that answers.

use crate::identity_ipc::HostError;
use deve_ledger::Descriptor;
use deve_ledger::store::{
    Clock, Options, Receipt, RequestStatus, Settlement, Store, StoreError,
    codec::RequestKey,
    identity::{AuthorGrants, AuthorRead, Cut, Grants, IdentityError},
};
use deve_model::{
    ActorId, ActorKind, Frontier, OpId, RepoId, SignerKey,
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

/// A seam call that got no answer.
#[derive(Debug, thiserror::Error)]
pub enum SeamError {
    /// The store failed the operation.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The host gave no answer.
    #[error(transparent)]
    Host(#[from] HostError),
}

/// A cut that could not be read.
#[derive(Debug, thiserror::Error)]
pub enum CutError {
    /// A supplied frontier member was absent or not admitted. The wire does
    /// not say which.
    #[error("UnknownBase")]
    UnknownBase(Option<OpId>),
    /// The read got no answer.
    #[error(transparent)]
    Seam(#[from] SeamError),
}

impl From<HostError> for CutError {
    fn from(error: HostError) -> Self {
        CutError::Seam(error.into())
    }
}

impl From<IdentityError> for CutError {
    fn from(error: IdentityError) -> Self {
        match error {
            IdentityError::UnknownBase(op) => CutError::UnknownBase(Some(op)),
            IdentityError::Store(error) => CutError::Seam(error.into()),
        }
    }
}

/// Governance heads and selected grants at one version.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SeamCut {
    /// Maximal root-signed operations under both dependency edges.
    pub heads: Frontier,
    /// Selected grants, in ID order.
    pub grants: Vec<SeamGrant>,
}

/// What a caller needs of one grant at a cut.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SeamGrant {
    /// The grant's operation ID.
    pub id: OpId,
    /// Sorted revocations admitted at the same cut.
    pub revocations: Vec<OpId>,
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
    /// The host gave no answer.
    #[error(transparent)]
    Host(#[from] HostError),
}

/// How a repository is reached. `init` opens it only after the files beside it
/// are checked, and at most once.
pub trait Opener {
    /// The handle it gives.
    type Store: IdentityStore;
    /// Publish a new store from its trusted descriptor, or open the one there.
    fn create(
        self,
        path: &Path,
        descriptor: &Descriptor,
        pin: RepoId,
    ) -> Result<Self::Store, SeamError>;
    /// Open only an existing store.
    fn open(self, path: &Path, pin: RepoId) -> Result<Self::Store, SeamError>;
}

/// Opens the store in this process.
pub struct Direct<'a> {
    /// The store's injected resources.
    pub options: Options<'a>,
    /// The clock the open reads.
    pub clock: Clock<'a>,
}

impl Opener for Direct<'_> {
    type Store = Store;
    fn create(self, path: &Path, descriptor: &Descriptor, pin: RepoId) -> Result<Store, SeamError> {
        Ok(Store::create(
            path,
            descriptor,
            pin,
            self.options,
            self.clock,
        )?)
    }
    fn open(self, path: &Path, pin: RepoId) -> Result<Store, SeamError> {
        Ok(Store::open(path, pin, self.options, self.clock)?)
    }
}

/// Exclusive repository handle. Submission applies the genesis rule to every caller.
pub trait IdentityStore: Sized {
    /// Pin of this handle.
    fn repo(&self) -> RepoId;
    /// Whether the ledger contains no admitted operation.
    fn empty(&self) -> Result<bool, SeamError>;
    /// The recorded status of the given identity.
    fn status(&self, key: RequestKey, digest: [u8; 32]) -> Result<RequestStatus, SeamError>;
    /// One cut of governance heads and selected grants.
    fn cut(&self, at: &Cut, grants: Grants) -> Result<SeamCut, CutError>;
    /// Default author binding at tip.
    fn author(&self, key: SignerKey) -> Result<AuthorRead, SeamError>;
    /// Whether the grant is admitted at the tip; a revoked one still is. The
    /// ID must be a grant's: the two sides differ on any other operation.
    fn grant_admitted(&self, grant: OpId) -> Result<bool, SeamError>;
    /// Conditional settlement of any entry, including a raw resend.
    fn settle(&mut self, entry: &Entry, clock: Clock<'_>) -> Result<Settlement, SubmitError>;
    /// Release the exclusive writer.
    fn close(self) -> Result<(), SeamError>;
}

impl IdentityStore for Store {
    fn repo(&self) -> RepoId {
        Store::repo(self)
    }
    fn empty(&self) -> Result<bool, SeamError> {
        Ok(!self.initialized()?)
    }
    fn status(&self, key: RequestKey, digest: [u8; 32]) -> Result<RequestStatus, SeamError> {
        Ok(self.request_status(key, digest)?)
    }
    fn cut(&self, at: &Cut, grants: Grants) -> Result<SeamCut, CutError> {
        let cut = self.identity_cut(at, grants)?;
        Ok(SeamCut {
            heads: cut.heads,
            grants: cut
                .grants
                .into_iter()
                .map(|g| SeamGrant {
                    id: g.id,
                    revocations: g.revocations,
                })
                .collect(),
        })
    }
    fn author(&self, key: SignerKey) -> Result<AuthorRead, SeamError> {
        Ok(self.identity_author(key)?)
    }
    fn grant_admitted(&self, grant: OpId) -> Result<bool, SeamError> {
        match self.identity_cut(&Cut::Tip, Grants::One(grant)) {
            Ok(cut) => Ok(!cut.grants.is_empty()),
            Err(IdentityError::Store(error)) => Err(error.into()),
            Err(IdentityError::UnknownBase(_)) => unreachable!("the tip names no op"),
        }
    }
    fn close(self) -> Result<(), SeamError> {
        Ok(Store::close(self)?)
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
    /// A grant to the key, with its author entries.
    Grant {
        /// The grant's operation ID.
        id: OpId,
        /// The actor and the kind of each author entry.
        authors: Vec<(ActorId, ActorKind)>,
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
/// pages. The rule is the ledger's alone, so every entry reaches it with its
/// kind and nothing is left out here. No lease, branch or capability filter.
#[derive(Debug, Default)]
pub struct AuthorRows {
    grants: Vec<(OpId, Vec<(ActorId, ActorKind)>)>,
    revoked: HashSet<OpId>,
}

/// How one grant to a key stands among the others.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GrantNow {
    /// Something revokes it.
    pub revoked: bool,
    /// The key would have a default author without it, and has none (D145, D147). Whether a
    /// lease has ended does not matter to that.
    pub takes_default_author: bool,
}

impl AuthorRows {
    /// Takes one row. A revocation of a grant that no row names is kept
    /// harmlessly: it can only revoke what it names.
    pub fn push(&mut self, row: AuthorRow) {
        match row {
            AuthorRow::Grant { id, authors } => self.grants.push((id, authors)),
            AuthorRow::Revocation { grant } => {
                self.revoked.insert(grant);
            }
        }
    }

    /// The author read over every row taken so far.
    pub fn read(&self) -> AuthorRead {
        self.read_but(None)
    }

    /// How this grant stands, if a row names it.
    pub fn standing(&self, grant: OpId) -> Option<GrantNow> {
        let is_there = self.grants.iter().any(|(id, _)| *id == grant);
        is_there.then(|| GrantNow {
            revoked: self.revoked.contains(&grant),
            takes_default_author: self.read_but(Some(grant)).author.is_some()
                && self.read().author.is_none(),
        })
    }

    fn read_but(&self, left_out: Option<OpId>) -> AuthorRead {
        let mut author = AuthorGrants::default();
        let grants = self.grants.iter();
        for (id, authors) in grants.filter(|(id, _)| Some(*id) != left_out) {
            if author
                .add(self.revoked.contains(id), authors.iter().copied())
                .is_break()
            {
                break;
            }
        }
        author.read()
    }
}
