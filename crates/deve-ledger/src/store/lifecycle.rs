//! Publication, locking and opening checks (S1 §1).

#[cfg(unix)]
pub(super) mod check;

#[cfg(feature = "testkit")]
use super::Point;
use super::bytes::{self, Reader};
use super::disk::{ReadRows, Tab, WriteRows};
use super::{
    Clock, CommitInfo, Limits, Options, Result, Store, StoreError, commits, engine, guard,
    immediate, stop::Stop,
};
use crate::decode::{AdmittedRow, parse_admitted};
use crate::{
    Decoded, Descriptor, Error, LedgerError, RULES_V1, decode_body, key_is_valid, repo_id,
    rules_version,
};
use deve_model::{RepoId, SignerKey, Target};
use redb::{
    Builder, Database, ReadableDatabase, ReadableTable, StorageBackend, backends::FileBackend,
};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::ops::Bound::Unbounded;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FINAL: &str = "ledger.redb";
const LOCK: &str = ".ledger.redb.lock";
pub(super) const CACHE_BYTES: usize = 64 * 1024 * 1024;

pub(super) fn create(
    directory: &Path,
    descriptor: &Descriptor,
    pin: RepoId,
    options: Options<'_>,
    clock: Clock<'_>,
) -> Result<Store> {
    let directory = directory.canonicalize()?;
    let lock = publication_lock(&directory)?;
    remove_leftovers(&directory)?;
    let exists = directory.join(FINAL).try_exists()?;
    if !exists {
        if repo_id(&descriptor.root_key, &descriptor.nonce) != pin {
            return Err(LedgerError::DescriptorMismatch.into());
        }
        if !key_is_valid(&descriptor.root_key) {
            return Err(LedgerError::InvalidRootKey.into());
        }
    }
    let versions = Versions::new(options)?;
    if !exists {
        initialize(&directory, descriptor, pin, options)?;
    }
    open_locked(&directory, lock, pin, options, versions, clock, false).map(|(store, _)| store)
}

pub(super) fn open(
    directory: &Path,
    pin: RepoId,
    options: Options<'_>,
    clock: Clock<'_>,
    capture: bool,
) -> Result<(Store, Option<CommitInfo>)> {
    let versions = Versions::new(options)?;
    let directory = directory.canonicalize().map_err(missing)?;
    unused(&directory)?;
    let lock = || publication_lock(&directory);
    #[cfg(feature = "store-metrics")]
    let lock = || super::metrics_open::timed(|p| &mut p.lock, lock);
    let lock = lock()?;
    open_locked(&directory, lock, pin, options, versions, clock, capture)
}

fn missing(error: io::Error) -> StoreError {
    if error.kind() == io::ErrorKind::NotFound {
        StoreError::StoreMissing
    } else {
        error.into()
    }
}

/// Refuses a directory that holds neither a store nor the lock a creator
/// takes before it writes one, so that a wrong path gets no file.
fn unused(directory: &Path) -> Result<()> {
    if !directory.join(FINAL).try_exists()? && !directory.join(LOCK).try_exists()? {
        return Err(StoreError::StoreMissing);
    }
    Ok(())
}

fn publication_lock(directory: &Path) -> Result<File> {
    let file = writable().create(true).open(directory.join(LOCK))?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::PublicationLockBefore);
    file.lock().map_err(StoreError::LocksUnsupported)?;
    Ok(file)
}

pub(super) fn writable() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

