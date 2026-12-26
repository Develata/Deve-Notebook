//! The identity seam over local IPC (P6, "init and the identity commands"):
//! this process holds no store, and a host answers every call.
//!
//! The seam is synchronous, and a caller may itself be inside a runtime. Each
//! call therefore runs on a short-lived thread that drives this handle's own
//! current-thread runtime.

use crate::{
    device::{DeviceKey, DeviceKeyError, Domain, KeyStore},
    identity_store::{
        AuthorRow, AuthorRows, CutError, Entry, IdentityStore, Opener, SeamCut, SeamError,
        SeamGrant, SubmitError,
    },
    key_file, launch,
    session::{self, CallError, HOST_WAIT, Refusal, Version, within},
    state,
};
use deve_ledger::{
    Descriptor,
    store::{
        Clock, Receipt, ReceiptState, RequestStatus, Settlement, StoreError,
        codec::{self, RequestKey},
        identity::{AuthorRead, Cut, Grants},
    },
};
use deve_model::{
    ActorId, ActorKind, BranchId, Frontier, OpId, RepoId, SignerKey,
    code::Code,
    request::RequestV1,
    wire::{self, At, Bytes, Call, Empty, ErrorCode, Reply, Signature},
};
use deve_protocol::{
    client::{Failure, Response},
    parts::UploadPlan,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashSet},
    io,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    thread,
};
use tokio::{runtime::Runtime, time::Instant};

/// How often a listing starts again because the host no longer held its
/// version.
const RESTARTS: u32 = 3;

/// How a host is reached, or started when none answers.
pub struct HostPlace {
    /// The `deve` executable to start.
    pub exe: PathBuf,
    /// The private directory of this device's key.
    pub device_dir: PathBuf,
    /// `None` uses the account's default.
    pub runtime_dir: Option<PathBuf>,
    /// The end of the command's time, which every call is bound to. `None` waits 30 s for a
    /// host, and without a limit for its answers.
    pub until: Option<Instant>,
}

