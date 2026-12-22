//! Owner initialization. One configuration lock surrounds one exclusive store
//! handle; the first request is frozen before presentation or settlement.
mod record;

use crate::{
    device::{DeviceKey, DeviceKeyError, KeyStore},
    drill::Verified,
    identity_ipc::{HostError, HostPlace},
    identity_store::{Entry, IdentityStore, Opener, SeamError, SubmitError},
    key_file::{Directory, LeftoverTemps, parent_directory},
    paper_card::PaperCard,
    root_file::{self, InitRootError, Passphrase, UnlockOptions},
    root_signer::{RootSignError, RootSigner},
};
use deve_ledger::{
    Descriptor, key_is_valid,
    store::{
        Clock, Receipt, ReceiptState, RequestStatus, Settlement, StoreError, codec::RequestKey,
        identity::AuthorRead,
    },
};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, Caps, Frontier, Grant, IntentId, OpId, ProposalScope, RepoId,
    SignerKey,
};
use record::Record;
use std::{
    ffi::CStr,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::{ffi::OsStrExt, fs::DirBuilderExt},
    path::{Path, PathBuf},
    time::Duration,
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
    /// The first grant cannot be frozen or sent on a nonempty ledger.
    #[error("InitLedgerNotEmpty")]
    InitLedgerNotEmpty,
    /// Restore the missing ledger from backup.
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
    /// Filesystem or OS entropy failure.
    #[error(transparent)]
    Io(#[from] io::Error),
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
    if name == c"init.request" {
        InitError::InitRecordCorrupt
    } else {
        InitError::RepoConfigCorrupt
    }
}

fn publish(dir: &Directory, name: &CStr, bytes: &[u8]) -> Result<(), InitError> {
    let compare = |file: File| {
        if file_bytes(file, bytes.len() as u64)? != bytes {
            return Err(corrupt_file(name));
        }
        Ok(())
    };
    dir.publish(
        name,
        LeftoverTemps::Remove,
        compare,
        Ok(|f: &mut File| Ok(f.write_all(bytes)?)),
        |_, ()| Ok(()),
    )
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut b = [0; N];
    getrandom::getrandom(&mut b).map_err(io::Error::other)?;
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
            e.into()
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

fn open_store<O: Opener>(
    opener: O,
    places: &Locations<'_>,
    record: Option<&Record>,
    adopt: bool,
    desc: Descriptor,
    pin: RepoId,
) -> Result<(O::Store, PathBuf), InitError> {
    if adopt {
        let instance = realpath(places.store)?;
        return Ok((open_existing(opener, places.store, pin)?, instance));
    }
    if let Some(record) = record {
        let instance = recorded_instance(places.store, record)?;
        checkpoint("instance-checked");
        let store = open_existing(opener, places.store, pin)?;
        if fs::canonicalize(places.store).ok().as_deref() != Some(instance.as_path()) {
            store.close()?;
            return Err(InitError::InitInstanceMismatch);
        }
        return Ok((store, instance));
    }
    match fs::DirBuilder::new().mode(0o700).create(places.store) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
        _ => {}
    }
    checkpoint("store-directory");
    File::open(parent_directory(places.store))?.sync_all()?;
    let instance = realpath(places.store)?;
    let store = opener.create(&instance, &desc, pin)?;
    checkpoint("store-open");
    Ok((store, instance))
}

/// How `init` reaches the repository's host, and starts one when none answers.
pub struct Launch<'a> {
    /// The `deve` executable to start.
    pub exe: &'a Path,
    /// `None` uses the account's default.
    pub runtime_dir: Option<&'a Path>,
    /// The total time to reach a host.
    pub deadline: Duration,
}

/// Create or adopt through the repository's host. This process holds no store.
pub fn init(
    places: &Locations<'_>,
    mode: Mode<'_>,
    passphrase: Passphrase,
    unlock: UnlockOptions,
    launch: Launch<'_>,
) -> Result<Initialized, InitError> {
    let host = HostPlace {
        exe: launch.exe.to_owned(),
        device_dir: places.device.to_owned(),
        runtime_dir: launch.runtime_dir.map(Path::to_owned),
        deadline: launch.deadline,
    };
    // The host stamps what it admits, so the seam's clock is not read.
    run(host, places, mode, passphrase, unlock, &|| None)
}