fn open_locked(
    directory: &Path,
    lock: File,
    pin: RepoId,
    options: Options<'_>,
    versions: Versions,
    clock: Clock<'_>,
    capture: bool,
) -> Result<(Store, Option<CommitInfo>)> {
    #[cfg(any(feature = "testkit", feature = "store-metrics"))]
    let io = Default::default();
    let stopped = Arc::new(Stop::default());
    let db = connect_existing(
        directory,
        lock,
        &stopped,
        #[cfg(feature = "testkit")]
        options.lock_fault,
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        &io,
    )?;
    #[cfg(feature = "testkit")]
    let observations = super::testkit::Observations::new(options.a3_counting);
    let (root_key, old_limits, tree, held, retained_delivery_bytes, pool) = {
        let primary = || {
            let txn = db.begin_read()?;
            let (root_key, old) = binding(&txn, pin)?;
            let rows = ReadRows::read(&txn)?;
            if options
                .limits
                .fields()
                .into_iter()
                .zip(old.fields())
                .any(|(new, old)| new < old)
            {
                return Err(StoreError::LimitsLowered);
            }
            let check = || super::disk::check_frame_count(&rows);
            #[cfg(feature = "store-metrics")]
            let check = || super::metrics_open::timed(|p| &mut p.frame_count, check);
            check()?;
            rows.check_admission_counts()?;
            Ok::<_, StoreError>((root_key, old, rows))
        };
        #[cfg(feature = "store-metrics")]
        let primary = || super::metrics_open::timed(|p| &mut p.primary, primary);
        let (root_key, old, rows) = stopped.checked(primary())?;
        let load = || engine::load_tree(&rows, &versions, Target::Tree);
        #[cfg(feature = "testkit")]
        let load = || observations.load(load);
        #[cfg(feature = "store-metrics")]
        let load = || super::metrics_open::timed(|p| &mut p.tree, load);
        let tree = stopped.checked(load())?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::OpenTreeInstall);
        let scans = || {
            Ok::<_, StoreError>((
                super::reads::held_docs(&rows)?,
                commits::retained_bytes(&rows)?,
                super::pool::Pool::scan(&rows, &versions, root_key)?,
            ))
        };
        #[cfg(feature = "store-metrics")]
        let scans = || super::metrics_open::timed(|p| &mut p.scans, scans);
        let (held, retained_bytes, pool) = stopped.checked(scans())?;
        (root_key, old, tree, held, retained_bytes, pool)
    };
    let mut store = Store {
        db: super::reader::DatabaseOwner::new(db),
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        io,
        repo: pin,
        root_key,
        versions,
        limits: options.limits,
        budget: options.delivery,
        retained_delivery_bytes,
        pool,
        rights: None,
        entropy: options.entropy,
        tree,
        held,
        stopped,
        hot: super::hot::Hot::new(options.replica_budget),
        command_reads: Default::default(),
        anchor_timer: None,
        #[cfg(feature = "testkit")]
        settlement_fault: Default::default(),
        #[cfg(feature = "testkit")]
        observations,
        #[cfg(feature = "testkit")]
        rebuild_fault: None,
    };
    let info = if options.limits != old_limits {
        let (_, info) = store.run_delivery_with(
            clock,
            #[cfg(feature = "testkit")]
            |_| super::CrashContent::Raise(options.limits),
            #[cfg(feature = "store-metrics")]
            None,
            #[cfg(feature = "store-metrics")]
            None,
            |engine| {
                if capture {
                    engine.capture_commit_info();
                }
                engine.raise()
            },
        )?;
        info
    } else {
        None
    };
    Ok((store, info))
}

fn connect_existing(
    directory: &Path,
    lock: File,
    stopped: &Arc<Stop>,
    #[cfg(feature = "testkit")] lock_fault: Option<super::LockFault>,
    #[cfg(any(feature = "testkit", feature = "store-metrics"))] io: &std::sync::Arc<
        super::backend::Counts,
    >,
) -> Result<Database> {
    let final_path = directory.join(FINAL);
    fs::metadata(&final_path).map_err(missing)?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::OpenDirectorySyncBefore);
    sync_directory(directory)?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::OpenDirectorySyncAfter);

    let file = writable().open(final_path).map_err(missing)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() == 0 {
        return Err(StoreError::StoreCorrupt("invalid ledger.redb file"));
    }
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::RedbOpenBefore);
    let db = connect(
        file,
        Some(directory),
        stopped,
        #[cfg(feature = "testkit")]
        lock_fault,
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        io,
    )?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::RedbOpenAfter);

    drop(lock);
    Ok(db)
}

