//! One Unix host for the repositories of a device. The process entry owns the umask and panic hook.
mod answer;
mod boot;
mod engine;
mod folder;
mod instance;
mod lease;
pub mod log;
mod missing;
mod read;
mod receipt;
mod serve;
mod settle;
mod signals;
pub(crate) mod size;
mod stream;
mod suspects;
mod table;
/// Peer attempts, host turns and disposable comparison storage.
#[cfg_attr(not(test), allow(dead_code, reason = "no Open authority until 5-5"))]
pub mod sync {
    mod comparison;
    #[cfg(all(test, feature = "testkit"))]
    pub(super) mod harness;
    mod intake;
    pub(super) mod parking;
    pub(super) mod peer;
    mod places;
    pub(super) mod resources;
    pub mod scratch;
    mod session;
}
#[cfg(test)]
#[path = "../../tests/common/grant.rs"]
mod test_grant;
#[cfg(test)]
mod test_probe;
mod token;
mod versions;
mod write;

use deve_ledger::{
    Descriptor,
    store::{Options, Store, StoreError},
};
use deve_model::{RepoId, wire::StartFailure};
use deve_protocol::limits::HostLimits;
pub use missing::MissingLimits;
#[cfg(feature = "owner")]
pub(crate) use read::grant_of;
pub use read::{PageUnits, ReadLimits};
#[cfg(feature = "owner")]
pub(crate) use receipt::receipt as receipt_of;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
pub use token::{
    ALIAS_PAGE_BYTES, AliasPage, LIVE_CURSOR_BYTES, LiveCursor, MAX_READ_PAGE_BYTES, PagePosition,
    PageShape, ReadPage, TokenError,
};
use tokio::{
    net::UnixStream,
    runtime::{Builder, Runtime},
    sync::oneshot,
};
pub use versions::{
    HEADS_PER_PAGE, Held, NoSuchPage, VersionError, VersionLimits, Versions, fingerprint,
};

/// D137 (1). Check the host high water through the final reads in run A.
const VIEW_BYTES: u64 = 72 << 20;
const REPLICA_BYTES: u64 = 96 << 20;

/// A request to open one repository. Only init can also create it.
#[derive(Clone)]
pub struct Repository {
    /// Existing store directory.
    pub store: PathBuf,
    /// External repository pin.
    pub repo: RepoId,
    /// The repository's public descriptor (B2): the root's *public* key and the
    /// nonce, never a secret. Only `init` supplies it. With it the host creates
    /// the store when none exists (S1 §1), with the same pin check as an open;
    /// without it the host only opens one.
    pub descriptor: Option<Descriptor>,
}
/// Inputs fixed for one device process.
#[derive(Clone)]
pub struct Config {
    /// A named manual start can request an opening before publication.
    pub initial: Option<Repository>,
    /// Directory containing device.key.
    pub device_dir: PathBuf,
    /// Only the account default may be created.
    pub runtime_dir: Option<PathBuf>,
    /// Admission and transport bounds.
    pub limits: HostLimits,
    /// Host-wide waiting judgments.
    pub missing: MissingLimits,
    /// Issued versions and the size of a page.
    pub reads: ReadLimits,
    /// Bytes of views the engine may keep between calls. Without them every
    /// page of a stream replays its document.
    pub view_budget: u64,
    /// Bytes of judging replicas the ledger may keep between requests, by its
    /// estimate. At zero every write reloads its document from the log. A
    /// default of 96 MiB follows D137 (1).
    pub replica_budget: u64,
    /// Local redb cache budget in bytes.
    pub cache_bytes: usize,
    memory: Option<size::Allowance>,
    /// Enable idle shutdown.
    pub spawned: bool,
    /// Time after the last lease. Capacity pressure can end it earlier.
    pub grace: Duration,
    /// Time after which a device that has everything keeps no store open.
    pub quiet: Duration,
    /// Continuous time with no instances or connections.
    pub idle: Duration,
    /// Shared deadline for flushing replies and closing transports.
    pub drain: Duration,
}

impl Config {
    /// A manually started host with the D137 transport and drain defaults.
    pub fn new(store: PathBuf, repo: RepoId, device_dir: PathBuf) -> Self {
        Self {
            initial: Some(Repository {
                store,
                repo,
                descriptor: None,
            }),
            ..Self::device(device_dir)
        }
    }
    /// Listen with no open stores until the first hello.
    pub fn device(device_dir: PathBuf) -> Self {
        Self {
            initial: None,
            device_dir,
            runtime_dir: None,
            limits: HostLimits::default(),
            missing: MissingLimits::default(),
            reads: ReadLimits::default(),
            view_budget: VIEW_BYTES,
            replica_budget: REPLICA_BYTES,
            cache_bytes: Options::default().cache_bytes / 2,
            memory: None,
            spawned: false,
            grace: Duration::from_secs(60),
            quiet: Duration::from_secs(10),
            idle: Duration::from_secs(600),
            drain: Duration::from_secs(5),
        }
    }
}