pub(crate) fn run<O: Opener>(
    opener: O,
    places: &Locations<'_>,
    mode: Mode<'_>,
    passphrase: Passphrase,
    unlock: UnlockOptions,
    clock: Clock<'_>,
) -> Result<Initialized, InitError> {
    let dir = Directory::open_or_create_private(places.config)?;
    checkpoint("config-directory");
    File::open(parent_directory(places.config))?.sync_all()?;
    let _lock = dir.lock(c".init.lock")?;
    checkpoint("init-lock");
    if let Ok(store_dir) = fs::canonicalize(places.store)
        && fs::canonicalize(places.config)?.starts_with(store_dir)
    {
        return Err(InitError::RepoConfigCorrupt);
    }
    let pin = existing(&dir, c"repo.pin", 32)?
        .map(|b| {
            b.try_into()
                .map(RepoId)
                .map_err(|_| InitError::RepoConfigCorrupt)
        })
        .transpose()?;
    let descriptor = existing(&dir, c"repo.descriptor", 48)?
        .as_deref()
        .map(read_descriptor)
        .transpose()?;
    // A valid first grant fits G9; its instance is a local realpath. This bound
    // also prevents an untrusted length from requesting a multi-gigabyte read.
    let raw = existing(&dir, c"init.request", RECORD_READ_LIMIT)?;
    let record = raw.as_deref().map(Record::decode).transpose()?;
    let adopt = matches!(mode, Mode::Adopt(_));
    let expected = match mode {
        Mode::Adopt(trusted) => {
            if pin.is_some_and(|p| p != trusted)
                || record.as_ref().is_some_and(|r| r.entry.repo() != trusted)
            {
                return Err(InitError::IdentityConflict);
            }
            Some(trusted)
        }
        Mode::Create { .. } if record.is_some() && pin.is_none() => {
            return Err(InitError::RepoConfigCorrupt);
        }
        _ => pin,
    };
    let key = if record.is_some() && !adopt {
        match DeviceKey::open(places.device) {
            Ok(k) => Some(k.public_key()),
            Err(DeviceKeyError::Io(e)) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        }
    } else {
        Some(DeviceKey::open_or_create(places.device)?.public_key())
    };
    checkpoint("device-published");
    let root =
        root_file::open_or_create_for_init(places.root, expected, descriptor, passphrase, unlock)?;
    checkpoint("root-published");
    let repo = root.repo_id();
    let descriptor = Descriptor {
        root_key: root.public_key(),
        nonce: root.nonce(),
    };
    publish(&dir, c"repo.pin", &repo.0)?;
    checkpoint("pin-published");
    publish(
        &dir,
        c"repo.descriptor",
        &[descriptor.root_key.0.as_slice(), &descriptor.nonce].concat(),
    )?;
    // The record's full check needs only the pin and the descriptor, so it
    // runs before any store is reached, in both modes: with the device key
    // missing no host can open the store, and the verified identifiers could
    // otherwise never be reported (P6, "init and the identity commands").
    // Create stops on a record that fails it. Adopt never does (P4b step 6,
    // P6 O4): the answer then says that the old record could not be read.
    // `Some(None)`: an adopt found a record that fails it.
    let verified = match record.as_ref().map(|r| r.verified(repo, descriptor)) {
        Some(Err(error)) if !adopt => return Err(error),
        found => found.map(Result::ok),
    };
    // Another key's request cannot be read from a host, so a record under a
    // missing or another key is answered here, with what a host can tell.
    if let Some(record) = record.as_ref().filter(|_| !adopt)
        && key != Some(record.entry.key().creating_key)
    {
        let (actor, grant) = verified.flatten().expect("create checked the record");
        recorded_instance(places.store, record)?;
        // Without the key no host is started.
        let admitted = match key {
            None => None,
            Some(_) => match open_store(opener, places, Some(record), false, descriptor, repo) {
                Ok((store, _)) => {
                    let admitted = store.grant_admitted(grant).ok();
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
        return Err(InitError::InitDeviceChanged(Box::new(ChangedDevice {
            actor,
            grant,
            admitted,
        })));
    }
    let (mut store, instance) =
        open_store(opener, places, record.as_ref(), adopt, descriptor, repo)?;
    let result = (|| match mode {
        Mode::Adopt(_) => {
            let device = key.expect("adopt opened a device key");
            let old_record = match verified {
                None => OldRecord::Absent,
                Some(None) => OldRecord::Unreadable,
                Some(Some((actor, grant))) => OldRecord::Verified {
                    actor,
                    grant,
                    admitted: store.grant_admitted(grant)?,
                },
            };
            Ok(Initialized::Adopted {
                repo,
                device,
                author: store.author(device)?,
                old_record,
            })
        }
        Mode::Create {
            person,
            device,
            presenter,
        } => {
            let record = if let Some(record) = record {
                publish(
                    &dir,
                    c"init.request",
                    raw.as_deref().expect("decoded record"),
                )?;
                record
            } else {
                if !store.empty()? {
                    return Err(InitError::InitLedgerNotEmpty);
                }
                let grantee = key.expect("new init opened a device key");
                let record = first_record(&root, grantee, &instance, person, device)?;
                publish(&dir, c"init.request", &record.encode()?)?;
                record
            };
            checkpoint("record-published");
            let (actor, grant) = match verified.flatten() {
                Some(ids) => ids,
                // The record was made just now.
                None => record.verified(repo, descriptor)?,
            };
            let entry = &record.entry;
            let status = store.status(entry.key(), entry.digest())?;
            if let RequestStatus::Receipt(r) = &status
                && !entry.matches(r)
            {
                return Err(InitError::Settlement(Box::new(Settlement::RequestConflict)));
            }
            let receipt = finish_first(&dir, &mut store, &root, presenter, entry, status, clock)?;
            checkpoint("settled");
            Ok(Initialized::Created {
                repo,
                device: entry.key().creating_key,
                actor,
                grant,
                receipt: Box::new(receipt),
            })
        }
    })();
    store.close()?;
    result
}
fn first_record(
    root: &crate::root_payload::RootPayload,
    grantee: SignerKey,
    instance: &Path,
    person: Option<&str>,
    device: Option<&str>,
) -> Result<Record, InitError> {
    let mut actor = ActorId(random()?);
    while actor == ActorId::ROOT {
        actor = ActorId(random()?);
    }
    let intent = IntentId(random()?);
    let key = RequestKey {
        creating_key: grantee,
        request_id: random()?,
    };
    let grant = Grant {
        grantee,
        authors: vec![AuthorEntry {
            actor,
            kind: ActorKind::Person,
            label: person.unwrap_or("owner").into(),
        }],
        main: true,
        proposals: ProposalScope::Any,
        caps: Caps(Caps::ALL_V1),
        lease_term: 0,
        enrolment: None,
        label: device.unwrap_or("local-device").into(),
    };
    let frame = RootSigner::new(root).grant(intent, Frontier::root(), Frontier::root(), grant)?;
    Ok(Record {
        instance: instance.as_os_str().as_bytes().to_vec(),
        entry: Entry::new(root.repo_id(), key, vec![frame]).expect("one G9-bounded frame"),
    })
}

fn finish_first(
    dir: &Directory,
    store: &mut impl IdentityStore,
    root: &crate::root_payload::RootPayload,
    presenter: &mut dyn FnMut(PaperCard) -> Result<Presented, CardRefused>,
    entry: &Entry,
    status: RequestStatus,
    clock: Clock<'_>,
) -> Result<Receipt, InitError> {
    match status {
        RequestStatus::Receipt(r) if r.state == ReceiptState::Committed && entry.matches(&r) => {
            return Ok(r);
        }
        RequestStatus::Receipt(r) => {
            return Err(InitError::Settlement(Box::new(Settlement::Receipt(r))));
        }
        RequestStatus::RequestConflict => {
            return Err(InitError::Settlement(Box::new(Settlement::RequestConflict)));
        }
        RequestStatus::Waiting => {
            // Status reports a live claim without its missing dependency list.
            return Err(InitError::Settlement(Box::new(Settlement::Waiting {
                missing: Vec::new(),
            })));
        }
        RequestStatus::Unknown => {}
    }
    match presenter(PaperCard::encode(root))? {
        Presented::Verified(v) if v.0 != root.repo_id() => return Err(CardRefused.into()),
        _ => {}
    }
    checkpoint("card-returned");
    dir.sync()?;
    checkpoint("record-synced");
    if !store.empty()? {
        return Err(InitError::InitLedgerNotEmpty);
    }
    let outcome = store.settle(entry, clock).map_err(|e| match e {
        SubmitError::InitLedgerNotEmpty => InitError::InitLedgerNotEmpty,
        SubmitError::JournalCorrupt => InitError::InitRecordCorrupt,
        SubmitError::Store(e) => e.into(),
        SubmitError::Host(e) => e.into(),
    })?;
    match outcome {
        Settlement::Receipt(r) if r.state == ReceiptState::Committed && entry.matches(&r) => Ok(r),
        other => Err(InitError::Settlement(Box::new(other))),
    }
}