pub(super) fn binding(txn: &redb::ReadTransaction, pin: RepoId) -> Result<(SignerKey, Limits)> {
    let meta = Tab::Meta.open(txn)?;
    let required = |key: &'static [u8], name| meta.get(key)?.ok_or(StoreError::StoreCorrupt(name));
    let schema = meta
        .get(b"schema".as_slice())?
        .ok_or(StoreError::StoreCorrupt("meta.schema"))?;
    let schema = u32::from_be_bytes(bytes::fixed(bytes::payload(schema.value())?)?);
    if schema != 1 {
        return Err(StoreError::SchemaUnsupported(schema));
    }
    let row = required(b"descriptor", "meta.descriptor")?;
    let mut reader = Reader::versioned(row.value())?;
    let root_key = SignerKey(reader.array()?);
    let nonce = reader.array()?;
    reader.finish()?;
    let row = required(b"repo", "meta.repo")?;
    let stored_id = RepoId(bytes::fixed(bytes::payload(row.value())?)?);
    if repo_id(&root_key, &nonce) != stored_id {
        return Err(StoreError::StoreCorrupt("descriptor binding"));
    }
    if stored_id != pin {
        return Err(StoreError::PinMismatch);
    }
    if !key_is_valid(&root_key) {
        return Err(StoreError::StoreCorrupt("descriptor root key"));
    }
    Ok((
        root_key,
        Limits::decode(required(b"limits", "meta.limits")?.value())?,
    ))
}

pub(super) fn recover(directory: &Path, pin: RepoId, options: Options<'_>) -> Result<()> {
    let versions = Versions::new(options)?;
    let directory = directory.canonicalize().map_err(missing)?;
    unused(&directory)?;
    let stopped = Arc::new(Stop::default());
    let db = connect_existing(
        &directory,
        publication_lock(&directory)?,
        &stopped,
        #[cfg(feature = "testkit")]
        options.lock_fault,
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        &Default::default(),
    )?;
    let check = || -> Result<()> {
        let txn = db.begin_read()?;
        binding(&txn, pin)?;
        for tab in Tab::PRIMARY {
            tab.open(&txn)?;
        }
        Ok(())
    };
    stopped.checked(check())?;
    stopped.checked(super::rebuild::rebuild(
        &db,
        &versions,
        options.entropy,
        #[cfg(feature = "testkit")]
        None,
        #[cfg(feature = "testkit")]
        false,
    ))?;
    stopped.checked(db.close().map_err(StoreError::from))
}

fn connect(
    file: File,
    directory: Option<&Path>,
    stopped: &Arc<Stop>,
    #[cfg(feature = "testkit")] lock_fault: Option<super::LockFault>,
    #[cfg(any(feature = "testkit", feature = "store-metrics"))] io: &std::sync::Arc<
        super::backend::Counts,
    >,
) -> Result<Database> {
    let backend = FileBackend::new(file);
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::LockProbeBefore);
    let lock = || {
        let try_lock = || backend.try_lock_range(Unbounded, Unbounded);
        #[cfg(feature = "testkit")]
        let try_lock = || match lock_fault {
            Some(super::LockFault::Lock) => Err(io::Error::other("injected lock error").into()),
            _ => try_lock(),
        };
        if !try_lock().map_err(|e| StoreError::LocksUnsupported(e.into()))? {
            return Err(StoreError::StoreLocked);
        }
        let unlock = backend.unlock_range(Unbounded, Unbounded);
        #[cfg(feature = "testkit")]
        let unlock = match lock_fault {
            Some(super::LockFault::Unlock) => Err(io::Error::other("injected unlock error").into()),
            _ => unlock,
        };
        unlock.map_err(|e| StoreError::LocksUnsupported(e.into()))?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::LockProbeAfter);
        Ok(())
    };
    #[cfg(feature = "store-metrics")]
    let lock = || super::metrics_open::timed(|p| &mut p.lock, lock);
    lock()?;
    #[cfg(any(feature = "testkit", feature = "store-metrics"))]
    let backend = super::backend::ObservedFile::new(backend, io.clone());
    let (backend, full, proof) = guard::Guard::new(backend, directory, stopped.clone())?;
    let db = open_guarded(backend, full, stopped)?;
    proof.opened();
    Ok(db)
}

