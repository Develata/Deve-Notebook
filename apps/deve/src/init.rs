//! Owner initialization. One configuration lock surrounds one exclusive store
//! handle; the first request is frozen before presentation or settlement.
mod chain;
mod record;

use crate::key_file::Publish;
use crate::{
    device::{DeviceKey, DeviceKeyError, KeyStore},
    drill::Verified,
    identity_ipc::{HostError, HostPlace},
    identity_store::{Entry, IdentityStore, Opener, SeamError, SubmitError},
    key_file::{LeftoverTemps, in_time},
    paper_card::PaperCard,
    root_file::{self, Ask, InitRootError, UnlockOptions},
    root_payload::RootPayload,
    root_signer::{RootSignError, RootSigner},
};
use chain::Chain;
use deve_ledger::{
    Descriptor, key_is_valid,
    store::{
        Clock, Receipt, ReceiptState, RequestStatus, Settlement, StoreError, codec::RequestKey,
        identity::AuthorRead,
    },
};
use deve_local::key_file::{Directory, Refused, sync_parent};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, Caps, Frontier, Grant, IntentId, OpId, ProposalScope, RepoId,
    SignerKey,
};
use record::{First, Link, Record};
use std::{
    cell::Cell,
    ffi::CStr,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::DirBuilderExt,
    },
    path::{Path, PathBuf},
    time::Instant,
};

// A realpath, the largest legal request and the record's fixed-size fields.
pub(crate) const RECORD_READ_LIMIT: u64 =
    crate::entries::REQUEST_LIMIT + libc::PATH_MAX as u64 + 256;

/// Locations are caller-supplied. The trusted configuration lives outside the store.
pub struct Locations<'a> {
    /// Private device key directory (shared between repositories).
    pub device: &'a Path,
    /// Private per-repository configuration directory.
    pub config: &'a Path,
    /// Root file in a trusted directory.
    pub root: &'a Path,
    /// Store directory.
    pub store: &'a Path,
}

/// How the owner handled the card in this invocation.
pub enum Presented {
    /// The owner saw the card and skipped the drill.
    Shown,
    /// An independent re-entry succeeded.
    Verified(Verified),
}

/// Create a repository or attach a restored machine to an existing identity.
pub enum Mode<'a> {
    /// Create or resume; labels default to owner and local-device.
    Create {
        /// Optional label for the first person.
        person: Option<&'a str>,
        /// Optional label for the first device.
        device: Option<&'a str>,
        /// Synchronous card presentation, before first submission.
        presenter: &'a mut dyn FnMut(PaperCard) -> Result<Presented, CardRefused>,
    },
    /// Independent owner-supplied pin. The root and ledger must already exist.
    Adopt(RepoId),
}

/// The card was not accepted for presentation.
#[derive(Debug, thiserror::Error)]
#[error("card presentation refused")]
pub struct CardRefused;

/// Verified identifiers returned when this machine no longer has the creating key.
#[derive(Debug)]
pub struct ChangedDevice {
    /// Verified person named by the frozen grant.
    pub actor: ActorId,
    /// Verified grant operation.
    pub grant: OpId,
    /// Whether that grant is admitted (P6, O4: the request's status is the
    /// old key's to read). `None` when there is no device key, or no host
    /// could be reached or could answer: the cause is not kept, and adopt
    /// mode meets it again and reports it.
    pub admitted: Option<bool>,
}

/// What an adopt found of the owner's old first-grant record (P6, O4).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OldRecord {
    /// This configuration has no `init.request`.
    Absent,
    /// It has one that passes structure but fails the full check; the adoption
    /// goes on without it.
    Unreadable,
    /// It passes the full check.
    Verified {
        /// The owner's person.
        actor: ActorId,
        /// The first grant's operation ID.
        grant: OpId,
        /// Whether that grant is admitted.
        admitted: bool,
    },
}