/// Why a host gave no answer.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    /// No host could be reached or started.
    #[error("the host did not start: {0}")]
    Start(#[from] launch::StartError),
    /// The connection failed, or an answer was not of the protocol.
    #[error("the host connection failed: {0}")]
    Connection(#[from] Failure),
    /// A refusal that the seam has no own meaning for.
    #[error("the host refused: {}", .0.text)]
    Refused(Refusal),
    /// [`HostPlace::until`] has passed.
    #[error("the time ran out")]
    Deadline,
    /// An answer that a correct host cannot give.
    #[error("unexpected host answer: {0}")]
    Protocol(&'static str),
    /// The host reads and settles this device key's requests only.
    #[error("the request belongs to another device key")]
    ForeignKey,
    /// The device key could not be read.
    #[error(transparent)]
    Device(#[from] DeviceKeyError),
    /// The runtime could not be built.
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Why the client's runtime is gone before the handle is.
const RUNNING: &str = "the runtime lives as long as the handle";

type Peer = session::Client;

/// The client, and the runtime its socket belongs to.
struct Link {
    client: Peer,
    runtime: Option<Runtime>,
}

impl Drop for Link {
    fn drop(&mut self) {
        // Dropping a runtime blocks, which a caller's own runtime forbids.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// A repository reached through its host, under one bound session.
pub struct HostStore {
    repo: RepoId,
    key: SignerKey,
    until: Option<Instant>,
    link: RefCell<Link>,
}

/// `wait`, but no longer than the command has time.
async fn in_time<T>(until: Option<Instant>, wait: impl Future<Output = T>) -> Result<T, HostError> {
    within(until, wait).await.map_err(|_| HostError::Deadline)
}

/// Runs `job` on its own thread and waits for it.
fn on_thread<T: Send>(job: impl FnOnce() -> T + Send) -> T {
    thread::scope(|scope| match scope.spawn(job).join() {
        Ok(out) => out,
        Err(panic) => std::panic::resume_unwind(panic),
    })
}

fn refused(error: wire::Error<'_>) -> HostError {
    HostError::Refused(error.into())
}

fn unexpected(response: Response<'_>) -> HostError {
    match response {
        Response::Error(error) => refused(error),
        Response::Result(_) => HostError::Protocol("the reply of another method"),
    }
}

impl From<CallError> for HostError {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Connection(failure) => Self::Connection(failure),
            CallError::Refused(refusal) => Self::Refused(refusal),
            CallError::Unexpected(what) => Self::Protocol(what),
            CallError::NoBranch(_) => Self::Protocol("a branch that nobody asked for"),
        }
    }
}

fn started(error: launch::StartError) -> SeamError {
    match error {
        // The one start refusal that `init` reads: there is no store to open.
        launch::StartError::Failed { ref failure, .. } if failure.code == Code::StoreMissing => {
            StoreError::StoreMissing.into()
        }
        other => HostError::Start(other).into(),
    }
}

impl HostPlace {
    fn start(
        self,
        store: &Path,
        repo: RepoId,
        descriptor: Option<Descriptor>,
    ) -> Result<HostStore, SeamError> {
        let device = DeviceKey::open(&self.device_dir).map_err(HostError::from)?;
        let key = device.public_key();
        let instance = state::instance(store).map(|path| path.into_os_string().into_vec());
        let place = session::Place {
            exe: self.exe,
            store: store.to_owned(),
            instance: Bytes(instance.unwrap_or_default()),
            repo,
            device_dir: self.device_dir,
            runtime_dir: self.runtime_dir,
            uid: key_file::uid(),
            descriptor,
        };
        let until = self.until;
        on_thread(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(HostError::from)?;
            let client = runtime.block_on(async {
                let left = |until: Instant| until.saturating_duration_since(Instant::now());
                let limit = until.map_or(HOST_WAIT, left);
                if limit.is_zero() {
                    return Err(HostError::Deadline.into());
                }
                let started_client = session::start(place, limit, &mut false).await;
                let mut client = started_client.map_err(started)?;
                let sign = |message: &[u8; 99]| {
                    let signed = device.sign(Domain::LocalSession, message);
                    signed.ok().map(Signature)
                };
                let bound = in_time(until, client.bind(key, sign)).await?;
                match bound.map_err(HostError::from)? {
                    Response::Result(_) => {}
                    Response::Error(error) => return Err(refused(error).into()),
                }
                Ok::<_, SeamError>(client)
            })?;
            Ok(HostStore {
                repo,
                key,
                until,
                link: RefCell::new(Link {
                    client,
                    runtime: Some(runtime),
                }),
            })
        })
    }
}

impl Opener for HostPlace {
    type Store = HostStore;
    fn create(
        self,
        path: &Path,
        descriptor: &Descriptor,
        pin: RepoId,
    ) -> Result<HostStore, SeamError> {
        self.start(path, pin, Some(*descriptor))
    }
    fn open(self, path: &Path, pin: RepoId) -> Result<HostStore, SeamError> {
        self.start(path, pin, None)
    }
}

impl HostStore {
    fn with<T: Send, E: From<HostError> + Send>(
        &self,
        job: impl AsyncFnOnce(&mut Peer) -> Result<T, E> + Send,
    ) -> Result<T, E> {
        let mut link = self.link.borrow_mut();
        let Link { client, runtime } = &mut *link;
        let runtime = runtime.as_ref().expect(RUNNING);
        let until = self.until;
        on_thread(move || runtime.block_on(async { in_time(until, job(client)).await? }))
    }
}

impl HostStore {
    /// The device key that the session is bound to. What is sent here was created under it.
    pub fn key(&self) -> SignerKey {
        self.key
    }
}

impl IdentityStore for HostStore {
    fn repo(&self) -> RepoId {
        self.repo
    }

    fn empty(&self) -> Result<bool, SeamError> {
        self.with(async |client| {
            let call = Call::RepoStatus(Empty {});
            match client.call(&call).await.map_err(HostError::from)? {
                Response::Result(Reply::RepoStatus(status)) => {
                    Ok(matches!(status.state, wire::RepoState::Uninitialized))
                }
                other => Err(unexpected(other).into()),
            }
        })
    }

    fn status(&self, key: RequestKey, digest: [u8; 32]) -> Result<RequestStatus, SeamError> {
        if key.creating_key != self.key {
            return Err(HostError::ForeignKey.into());
        }
        self.with(async |client| {
            let call = Call::RequestStatus(wire::RequestStatus {
                request_id: key.request_id,
                digest,
            });
            match client.call(&call).await.map_err(HostError::from)? {
                Response::Result(Reply::RequestStatus(answer)) => Ok(match answer.outcome {
                    wire::StatusOutcome::Unknown => RequestStatus::Unknown,
                    wire::StatusOutcome::Waiting => RequestStatus::Waiting,
                    wire::StatusOutcome::RequestConflict => RequestStatus::RequestConflict,
                    wire::StatusOutcome::Receipt(r) => RequestStatus::Receipt(receipt(*r)),
                }),
                other => Err(unexpected(other).into()),
            }
        })
    }

    fn cut(&self, at: &Cut, grants: Grants) -> Result<SeamCut, CutError> {
        self.with(async |client| cut(client, at, grants).await)
    }

    fn author(&self, key: SignerKey) -> Result<AuthorRead, SeamError> {
        self.with(async |client| author(client, key).await)
    }

    fn grant_admitted(&self, grant: OpId) -> Result<bool, SeamError> {
        self.with(async |client| admitted(client, grant).await)
    }

    fn settle(&mut self, entry: &Entry, _clock: Clock<'_>) -> Result<Settlement, SubmitError> {
        // The host has its own clock.
        if entry.key().creating_key != self.key {
            return Err(HostError::ForeignKey.into());
        }
        self.with(async |client| submit(client, entry).await)
    }

    fn close(self) -> Result<(), SeamError> {
        // The host keeps the store; dropping the connection is the whole of it.
        Ok(())
    }
}

fn receipt(r: wire::Receipt) -> Receipt {
    Receipt {
        repo: r.repo,
        key: RequestKey {
            creating_key: r.creating_key,
            request_id: r.request_id,
        },
        digest: r.digest,
        state: match r.state {
            wire::ReceiptState::Committed => ReceiptState::Committed,
            wire::ReceiptState::Rejected(rejection) => ReceiptState::Rejected {
                code: rejection.code.name().to_owned(),
                failing: rejection.failing.map(|f| codec::Failing {
                    index: f.index,
                    op: f.op,
                }),
            },
        },
        op_count: r.op_count,
        detail_tag: r.detail_tag,
        detail_bytes: r.detail_bytes,
        fingerprint: r.fingerprint,
        inline_ops: r
            .ops
            .into_iter()
            .map(|op| codec::ReceiptOp {
                id: op.op,
                new: op.new,
            })
            .collect(),
        inline_detail: r.detail.map(|bytes| bytes.0),
    }
}

/// `entry.submit`, or a multipart upload when the entry is over one message.
async fn submit(client: &mut Peer, entry: &Entry) -> Result<Settlement, SubmitError> {
    let key = entry.key();
    let frames: Vec<&[u8]> = entry.frames().iter().map(Vec::as_slice).collect();
    let call = Call::EntrySubmit(wire::EntrySubmit {
        creating_key: key.creating_key,
        request_id: key.request_id,
        digest: entry.digest(),
        repo: entry.repo(),
        frames: wire::Frames::new(frames.iter().copied())
            .map_err(|_| HostError::Protocol("an entry without a frame"))?,
    });
    let response = match client.call(&call).await {
        Err(Failure::Size) => {
            let request = RequestV1::signed_entry(entry.repo(), &frames)
                .map_err(|_| HostError::Protocol("an entry without a frame"))?;
            let plan = UploadPlan::write(key.creating_key, key.request_id, &request)
                .ok_or(HostError::Protocol("an entry over the request limit"))?;
            client.upload(&plan).await
        }
        other => other,
    };
    let outcome = match response.map_err(HostError::from)? {
        Response::Result(Reply::EntrySubmit(answer) | Reply::WriteFinish(answer)) => answer.outcome,
        Response::Result(_) => {
            return Err(HostError::Protocol("the reply of another method").into());
        }
        Response::Error(error) => {
            return match error {
                wire::Error::InitLedgerNotEmpty(_) => Err(SubmitError::InitLedgerNotEmpty),
                wire::Error::RepositoryMismatch(_) => Ok(Settlement::RepositoryMismatch),
                wire::Error::RequestConflict(_) => Ok(Settlement::RequestConflict),
                wire::Error::NotInitialized(_) => Ok(Settlement::NotInitialized),
                other => Err(refused(other).into()),
            };
        }
    };
    match outcome {
        wire::WriteOutcome::Receipt(r) => Ok(Settlement::Receipt(receipt(*r))),
        wire::WriteOutcome::Waiting(waiting) => Ok(Settlement::Waiting {
            missing: missing(client, entry, &waiting).await?,
        }),
    }
}

/// Every page of `request.missing` of one judgment.
async fn missing(
    client: &mut Peer,
    entry: &Entry,
    waiting: &wire::Waiting,
) -> Result<Vec<OpId>, HostError> {
    let mut missing = Vec::new();
    let mut page = 0;
    while missing.len() < waiting.count as usize {
        let call = Call::RequestMissing(wire::RequestMissing {
            request_id: entry.key().request_id,
            digest: entry.digest(),
            judgment: waiting.judgment,
            page,
        });
        match client.call(&call).await? {
            // So the loop ends, whatever the host answers.
            Response::Result(Reply::RequestMissing(answer)) if !answer.missing.is_empty() => {
                missing.extend(answer.missing);
            }
            Response::Result(Reply::RequestMissing(_)) => {
                return Err(HostError::Protocol("a page of missing ops with none"));
            }
            other => return Err(unexpected(other)),
        }
        page += 1;
    }
    if missing.len() != waiting.count as usize {
        return Err(HostError::Protocol("more missing ops than counted"));
    }
    Ok(missing)
}

/// What `identity.grants` lists at one version, its rows put together again.
#[derive(Default)]
struct Listed {
    /// The governance heads at the version read.
    governance: Frontier,
    /// Each grant's author entries: the actor and its kind.
    grants: BTreeMap<OpId, Vec<(ActorId, ActorKind)>>,
    /// Each revocation and the grant it revokes. A row that is cut repeats it.
    revocations: BTreeMap<OpId, OpId>,
}

/// Why one pass over a listing ended.
enum Pass {
    /// The host no longer holds the version.
    Expired,
    Failed(CutError),
}

impl From<HostError> for Pass {
    fn from(error: HostError) -> Self {
        Pass::Failed(CutError::Seam(error.into()))
    }
}

impl From<Failure> for Pass {
    fn from(error: Failure) -> Self {
        HostError::from(error).into()
    }
}

impl From<CallError> for Pass {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Refused(refusal) => at_a_version(refusal),
            other => HostError::from(other).into(),
        }
    }
}

/// An error at a version: the two that a fresh read can put right, the one that
/// a caller reads, and the rest.
fn at_a_version(refusal: Refusal) -> Pass {
    match refusal.code {
        ErrorCode::FrontierRefExpired | ErrorCode::PageCursorInvalidFrontierUnknown => {
            Pass::Expired
        }
        ErrorCode::UnknownBase => Pass::Failed(CutError::UnknownBase(None)),
        _ => HostError::Refused(refusal).into(),
    }
}

/// One pass: the first page fixes the version, and later pages name its
/// reference. Without `rows`, only the first page is read, for its governance
/// heads.
async fn pass(
    client: &mut Peer,
    at: &Cut,
    grantee: Option<SignerKey>,
    rows: bool,
) -> Result<Listed, Pass> {
    let version = match at {
        Cut::Tip => Version::Tip,
        Cut::Frontier(heads) => Version::Heads(heads.clone()),
    };
    let mut at = session::at(client, &version).await?;
    let mut listed = Listed::default();
    let mut governance;
    let mut page: Option<wire::Token> = None;
    let mut seen = HashSet::new();
    loop {
        let call = Call::IdentityGrants(wire::IdentityGrants {
            at: at.clone(),
            grantee,
            page: page.take(),
        });
        let (next, named, last) = match client.call(&call).await? {
            Response::Result(Reply::IdentityGrants(answer)) => {
                for row in answer.rows {
                    match row.payload {
                        wire::GrantPayload::Grant(grant) => listed
                            .grants
                            .entry(row.op_id)
                            .or_default()
                            .extend(grant.authors.iter().map(|a| (a.actor, a.kind))),
                        wire::GrantPayload::Revocation(revocation) => {
                            listed.revocations.insert(row.op_id, revocation.grant);
                        }
                    }
                }
                (answer.next, answer.version.frontier_ref, answer.governance)
            }
            Response::Result(_) => {
                return Err(HostError::Protocol("the reply of another method").into());
            }
            Response::Error(error) => return Err(at_a_version(error.into())),
        };
        at = At::FrontierRef(named);
        // One set on every page; the latest reference is the live one.
        governance = last;
        match next {
            Some(token) if rows => {
                // A position that comes back would list for ever.
                if !seen.insert(token.0.clone()) {
                    return Err(HostError::Protocol("a page token that repeats").into());
                }
                page = Some(token);
            }
            _ => break,
        }
    }
    listed.governance = session::heads(client, &governance).await?;
    Ok(listed)
}

/// A whole listing at one version, read again when the host drops it.
async fn listing(
    client: &mut Peer,
    at: &Cut,
    grantee: Option<SignerKey>,
    rows: bool,
) -> Result<Listed, CutError> {
    for _ in 0..=RESTARTS {
        match pass(client, at, grantee, rows).await {
            Ok(listed) => return Ok(listed),
            Err(Pass::Failed(error)) => return Err(error),
            Err(Pass::Expired) => {}
        }
    }
    Err(CutError::Seam(
        HostError::Protocol("the version expired on every read").into(),
    ))
}

async fn cut(client: &mut Peer, at: &Cut, grants: Grants) -> Result<SeamCut, CutError> {
    let (grantee, rows) = match grants {
        Grants::None => (None, false),
        Grants::Key(key) => (Some(key), true),
        Grants::One(_) => (None, true),
    };
    let listed = listing(client, at, grantee, rows).await?;
    let wanted: BTreeSet<OpId> = match grants {
        Grants::None => BTreeSet::new(),
        Grants::Key(_) => listed.grants.keys().copied().collect(),
        Grants::One(id) => listed.grants.keys().copied().filter(|&g| g == id).collect(),
    };
    let mut revocations: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
    // In revocation ID order, so each grant's list is sorted.
    for (revocation, grant) in &listed.revocations {
        revocations.entry(*grant).or_default().push(*revocation);
    }
    Ok(SeamCut {
        heads: listed.governance,
        grants: wanted
            .into_iter()
            .map(|id| SeamGrant {
                revocations: revocations.remove(&id).unwrap_or_default(),
                id,
            })
            .collect(),
    })
}

/// `view.inclusion` on main at the tip (P6, O4).
async fn admitted(client: &mut Peer, grant: OpId) -> Result<bool, SeamError> {
    let call = Call::ViewInclusion(wire::ViewInclusion {
        branch: BranchId::MAIN,
        at: At::Tip,
        ops: vec![grant],
    });
    match client.call(&call).await.map_err(HostError::from)? {
        Response::Result(Reply::ViewInclusion(answer)) => match answer.answers.as_slice() {
            [one] => Ok(!matches!(one.state, wire::InclusionState::Unknown)),
            _ => Err(HostError::Protocol("not one answer for one op").into()),
        },
        other => Err(unexpected(other).into()),
    }
}

/// Whether a grant to this key is revoked at the tip.
pub(crate) async fn revoked(
    client: &mut Peer,
    grantee: SignerKey,
    grant: OpId,
) -> Result<bool, CutError> {
    let cut = cut(client, &Cut::Tip, Grants::Key(grantee)).await?;
    match cut.grants.iter().find(|found| found.id == grant) {
        Some(found) => Ok(!found.revocations.is_empty()),
        None => Err(HostError::Protocol("the listing does not have the grant").into()),
    }
}

/// N9's read over the wire: the same accumulator as the ledger's own.
async fn author(client: &mut Peer, key: SignerKey) -> Result<AuthorRead, SeamError> {
    Ok(author_rows(client, key).await?.read())
}

/// What decides the default author of a key at the tip.
pub(crate) async fn author_rows(
    client: &mut Peer,
    key: SignerKey,
) -> Result<AuthorRows, SeamError> {
    let listed = match listing(client, &Cut::Tip, Some(key), true).await {
        Ok(listed) => listed,
        Err(CutError::Seam(error)) => return Err(error),
        Err(CutError::UnknownBase(_)) => {
            return Err(HostError::Protocol("no such version at the tip").into());
        }
    };
    let mut rows = AuthorRows::default();
    for (id, authors) in listed.grants {
        rows.push(AuthorRow::Grant { id, authors });
    }
    for grant in listed.revocations.into_values() {
        rows.push(AuthorRow::Revocation { grant });
    }
    Ok(rows)
}