fn open_guarded(backend: impl StorageBackend, full: bool, stopped: &Stop) -> Result<Database> {
    let mut builder = Builder::new();
    builder.set_cache_size(CACHE_BYTES);
    #[cfg(feature = "testkit")]
    super::damage::configure(&mut builder);
    builder.set_check_integrity_on_open(full);
    #[cfg(feature = "testkit")]
    super::crash::configure(&mut builder);
    #[cfg(feature = "store-metrics")]
    super::metrics_open::configure(&mut builder);
    let connect = || builder.create_with_backend(backend);
    #[cfg(feature = "store-metrics")]
    let connect = || super::metrics_open::timed(|p| &mut p.redb, connect);
    stopped.checked(connect().map_err(|e| match e {
        redb::DatabaseError::DatabaseAlreadyOpen => StoreError::StoreLocked,
        redb::DatabaseError::Storage(redb::StorageError::Corrupted(_)) => {
            StoreError::StoreCorrupt("redb")
        }
        // redb reports a file that is no database as an I/O error of the kind
        // `InvalidData`, and only while it opens one. Later that kind is the
        // storage's own, so `class` does not read it.
        redb::DatabaseError::Storage(redb::StorageError::Io(ref error))
            if error.kind() == io::ErrorKind::InvalidData && stopped.disk.get().is_none() =>
        {
            StoreError::StoreCorrupt("redb")
        }
        other => other.into(),
    }))
}

fn initialize(
    directory: &Path,
    descriptor: &Descriptor,
    pin: RepoId,
    options: Options<'_>,
) -> Result<()> {
    let mut suffix = [0; 8];
    (options.entropy)(&mut suffix)?;
    let path = directory.join(format!(
        ".ledger.redb.{:016x}.tmp",
        u64::from_be_bytes(suffix)
    ));
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::TempCreateBefore);
    let file = writable().create_new(true).open(&path)?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::TempCreateAfter);
    let temp = Temp(path);
    let stopped = Arc::new(Stop::default());
    let db = connect(
        file,
        None,
        &stopped,
        #[cfg(feature = "testkit")]
        options.lock_fault,
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        &Default::default(),
    )?;
    stopped.checked(initialize_meta(&db, descriptor, pin, options))?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::TempCloseBefore);
    stopped.checked(db.close().map_err(StoreError::from))?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::TempCloseAfter);
    // In particular, a table left in a directory whose ledger was removed
    // cannot become the witness of a newly published database.
    guard::table::remove(directory)?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::LinkBefore);
    fs::hard_link(&temp.0, directory.join(FINAL))?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::LinkAfter);
    fs::remove_file(&temp.0)?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::UnlinkAfter);
    sync_directory(directory)?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::CreateDirectorySyncAfter);
    Ok(())
}

fn initialize_meta(
    db: &Database,
    descriptor: &Descriptor,
    pin: RepoId,
    options: Options<'_>,
) -> Result<()> {
    #[cfg(feature = "testkit")]
    super::crash::begin();
    let txn = immediate(db)?;
    {
        let mut rows = WriteRows::write(&txn)?;
        let mut value = bytes::writer(49);
        value.bytes(&descriptor.root_key.0);
        value.bytes(&descriptor.nonce);
        rows.put(Tab::Meta, b"schema", &bytes::value(&1u32.to_be_bytes()))?;
        rows.put(Tab::Meta, b"descriptor", &value.finish())?;
        rows.put(Tab::Meta, b"repo", &bytes::value(&pin.0))?;
        rows.put(Tab::Meta, b"limits", &options.limits.encode())?;
        commits::reset(&mut rows, None, options.entropy)?;
        super::reach::reset(&mut rows)?;
    }
    #[cfg(feature = "testkit")]
    super::crash::content(super::CrashContent::Meta, &|| None);
    super::commit(txn)
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn remove_leftovers(directory: &Path) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(hex) = name
            .to_str()
            .and_then(|n| n.strip_prefix(".ledger.redb."))
            .and_then(|n| n.strip_suffix(".tmp"))
        else {
            continue;
        };
        if hex.len() == 16 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

pub(super) fn sync_directory(directory: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        return OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(directory)?
            .sync_all();
    }
    #[cfg(not(windows))]
    File::open(directory)?.sync_all()
}