/// The CLI may journal a whole text because the matching host always
/// starts its product engine with the signed v1 limits (D136).
pub const WHOLE_TEXT: bool = true;

/// One stop request.
pub enum Stop {
    /// Use in a dedicated process, before starting other threads. It owns
    /// SIGTERM, SIGINT and SIGHUP for the whole process: it resets their
    /// dispositions to the default, so that an inherited SIG_IGN can neither
    /// discard a stop nor the waiter's own wake, and it leaves them blocked on
    /// the calling thread until the process exits.
    Signals,
    /// Sending or dropping the sender stops the host.
    Channel(oneshot::Receiver<()>),
}

/// Synchronous barriers for observing lifecycle and dispatch ordering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
#[non_exhaustive]
pub enum Point {
    Arguments,
    Device,
    Opening,
    StoreOpened,
    StoreClosed,
    FolderStart,
    FolderReply,
    FolderEnded,
    EngineBuilt,
    BeforePublish,
    Published,
    Ready,
    Draining,
    SocketRemoved,
    Closed,
    Grace,
    IdleArmed,
    IdleExpired,
    Waiting,
    Reserved,
    Rejected,
    Queued,
    Status,
    BindQueued,
    SessionOpened,
    SessionSwitched(u64),
    Disconnected,
    Dropped,
    Halt(u64),
    Answer(u64),
    Page(u64),
    Bound(u64),
    Close(u64),
}

/// Called on the thread reaching each point.
pub trait Hooks: Send + Sync {
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    fn instance_failed(&self, _error: StoreError) {}
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    fn folder_start(&self) {}
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    fn folder_clock(&self, elapsed: u64) -> u64 {
        elapsed
    }
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    fn folder_events(&self) -> std::io::Result<bool> {
        Ok(true)
    }
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    fn folder_scan(&self, _now: u64) {}
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    fn folder_overflow(&self) -> bool {
        false
    }

    /// A test can block here until its observer has inspected the state.
    fn reached(&self, point: Point);
    /// Final entry-specific preparation after publication, before announcing ready.
    fn before_ready(&self) -> io::Result<()> {
        Ok(())
    }
}
impl Hooks for () {
    fn reached(&self, _: Point) {}
}

#[cfg(feature = "testkit")]
type SignerWrapper =
    Box<dyn FnOnce(crate::device::DeviceKey) -> Box<dyn deve_core::DeviceSigner + Send> + Send>;
#[cfg(feature = "testkit")]
type EngineTuner = Box<dyn FnOnce(&mut deve_core::Engine) + Send>;

/// Runs what it is given on the engine thread, once.
#[cfg(feature = "testkit")]
type EngineScope = Box<dyn FnOnce(&mut dyn FnMut()) + Send>;

/// The challenge of each connection: fresh bytes from the OS. A fixed one
/// would allow replay of a session proof on a later connection to the same
/// repository. The product has nothing that replaces it.
fn os_challenge(out: &mut [u8; 32]) -> io::Result<()> {
    getrandom::getrandom(out).map_err(io::Error::other)
}