/// Completion of the selected mode.
#[derive(Debug)]
pub enum Initialized {
    /// The first grant has a matching committed receipt.
    Created {
        /// Trusted repository pin.
        repo: RepoId,
        /// Device public key.
        device: SignerKey,
        /// Owner's person ID.
        actor: ActorId,
        /// The author of edits made in files on this device. Absent in a grant that was made
        /// before D121.
        editor: Option<ActorId>,
        /// First grant's operation ID.
        grant: OpId,
        /// Durable proof of settlement.
        receipt: Box<Receipt>,
    },
    /// The existing store has been opened under the owner's trusted pin.
    Adopted {
        /// Trusted repository pin.
        repo: RepoId,
        /// Machine's device key.
        device: SignerKey,
        /// Current author read for this device.
        author: AuthorRead,
        /// The old record's state, from the check made before the store.
        old_record: OldRecord,
    },
}

/// Recoverable init refusals and underlying filesystem or store failures.
#[derive(Debug, thiserror::Error)]
pub enum InitError {
    /// The trusted configuration is incomplete or invalid.
    #[error("RepoConfigCorrupt")]
    RepoConfigCorrupt,
    /// The checksum, request, signature or first grant's shape did not verify.
    #[error("InitRecordCorrupt")]
    InitRecordCorrupt,
    /// The verified first request belongs to a missing or different device key.
    #[error("InitDeviceChanged")]
    InitDeviceChanged(Box<ChangedDevice>),
    /// A recorded instance differs from the currently resolved store path.
    #[error("InitInstanceMismatch")]
    InitInstanceMismatch,
    /// There is no first request to recover from.
    #[error("InitNoRecord")]
    InitNoRecord,
    /// The first request was not rejected, so nothing may replace it.
    #[error("InitNotRejected")]
    InitNotRejected,
    /// The old receipt could not be given, so nothing was published.
    #[error("the receipt of the rejected request could not be given")]
    NotGiven,
    /// [`UnlockOptions::until`] has passed.
    #[error("the time ran out")]
    Deadline,
    /// The first grant cannot be frozen or sent on a nonempty ledger.
    #[error("InitLedgerNotEmpty")]
    InitLedgerNotEmpty,
    /// Restore the ledger from backup: it is missing, or the store of a configuration that
    /// adopted its repository has nothing in it.
    #[error("LedgerLost")]
    LedgerLost,
    /// Independent identities differ.
    #[error("IdentityConflict")]
    IdentityConflict,
    /// The verified request received a terminal refusal or unexpectedly waits.
    #[error("first grant did not commit: {0:?}")]
    Settlement(Box<Settlement>),
    /// P4 §A root-key handling failed.
    #[error(transparent)]
    Root(#[from] InitRootError),
    /// The device key could not be read or created.
    #[error(transparent)]
    Device(#[from] DeviceKeyError),
    /// A file of the configuration failed.
    #[error(transparent)]
    Io(io::Error),
    /// The system failed on the store's directory.
    #[error(transparent)]
    StoreIo(io::Error),
    /// The system has no random bytes.
    #[error(transparent)]
    Random(io::Error),
    /// The root signer refused the first grant.
    #[error(transparent)]
    Sign(#[from] RootSignError),
    /// The card presenter declined.
    #[error(transparent)]
    Card(#[from] CardRefused),
    /// A storage error occurred.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The host gave no answer.
    #[error(transparent)]
    Host(#[from] HostError),
}

impl From<io::Error> for InitError {
    fn from(error: io::Error) -> Self {
        match Refused::of(&error) {
            Some(Refused::Time) => Self::Deadline,
            _ => Self::Io(error),
        }
    }
}

impl From<SeamError> for InitError {
    fn from(error: SeamError) -> Self {
        match error {
            SeamError::Store(error) => InitError::Store(error),
            SeamError::Host(error) => InitError::Host(error),
        }
    }
}

fn checkpoint(_stage: &str) {
    #[cfg(test)]
    crate::test_support::checkpoint(_stage);
    #[cfg(feature = "testkit")]
    crate::steps::reached(_stage);
}

fn file_bytes(file: File, limit: u64) -> io::Result<Vec<u8>> {
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn existing(dir: &Directory, name: &CStr, limit: u64) -> Result<Option<Vec<u8>>, InitError> {
    match dir.open_input(name) {
        Ok(file) => {
            let bytes = file_bytes(file, limit)?;
            if bytes.len() as u64 > limit {
                return Err(corrupt_file(name));
            }
            Ok(Some(bytes))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn corrupt_file(name: &CStr) -> InitError {
    if chain::is_record(name) {
        InitError::InitRecordCorrupt
    } else {
        InitError::RepoConfigCorrupt
    }
}

/// Publish a file of the configuration, or adopt the one that is there if it is the same.
fn publish(
    dir: &Directory,
    name: &CStr,
    bytes: &[u8],
    until: Option<Instant>,
) -> Result<(), InitError> {
    let compare = |file: File| {
        if file_bytes(file, bytes.len() as u64)? != bytes {
            return Err(corrupt_file(name));
        }
        Ok(())
    };
    publish_with(dir, name, bytes, until, compare)
}

fn publish_with(
    dir: &Directory,
    name: &CStr,
    bytes: &[u8],
    until: Option<Instant>,
    existing: impl FnOnce(File) -> Result<(), InitError>,
) -> Result<(), InitError> {
    dir.publish(
        until,
        name,
        LeftoverTemps::Remove,
        existing,
        Ok(|f: &mut File| Ok(f.write_all(bytes)?)),
        |_, ()| Ok(()),
    )
}

fn random<const N: usize>() -> Result<[u8; N], InitError> {
    let mut b = [0; N];
    getrandom::getrandom(&mut b).map_err(|error| InitError::Random(io::Error::other(error)))?;
    Ok(b)
}

fn read_descriptor(bytes: &[u8]) -> Result<Descriptor, InitError> {
    let (root, nonce) = bytes
        .split_first_chunk::<32>()
        .ok_or(InitError::RepoConfigCorrupt)?;
    let root_key = SignerKey(*root);
    if !key_is_valid(&root_key) {
        return Err(InitError::RepoConfigCorrupt);
    }
    Ok(Descriptor {
        root_key,
        nonce: nonce.try_into().map_err(|_| InitError::RepoConfigCorrupt)?,
    })
}

/// The repository that a file of the configuration names.
fn named(dir: &Directory, name: &CStr) -> Result<Option<RepoId>, InitError> {
    let read = |bytes: Vec<u8>| {
        let id = bytes.try_into().map_err(|_| InitError::RepoConfigCorrupt)?;
        Ok(RepoId(id))
    };
    existing(dir, name, 32)?.map(read).transpose()
}

/// The pin and the descriptor of a configuration, as far as they were published.
fn identity(dir: &Directory) -> Result<(Option<RepoId>, Option<Descriptor>), InitError> {
    let pin = named(dir, c"repo.pin")?;
    let descriptor = existing(dir, c"repo.descriptor", 48)?
        .as_deref()
        .map(read_descriptor)
        .transpose()?;
    Ok((pin, descriptor))
}

/// The descriptor in the configuration at `config`, if it has one. It reads only.
pub fn trusted_descriptor(config: &Path) -> Result<Option<Descriptor>, InitError> {
    match Directory::open_private(config) {
        Ok(dir) => Ok(identity(&dir)?.1),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The marker of an adoption: the ID that its owner gave. Whoever knows it knows a
/// repository that exists, so nothing in this configuration begins one. It is there from
/// before the pin, which alone looks like a creation that was stopped.
const ADOPTED: &CStr = c"repo.adopted";

/// The configuration has to survive the loss of the store.
fn config_outside_store(places: &Locations<'_>) -> Result<(), InitError> {
    if let Ok(store_dir) = fs::canonicalize(places.store)
        && fs::canonicalize(places.config)?.starts_with(store_dir)
    {
        return Err(InitError::RepoConfigCorrupt);
    }
    Ok(())
}

/// This device's key, or `None` if it has none.
fn known_device(places: &Locations<'_>) -> Result<Option<SignerKey>, InitError> {
    match DeviceKey::open(places.device) {
        Ok(key) => Ok(Some(key.public_key())),
        Err(DeviceKeyError::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn open_existing<O: Opener>(opener: O, path: &Path, pin: RepoId) -> Result<O::Store, InitError> {
    opener.open(path, pin).map_err(|e| match e {
        SeamError::Store(StoreError::StoreMissing) => InitError::LedgerLost,
        SeamError::Store(StoreError::Io(io)) if io.kind() == io::ErrorKind::NotFound => {
            InitError::LedgerLost
        }
        other => other.into(),
    })
}

fn realpath(path: &Path) -> Result<PathBuf, InitError> {
    fs::canonicalize(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            InitError::LedgerLost
        } else {
            InitError::StoreIo(e)
        }
    })
}

/// The store path, which must be the one the record names.
fn recorded_instance(store: &Path, record: &Record) -> Result<PathBuf, InitError> {
    let instance = realpath(store)?;
    if instance.as_os_str().as_bytes() != record.instance {
        return Err(InitError::InitInstanceMismatch);
    }
    Ok(instance)
}

/// Open the store of a record, at the place that the record names.
fn open_recorded<O: Opener>(
    opener: O,
    store: &Path,
    record: &Record,
    pin: RepoId,
) -> Result<O::Store, InitError> {
    let instance = recorded_instance(store, record)?;
    checkpoint("instance-checked");
    let open = open_existing(opener, store, pin)?;
    if fs::canonicalize(store).ok().as_deref() != Some(instance.as_path()) {
        open.close()?;
        return Err(InitError::InitInstanceMismatch);
    }
    Ok(open)
}

/// Make the store, or open the one that is there. Gives its real path too.
fn open_new<O: Opener>(
    opener: O,
    store: &Path,
    desc: Descriptor,
    pin: RepoId,
) -> Result<(O::Store, PathBuf), InitError> {
    match fs::DirBuilder::new().mode(0o700).create(store) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(InitError::StoreIo(e)),
        _ => {}
    }
    checkpoint("store-directory");
    sync_parent(store).map_err(InitError::StoreIo)?;
    let instance = realpath(store)?;
    let store = opener.create(&instance, &desc, pin)?;
    checkpoint("store-open");
    Ok((store, instance))
}

/// How `init` reaches the repository's host, and starts one when none answers. It waits for
/// it until [`UnlockOptions::until`].
pub struct Launch<'a> {
    /// The `deve` executable to start.
    pub exe: &'a Path,
    /// `None` uses the account's default.
    pub runtime_dir: Option<&'a Path>,
}

/// What a run came to know, for whoever says how it ended.
#[derive(Debug, Default)]
pub struct Progress {
    /// The repository, once the root file was opened.
    pub repo: Cell<Option<RepoId>>,
    /// Whether its host was reached.
    pub reached: Cell<bool>,
    /// The first request, once it is durable and was checked.
    pub request: Cell<Option<FirstRequest>>,
    /// Whether an earlier run made the request.
    pub resumed: Cell<bool>,
}

/// What names a first request.
#[derive(Clone, Copy, Debug)]
pub struct FirstRequest {
    /// Its creating key and request ID.
    pub key: RequestKey,
    /// Its digest.
    pub digest: [u8; 32],
    /// The intent of its grant.
    pub intent: IntentId,
}

impl FirstRequest {
    fn of(entry: &Entry, first: &First) -> Self {
        Self {
            key: entry.key(),
            digest: entry.digest(),
            intent: first.intent,
        }
    }
}

/// Create or adopt through the repository's host. This process holds no store.
pub fn init(
    places: &Locations<'_>,
    mode: Mode<'_>,
    ask: &mut Ask<'_>,
    options: UnlockOptions,
    launch: Launch<'_>,
    progress: &Progress,
) -> Result<Initialized, InitError> {
    let host = host(places, launch, options);
    // The host stamps what it admits, so the seam's clock is not read.
    run(host, places, mode, ask, options, &|| None, progress)
}

/// Replace a first request that was rejected by a new one, which the next run in create mode
/// sends (P7, "A rejected first genesis"). `give` gets the old receipt, and says whether it
/// was given and flushed. The answer is the number of the new record.
pub fn recover_rejected(
    places: &Locations<'_>,
    ask: &mut Ask<'_>,
    options: UnlockOptions,
    launch: Launch<'_>,
    progress: &Progress,
    give: &mut dyn FnMut(&Receipt) -> bool,
) -> Result<(RepoId, u32), InitError> {
    let host = host(places, launch, options);
    recover(host, places, ask, options, progress, give)
}

fn host(places: &Locations<'_>, launch: Launch<'_>, options: UnlockOptions) -> HostPlace {
    HostPlace {
        exe: launch.exe.to_owned(),
        device_dir: places.device.to_owned(),
        runtime_dir: launch.runtime_dir.map(Path::to_owned),
        until: options.until.map(Into::into),
    }
}

/// A configuration under its lock, and what its files and the root file say.
struct Attached {
    dir: Directory,
    _lock: File,
    root: RootPayload,
    /// This device's key.
    key: Option<SignerKey>,
    /// The end of the command's time.
    until: Option<Instant>,
}

fn descriptor_of(root: &RootPayload) -> Descriptor {
    Descriptor {
        root_key: root.public_key(),
        nonce: root.nonce(),
    }
}

pub(crate) fn run<O: Opener>(
    opener: O,
    places: &Locations<'_>,
    mode: Mode<'_>,
    ask: &mut Ask<'_>,
    options: UnlockOptions,
    clock: Clock<'_>,
    progress: &Progress,
) -> Result<Initialized, InitError> {
    let until = options.until;
    in_time(until)?;
    let dir = Directory::open_or_create_private(places.config)?;
    checkpoint("config-directory");
    sync_parent(places.config)?;
    let _lock = dir.lock(c".init.lock", until)?;
    checkpoint("init-lock");
    config_outside_store(places)?;
    let (pin, descriptor) = identity(&dir)?;
    let adopted = named(&dir, ADOPTED)?;
    if let (Some(pin), Some(adopted)) = (pin, adopted)
        && pin != adopted
    {
        return Err(InitError::RepoConfigCorrupt);
    }
    // An adoption that was stopped before the pin knows the repository already.
    let known = pin.or(adopted);
    let chain = Chain::read(&dir)?;
    progress.resumed.set(chain.is_some());
    let adopt = matches!(mode, Mode::Adopt(_));
    let expected = match mode {
        Mode::Adopt(trusted) => {
            if known.is_some_and(|known| known != trusted)
                || (chain.as_ref()).is_some_and(|c| c.active().entry.repo() != trusted)
            {
                return Err(InitError::IdentityConflict);
            }
            Some(trusted)
        }
        Mode::Create { .. } if chain.is_some() && pin.is_none() => {
            return Err(InitError::RepoConfigCorrupt);
        }
        Mode::Create { .. } => known,
    };
    in_time(until)?;
    let key = if chain.is_some() && !adopt {
        known_device(places)?
    } else {
        Some(DeviceKey::open_or_create_until(places.device, until)?.public_key())
    };
    checkpoint("device-published");
    let root = root_file::open_or_create_asking(places.root, expected, descriptor, ask, options)?;
    checkpoint("root-published");
    let repo = root.repo_id();
    progress.repo.set(Some(repo));
    let descriptor = descriptor_of(&root);
    // Also one that is there: a killed adoption can have left it without an fsync, and a pin
    // that outlives it looks like a creation that was stopped.
    if adopt || adopted.is_some() {
        publish(&dir, ADOPTED, &repo.0, until)?;
        checkpoint("adoption-published");
    }
    publish(&dir, c"repo.pin", &repo.0, until)?;
    checkpoint("pin-published");
    publish(
        &dir,
        c"repo.descriptor",
        &[descriptor.root_key.0.as_slice(), &descriptor.nonce].concat(),
        until,
    )?;
    let at = Attached {
        dir,
        _lock,
        root,
        key,
        until,
    };
    match mode {
        Mode::Adopt(_) => adopt_store(opener, places, &at, chain.as_ref(), progress),
        Mode::Create {
            person,
            device,
            presenter,
        } => {
            let labels = Labels {
                person: person.unwrap_or("owner"),
                device: device.unwrap_or("local-device"),
            };
            let (mut store, start) = match chain {
                Some(chain) => (
                    open_own(opener, places, &at, &chain, progress)?,
                    Start::Record(chain),
                ),
                None if adopted.is_some() => return Err(lost(opener, places, repo, progress)?),
                None => {
                    in_time(until)?;
                    let (store, instance) = open_new(opener, places.store, descriptor, repo)?;
                    progress.reached.set(true);
                    (store, Start::New(instance, labels))
                }
            };
            let result = finish(&at, &mut store, start, presenter, clock, progress);
            store.close()?;
            result
        }
    }
}

/// Why nothing begins in a configuration that adopted its repository: that one's ledger is
/// lost, or it is there, and has a history.
fn lost<O: Opener>(
    opener: O,
    places: &Locations<'_>,
    repo: RepoId,
    progress: &Progress,
) -> Result<InitError, InitError> {
    realpath(places.store)?;
    let store = open_existing(opener, places.store, repo)?;
    progress.reached.set(true);
    let empty = store.empty()?;
    store.close()?;
    Ok(match empty {
        true => InitError::LedgerLost,
        false => InitError::InitLedgerNotEmpty,
    })
}

fn adopt_store<O: Opener>(
    opener: O,
    places: &Locations<'_>,
    at: &Attached,
    chain: Option<&Chain>,
    progress: &Progress,
) -> Result<Initialized, InitError> {
    let repo = at.root.repo_id();
    // An old record that fails its full check stops nothing here (P4b step 6, P6 O4): the
    // answer then says that it could not be read.
    let old = chain.map(|chain| chain.verified(repo, descriptor_of(&at.root)).ok());
    let device = at.key.expect("adopt opened a device key");
    realpath(places.store)?;
    let store = open_existing(opener, places.store, repo)?;
    progress.reached.set(true);
    let read = || {
        Ok(Initialized::Adopted {
            repo,
            device,
            old_record: match old {
                None => OldRecord::Absent,
                Some(None) => OldRecord::Unreadable,
                Some(Some(first)) => OldRecord::Verified {
                    actor: first.person.actor,
                    grant: first.grant,
                    admitted: store.grant_admitted(first.grant)?,
                },
            },
            author: store.author(device)?,
        })
    };
    let result = read();
    store.close()?;
    result
}

/// The store of a chain whose active request is this device's own. The records' full check
/// needs only the root, so it runs before any store is reached: with the device key missing
/// no host can open the store, and the verified identifiers could otherwise never be
/// reported (P6, "init and the identity commands").
fn open_own<O: Opener>(
    opener: O,
    places: &Locations<'_>,
    at: &Attached,
    chain: &Chain,
    progress: &Progress,
) -> Result<O::Store, InitError> {
    let repo = at.root.repo_id();
    let first = chain.verified(repo, descriptor_of(&at.root))?;
    let record = chain.active();
    if at.key == Some(record.entry.key().creating_key) {
        let store = open_recorded(opener, places.store, record, repo)?;
        progress.reached.set(true);
        return Ok(store);
    }
    // Another key's request cannot be read from a host, so it is answered here, with what a
    // host can tell.
    recorded_instance(places.store, record)?;
    // Without the key no host is started.
    let admitted = match at.key {
        None => None,
        Some(_) => match open_recorded(opener, places.store, record, repo) {
            Ok(store) => {
                progress.reached.set(true);
                let admitted = store.grant_admitted(first.grant).ok();
                // The report matters more than how the handle closed.
                let _ = store.close();
                admitted
            }
            Err(error @ (InitError::LedgerLost | InitError::InitInstanceMismatch)) => {
                return Err(error);
            }
            // No host can run.
            Err(_) => None,
        },
    };
    Err(InitError::InitDeviceChanged(Box::new(ChangedDevice {
        actor: first.person.actor,
        grant: first.grant,
        admitted,
    })))
}

/// What a first grant is to call its person, and its device with that one's editor.
struct Labels<'a> {
    person: &'a str,
    device: &'a str,
}

/// Where the first request comes from.
enum Start<'a> {
    /// An earlier run froze it.
    Record(Chain),
    /// It is made now, for the store at this real path.
    New(PathBuf, Labels<'a>),
}

/// Settle the active request.
fn finish(
    at: &Attached,
    store: &mut impl IdentityStore,
    start: Start<'_>,
    presenter: &mut dyn FnMut(PaperCard) -> Result<Presented, CardRefused>,
    clock: Clock<'_>,
    progress: &Progress,
) -> Result<Initialized, InitError> {
    let repo = at.root.repo_id();
    let chain = match start {
        Start::Record(chain) => chain,
        Start::New(instance, labels) => {
            if !store.empty()? {
                return Err(InitError::InitLedgerNotEmpty);
            }
            let device = at.key.expect("new init opened a device key");
            let instance = instance.into_os_string().into_vec();
            let record = first_record(&at.root, device, instance, None, labels)?;
            let bytes = record.encode()?;
            Chain::begin(record, bytes)
        }
    };
    // One that was there may not be durable yet.
    let (name, bytes) = chain.file();
    publish(&at.dir, &name, bytes, at.until)?;
    checkpoint("record-published");
    let first = chain.verified(repo, descriptor_of(&at.root))?;
    let entry = &chain.active().entry;
    let request = FirstRequest::of(entry, &first);
    progress.request.set(Some(request));
    let receipt = match settled(store, entry)? {
        Some(receipt) => receipt,
        None => {
            match presenter(PaperCard::encode(&at.root))? {
                Presented::Verified(v) if v.0 != repo => return Err(CardRefused.into()),
                _ => {}
            }
            checkpoint("card-returned");
            at.dir.sync()?;
            checkpoint("record-synced");
            if store.empty()? {
                in_time(at.until)?;
                send(store, entry, clock)?
            } else {
                // The host may have had this very request from a run that was killed, and
                // settled it while the card was shown.
                settled(store, entry)?.ok_or(InitError::InitLedgerNotEmpty)?
            }
        }
    };
    checkpoint("settled");
    Ok(Initialized::Created {
        repo,
        device: entry.key().creating_key,
        actor: first.person.actor,
        editor: first.editor.map(|editor| editor.actor),
        grant: first.grant,
        receipt: Box::new(receipt),
    })
}

/// An actor's ID that is not the root's, nor this one.
fn new_actor(taken: ActorId) -> Result<ActorId, InitError> {
    loop {
        let actor = ActorId(random()?);
        if actor != ActorId::ROOT && actor != taken {
            return Ok(actor);
        }
    }
}

/// A new first request: one person, and the external editor of the device (D121).
fn first_record(
    root: &RootPayload,
    grantee: SignerKey,
    instance: Vec<u8>,
    link: Option<Link>,
    labels: Labels<'_>,
) -> Result<Record, InitError> {
    let person = new_actor(ActorId::ROOT)?;
    let editor = new_actor(person)?;
    let mut authors = vec![
        AuthorEntry {
            actor: person,
            kind: ActorKind::Person,
            label: labels.person.into(),
        },
        AuthorEntry {
            actor: editor,
            kind: ActorKind::ExternalEditor,
            label: labels.device.into(),
        },
    ];
    authors.sort_by_key(|author| author.actor);
    let intent = IntentId(random()?);
    let key = RequestKey {
        creating_key: grantee,
        request_id: random()?,
    };
    let grant = Grant {
        grantee,
        authors,
        main: true,
        proposals: ProposalScope::Any,
        caps: Caps(Caps::ALL_V1),
        lease_term: 0,
        enrolment: None,
        label: labels.device.into(),
    };
    let frame = RootSigner::new(root).grant(intent, Frontier::root(), Frontier::root(), grant)?;
    Ok(Record {
        link,
        instance,
        entry: Entry::new(root.repo_id(), key, vec![frame]).expect("one G9-bounded frame"),
    })
}

/// What the host says of a request: its committed receipt, or `None` if it does not know it.
/// Every other answer ends the run.
fn settled(store: &impl IdentityStore, entry: &Entry) -> Result<Option<Receipt>, InitError> {
    match store.status(entry.key(), entry.digest())? {
        RequestStatus::Unknown => Ok(None),
        RequestStatus::Receipt(receipt) => committed(entry, Settlement::Receipt(receipt)).map(Some),
        RequestStatus::RequestConflict => {
            Err(InitError::Settlement(Box::new(Settlement::RequestConflict)))
        }
        // Status reports a live claim without its missing dependency list.
        RequestStatus::Waiting => Err(InitError::Settlement(Box::new(Settlement::Waiting {
            missing: Vec::new(),
        }))),
    }
}

fn send(
    store: &mut impl IdentityStore,
    entry: &Entry,
    clock: Clock<'_>,
) -> Result<Receipt, InitError> {
    let outcome = store.settle(entry, clock).map_err(|e| match e {
        SubmitError::InitLedgerNotEmpty => InitError::InitLedgerNotEmpty,
        SubmitError::JournalCorrupt => InitError::InitRecordCorrupt,
        SubmitError::Store(e) => e.into(),
        SubmitError::Host(e) => e.into(),
    })?;
    committed(entry, outcome)
}

/// The receipt, if this is the one of this request, and commits it.
fn committed(entry: &Entry, outcome: Settlement) -> Result<Receipt, InitError> {
    match outcome {
        Settlement::Receipt(receipt) if !entry.matches(&receipt) => {
            Err(InitError::Settlement(Box::new(Settlement::RequestConflict)))
        }
        Settlement::Receipt(receipt) if receipt.state == ReceiptState::Committed => Ok(receipt),
        other => Err(InitError::Settlement(Box::new(other))),
    }
}

/// [`recover_rejected`] over any store. Up to its last step it only reads, in the order in
/// which [`run`] checks the same things.
pub(crate) fn recover<O: Opener>(
    opener: O,
    places: &Locations<'_>,
    ask: &mut Ask<'_>,
    options: UnlockOptions,
    progress: &Progress,
    give: &mut dyn FnMut(&Receipt) -> bool,
) -> Result<(RepoId, u32), InitError> {
    let until = options.until;
    in_time(until)?;
    let dir = match Directory::open_private(places.config) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(InitError::InitNoRecord),
        opened => opened?,
    };
    sync_parent(places.config)?;
    let _lock = dir.lock(c".init.lock", until)?;
    let chain = Chain::read(&dir)?.ok_or(InitError::InitNoRecord)?;
    progress.resumed.set(true);
    config_outside_store(places)?;
    let (pin, descriptor) = identity(&dir)?;
    let pin = pin.ok_or(InitError::RepoConfigCorrupt)?;
    let key = known_device(places)?;
    let root = root_file::open_known(places.root, pin, descriptor, ask, options)?;
    progress.repo.set(Some(pin));
    let at = Attached {
        dir,
        _lock,
        root,
        key,
        until,
    };
    let store = open_own(opener, places, &at, &chain, progress)?;
    let result = replace(&at, &store, &chain, give, progress);
    store.close()?;
    result.map(|n| (pin, n))
}

/// Publish the record that replaces the active one, whose request was rejected.
fn replace(
    at: &Attached,
    store: &impl IdentityStore,
    chain: &Chain,
    give: &mut dyn FnMut(&Receipt) -> bool,
    progress: &Progress,
) -> Result<u32, InitError> {
    let active = chain.active();
    let entry = &active.entry;
    let receipt = match store.status(entry.key(), entry.digest())? {
        RequestStatus::Receipt(receipt)
            if entry.matches(&receipt) && receipt.state != ReceiptState::Committed =>
        {
            receipt
        }
        _ => return Err(InitError::InitNotRejected),
    };
    if !store.empty()? {
        return Err(InitError::InitLedgerNotEmpty);
    }
    let link = chain.next()?;
    let old = active.verified(at.root.repo_id(), descriptor_of(&at.root))?;
    progress.request.set(Some(FirstRequest::of(entry, &old)));
    let labels = Labels {
        person: &old.person.label,
        device: &old.label,
    };
    let key = entry.key().creating_key;
    let record = first_record(&at.root, key, active.instance.clone(), Some(link), labels)?;
    let bytes = record.encode()?;
    let new = Chain::begin(record, bytes);
    if !give(&receipt) {
        return Err(InitError::NotGiven);
    }
    checkpoint("receipt-given");
    let (name, bytes) = new.file();
    // The name was free under the lock, so whoever took it meanwhile is not `init`.
    let taken = |_: File| Err(InitError::InitRecordCorrupt);
    publish_with(&at.dir, &name, bytes, at.until, taken)?;
    checkpoint("recovery-published");
    Ok(link.n)
}