pub(super) fn os_entropy(buffer: &mut [u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Read;
        File::open("/dev/urandom")?.read_exact(buffer)
    }
    #[cfg(not(unix))]
    {
        let _ = buffer;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "supply a platform entropy provider",
        ))
    }
}

#[derive(Clone)]
pub(super) struct Versions {
    pub(super) supported: Vec<u16>,
    #[cfg(feature = "testkit")]
    simulated: Vec<u16>,
}

enum Decoder {
    V1,
    #[cfg(feature = "testkit")]
    Simulated,
}

impl Decoder {
    fn checked(self, body: &[u8]) -> std::result::Result<Decoded, Error> {
        match self {
            Self::V1 => decode_body(body),
            #[cfg(feature = "testkit")]
            Self::Simulated => crate::decode_body_with_rules1_grammar(body),
        }
    }

    fn admitted(
        self,
        body: &[u8],
        signer_is_valid: impl FnOnce(&SignerKey) -> bool,
    ) -> std::result::Result<AdmittedRow, Error> {
        match self {
            Self::V1 => parse_admitted(body, signer_is_valid),
            #[cfg(feature = "testkit")]
            Self::Simulated => parse_admitted(body, signer_is_valid),
        }
    }
}

impl Versions {
    pub(super) fn new(options: Options<'_>) -> Result<Self> {
        if let Some(&v) = options.supported.iter().find(|&&v| v != RULES_V1) {
            return Err(StoreError::NoDecoder(v));
        }
        let mut supported = options.supported.to_vec();
        #[cfg(feature = "testkit")]
        {
            if options.simulated.contains(&0) {
                return Err(StoreError::NoDecoder(0));
            }
            supported.extend_from_slice(options.simulated);
        }
        supported.sort_unstable();
        supported.dedup();
        Ok(Self {
            supported,
            #[cfg(feature = "testkit")]
            simulated: options.simulated.to_vec(),
        })
    }

    pub(super) fn incoming(&self, body: &[u8]) -> std::result::Result<Decoded, Error> {
        self.decoder(rules_version(body, &self.supported)?)?
            .checked(body)
    }

    pub(super) fn stored(&self, body: &[u8]) -> Result<Decoded> {
        let decoded = self.stored_with(body, Decoder::checked)?;
        #[cfg(feature = "testkit")]
        if matches!(decoded.op.payload, deve_model::Payload::Grant(_)) {
            super::crash::count_hook(|c| c.stored_grants += 1);
        }
        Ok(decoded)
    }

    pub(super) fn stored_admitted(
        &self,
        body: &[u8],
        signer_is_valid: impl FnOnce(&SignerKey) -> bool,
    ) -> Result<AdmittedRow> {
        self.stored_with(body, |decoder, body| {
            decoder.admitted(body, signer_is_valid)
        })
    }

    fn stored_with<T>(
        &self,
        body: &[u8],
        decode: impl FnOnce(Decoder, &[u8]) -> std::result::Result<T, Error>,
    ) -> Result<T> {
        let version = u16::from_be_bytes(bytes::fixed(
            body.get(..2)
                .ok_or(StoreError::StoreCorrupt("rules prefix"))?,
        )?);
        self.decoder(version)
            .and_then(|decoder| decode(decoder, body))
            .map_err(|_| StoreError::StoreCorrupt("stored op body"))
    }

    fn decoder(&self, version: u16) -> std::result::Result<Decoder, Error> {
        if version == RULES_V1 {
            return Ok(Decoder::V1);
        }
        #[cfg(feature = "testkit")]
        if self.simulated.contains(&version) {
            return Ok(Decoder::Simulated);
        }
        Err(Error::UnsupportedRules(version))
    }
}