/// Runtime services, explicitly supplied even in tests.
pub struct Env {
    /// Override for tests only, behind `testkit`: without it the host draws
    /// every challenge from the OS (`os_challenge`).
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub challenge: fn(&mut [u8; 32]) -> io::Result<()>,
    /// For tests only, behind `testkit`, to inject signing failures after
    /// opening the real key.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub wrap_signer: Option<SignerWrapper>,
    /// For tests only, behind `testkit`, to configure the engine before its
    /// worker starts.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub tune_engine: Option<EngineTuner>,
    /// For tests only, behind `testkit`, to run the engine thread's loop
    /// inside the ledger's thread-local faults and observers.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub engine_scope: Option<EngineScope>,
    /// Test-only thread-local observers surrounding the physical open.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub opening_scope: Option<EngineScope>,
    /// Ledger startup policy.
    pub options: Options<'static>,
    /// Unix milliseconds, or None if unavailable.
    pub clock: Box<dyn Fn() -> Option<u64> + Send + Sync>,
    /// Times the anchor checks for the log's report (S1 §11).
    pub anchor_clock: fn() -> Instant,
    /// Optional JSON-lines startup reports.
    pub pipe: Option<Box<dyn Write + Send>>,
    /// Best-effort local startup diagnostics, never sent over the wire.
    pub diagnostics: Box<dyn Write + Send>,
    /// Shutdown source.
    pub stop: Stop,
    /// Current-thread runtime with I/O and time enabled.
    pub runtime: Runtime,
    /// Credentials of the connected peer.
    pub peer_uid: fn(&UnixStream) -> io::Result<u32>,
    /// Already bound listener for library callers. They own its pathname and
    /// cleanup. The product always publishes its own checked endpoint.
    pub listener: Option<std::os::unix::net::UnixListener>,
    /// Stale-socket replacement barrier.
    pub before_unlink: Box<dyn FnOnce() + Send>,
    /// Host barriers.
    pub hooks: Arc<dyn Hooks>,
}
impl Env {
    /// Construct the dedicated host's services. The entry supplies its pipe.
    pub fn product() -> io::Result<Self> {
        Ok(Self {
            #[cfg(feature = "testkit")]
            challenge: os_challenge,
            #[cfg(feature = "testkit")]
            wrap_signer: None,
            #[cfg(feature = "testkit")]
            tune_engine: None,
            #[cfg(feature = "testkit")]
            engine_scope: None,
            #[cfg(feature = "testkit")]
            opening_scope: None,
            options: Options::default(),
            clock: Box::new(|| {
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .ok()?
                    .as_millis()
                    .try_into()
                    .ok()
            }),
            anchor_clock: Instant::now,
            pipe: None,
            diagnostics: Box::new(io::stderr()),
            stop: Stop::Signals,
            runtime: Builder::new_current_thread()
                .enable_io()
                .enable_time()
                .build()?,
            peer_uid: |stream| Ok(stream.peer_cred()?.uid()),
            listener: None,
            before_unlink: Box::new(|| {}),
            hooks: Arc::new(()),
        })
    }
}

#[cfg(feature = "testkit")]
#[test]
fn product_uses_fresh_challenges_and_the_device_itself() {
    let env = Env::product().unwrap();
    let mut first = [0; 32];
    let mut second = [0; 32];
    (env.challenge)(&mut first).unwrap();
    (env.challenge)(&mut second).unwrap();
    assert_ne!(first, second);
    assert!(env.wrap_signer.is_none());
    assert!(env.tune_engine.is_none());
    assert!(env.engine_scope.is_none());
}

/// The first startup refusal or a failure after publication.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// Also reported on the readiness pipe.
    #[error("host start failed: {failure:?}")]
    Start {
        /// Public failure, unchanged on the pipe.
        failure: StartFailure,
        /// Local context for steps without a distinct wire code.
        cause: Option<String>,
    },
    /// Listener failure.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// Socket removal failed.
    #[error(transparent)]
    Remove(#[from] deve_local::endpoint::Refusal),
    /// Store failure while serving or closing.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<StartFailure> for RunError {
    fn from(failure: StartFailure) -> Self {
        Self::Start {
            failure,
            cause: None,
        }
    }
}

/// `deve recover` (`docs/work/2-p6.md`, H7): rebuild every derived table of a
/// store no host holds, from its primary rows. The failure carries the code a
/// start would give.
pub fn recover(store: &Path, repo: RepoId) -> Result<(), StartFailure> {
    Store::recover_derived(store, repo, Options::default()).map_err(boot::store_failure)
}

/// Verify a private copy of a stopped store without changing the original.
pub fn check(store: &Path, repo: RepoId) -> Result<(), StartFailure> {
    Store::check(store, repo, |source| {
        use crate::key_file::Publish;
        use deve_local::key_file::{Directory, check_private_file};
        let dir = Directory::open_followed(&std::env::temp_dir())?;
        if dir.inside(&[source])? {
            return Err(io::Error::other("scratch directory is inside the store"));
        }
        let (mut name, file) = dir.create_temp(b".deve-check-")?;
        name.remove()?;
        check_private_file(&file)?;
        Ok(file)
    })
    .map_err(boot::store_failure)
}

/// Run to completion on the calling thread, outside any async runtime.
/// The entry must have a private umask (0077) before starting the host.
pub fn run(config: Config, mut env: Env) -> Result<(), RunError> {
    let mut pipe = boot::Pipe(env.pipe.take());
    let mut diagnostics = std::mem::replace(&mut env.diagnostics, Box::new(io::sink()));
    let result = boot::run(config, env, &mut pipe);
    if let Err(RunError::Start { failure, cause }) = &result {
        if let Some(cause) = cause {
            let _ = writeln!(diagnostics, "deve host: {cause}").and_then(|()| diagnostics.flush());
        }
        pipe.send(deve_model::wire::PipeEvent::Failed(failure.clone()));
    }
    result
}
