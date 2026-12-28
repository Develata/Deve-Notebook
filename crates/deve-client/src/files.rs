//! The private directory is shared by the application's windows. Its
//! advisory lock is held through the last write, even during shutdown.
mod commands;
mod overview;
mod rejected;
mod replace;
pub(crate) use commands::CommandStore;
pub use commands::TreeCommands;
pub use overview::{Overview, Refusal, SavedDocument, TextSize};
pub(crate) use rejected::Writing;
pub use rejected::{Record, RejectedRequest};

use crate::{
    Address,
    backup::{Backup, FileId},
    identity::random,
};
use deve_editor::Kept;
use deve_model::RepoId;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// The client could not keep its private files safely.
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    /// Another process owns this directory.
    #[error("ClientLocked")]
    Locked,
    /// A backup could not be read. Retry the opening after repair.
    #[error("BackupUnreadable: {0}")]
    Unreadable(PathBuf),
    /// The disk did not take the operation.
    #[error("ClientIo: {0}")]
    Io(#[from] io::Error),
}

/// A read without a host. No statement about inclusion can be made here.
#[derive(Debug)]
pub struct Saved {
    /// Intact, unclaimed or live texts, all marked.
    pub texts: Vec<Kept>,
    /// Unreadable files kept for inspection or a newer client.
    pub unreadable: Vec<PathBuf>,
}

/// Open once for a private application directory outside system backups.
/// Share this handle with the client and any offline readers.
#[derive(Clone)]
pub struct Files(Arc<Directory>);

struct Directory {
    home: PathBuf,
    _lock: File,
    // The canonical repository, branch and document prefix scopes file IDs.
    active: Mutex<BTreeMap<String, Claims>>,
    trees: Mutex<BTreeSet<RepoId>>,
    #[cfg(test)]
    fail_tree_sync: std::sync::atomic::AtomicBool,
}

// A living window holds its own ID and every unfinished predecessor.
type Claims = BTreeSet<FileId>;

fn retire(active: &mut Claims, found: &mut Vec<FileId>) {
    for old in found.drain(..) {
        active.remove(&old);
    }
}

fn sync_file(file: &File) -> io::Result<()> {
    file.sync_all()?;
    #[cfg(all(test, unix))]
    tests::SYNCS.with_borrow_mut(|calls| calls.push(file.metadata().unwrap().file_type()));
    Ok(())
}

fn sync(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    sync_file(&File::open(path)?)?;
    #[cfg(not(unix))]
    let _ = path; // Directory flush is still open on Windows.
    Ok(())
}

// A request is limited to 16 MiB, but a backup can inherit many drafts
// (including unbounded deletions), and S2 §1.5 caps detail pages, not
// their sum. Use S2 §4.3's entire assembly budget (64 MiB) for one offline
// buffer. This is a local read limit. Neither writer may truncate to it.
fn read_offline(path: &Path) -> io::Result<(fs::Metadata, Vec<u8>)> {
    use std::io::Read;

    if !path.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut file = File::open(path)?;
    let info = file.metadata()?;
    if !info.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let bound = deve_protocol::limits::HostLimits::default()
        .wire
        .assemblies_bytes;
    if info.len() > bound {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let len = info.len() as usize;
    let mut data = Vec::new();
    data.try_reserve_exact(len)
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    data.resize(len, 0);
    file.read_exact(&mut data)?;
    if file.read(&mut [0])? != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok((info, data))
}

fn options() -> OpenOptions {
    let mut opts = File::options();
    opts.read(true).write(true);
    #[cfg(unix)]
    opts.mode(0o600);
    opts
}

fn directory(home: &Path, flush: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    match builder.create(home) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if !home.symlink_metadata()?.is_dir() {
                return Err(io::ErrorKind::NotADirectory.into());
            }
        }
        result => result?,
    }
    // Also on a reopen. The process which made it might have died here.
    if let Some(parent) = home.parent() {
        flush(parent)?;
    }
    Ok(())
}

pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(out, "{b:02x}").unwrap();
    }
    out
}

fn id(hex: &str) -> Option<FileId> {
    unhex(hex)
}

fn unhex<const N: usize>(hex: &str) -> Option<[u8; N]> {
    if hex.len() != N * 2
        || !hex
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return None;
    }
    let mut out = [0; N];
    for (byte, pair) in out.iter_mut().zip(hex.as_bytes().chunks_exact(2)) {
        *byte = u8::from_str_radix(str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

pub(crate) fn prefix(repo: RepoId, at: Address) -> String {
    format!("{}-{}-{}-", hex(&repo.0), hex(&at.branch.0), hex(&at.doc.0))
}

fn temporary(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .and_then(|s| s.strip_prefix(".client-")?.strip_suffix(".tmp"))
        .and_then(id)
        .is_some()
}

pub(super) struct Temp {
    pub file: File,
    path: Option<PathBuf>,
}

impl Temp {
    pub fn new(home: &Path) -> io::Result<Self> {
        let path = home.join(format!(
            ".client-{}.tmp",
            hex(&random().map_err(io::Error::other)?)
        ));
        let file = options().create_new(true).open(&path)?;
        Ok(Self {
            file,
            path: Some(path),
        })
    }

    pub fn publish(mut self, path: PathBuf) -> io::Result<()> {
        fs::rename(self.path.as_ref().unwrap(), path)?;
        self.path = None;
        Ok(())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

impl Files {
    /// Create the directory if absent. Its parent must exist. Use only
    /// one instance on Android, where std has no file lock.
    pub fn open(home: impl AsRef<Path>) -> Result<Self, FileError> {
        let home = std::path::absolute(home)?;
        directory(&home, sync)?;
        let lock = options()
            .create(true)
            .truncate(false)
            .open(home.join("client.lock"))?;
        #[cfg(not(target_os = "android"))]
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Err(FileError::Locked),
            Err(fs::TryLockError::Error(error)) => return Err(error.into()),
        }
        // A temporary file was never published. Only this process can
        // publish now, and none of its workers has yet started.
        for entry in fs::read_dir(&home)? {
            let entry = entry?;
            let name = entry.file_name();
            if temporary(&name) && entry.file_type()?.is_file() {
                fs::remove_file(entry.path())?;
            }
        }
        sync(&home)?;
        Ok(Self(Arc::new(Directory {
            home,
            _lock: lock,
            active: Mutex::default(),
            trees: Mutex::default(),
            #[cfg(test)]
            fail_tree_sync: Default::default(),
        })))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0.home
    }

    /// Disk I/O for the shell's recovery screen. Text from another store
    /// at this address is included, with the same warning as all the rest.
    pub fn saved(&self, repo: RepoId, at: Address) -> Result<Saved, FileError> {
        self.saved_with(repo, at, |path| fs::read(path))
    }

    fn saved_with(
        &self,
        repo: RepoId,
        at: Address,
        load: impl FnMut(&Path) -> io::Result<Vec<u8>>,
    ) -> Result<Saved, FileError> {
        let files = self.read_with(repo, at, None, load)?;
        Ok(Saved {
            texts: files.roots.into_iter().flat_map(Backup::offline).collect(),
            unreadable: files.unreadable,
        })
    }

    fn read_with(
        &self,
        repo: RepoId,
        at: Address,
        claiming: Option<&Claims>,
        mut load: impl FnMut(&Path) -> io::Result<Vec<u8>>,
    ) -> Result<Inventory, FileError> {
        // A writer may have replaced an entire generation between
        // listing and reading. Never mix that partial list into a retry.
        for _ in 0..4 {
            match self.scan(repo, at, claiming, &mut load) {
                Err(FileError::Io(e))
                    if e.kind() == io::ErrorKind::NotFound && self.path().is_dir() =>
                {
                    continue;
                }
                result => return result,
            }
        }
        Err(io::Error::from(io::ErrorKind::WouldBlock).into())
    }

    fn scan(
        &self,
        repo: RepoId,
        at: Address,
        claiming: Option<&Claims>,
        load: &mut impl FnMut(&Path) -> io::Result<Vec<u8>>,
    ) -> Result<Inventory, FileError> {
        let prefix = prefix(repo, at);
        let mut valid = BTreeMap::new();
        let mut unreadable = Vec::new();
        for entry in fs::read_dir(self.path())? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(suffix) = name
                .to_str()
                .and_then(|n| n.strip_prefix(&prefix)?.strip_suffix(".bak"))
            else {
                continue;
            };
            let Some(file) = id(suffix) else {
                unreadable.push(entry.path());
                continue;
            };
            if claiming.is_some_and(|active| active.contains(&file)) {
                continue;
            }
            let path = entry.path();
            // A transient read failure can hide either end of a takeover.
            // Only a reader that leaves the entire chain alone may skip it.
            let bytes = match entry.file_type().and_then(|kind| {
                if kind.is_file() {
                    load(&path).map(Some)
                } else {
                    Ok(None)
                }
            }) {
                Ok(Some(bytes)) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(e.into()),
                Err(_) if claiming.is_some() => return Err(FileError::Unreadable(path)),
                _ => {
                    unreadable.push(path);
                    continue;
                }
            };
            match checked_backup(&bytes, repo, at, file) {
                Ok(b) => {
                    valid.insert(file, b);
                }
                _ => unreadable.push(path),
            }
        }
        Ok(inventory(valid, unreadable, |id| {
            self.path().join(format!("{prefix}{}.bak", hex(&id)))
        }))
    }

    /// The registry serializes openings, never the ordinary writes of
    /// existing windows. A claim includes all its unfinished predecessors.
    pub(crate) fn claim(
        &self,
        repo: RepoId,
        at: Address,
    ) -> Result<(Window, Vec<Backup>), FileError> {
        self.claim_with(repo, at, |path| fs::read(path))
    }

    fn claim_with(
        &self,
        repo: RepoId,
        at: Address,
        load: impl FnMut(&Path) -> io::Result<Vec<u8>>,
    ) -> Result<(Window, Vec<Backup>), FileError> {
        let prefix = prefix(repo, at);
        let mut registry = self.0.active.lock().unwrap();
        let empty = Claims::new();
        let active = registry.get(&prefix).unwrap_or(&empty);
        let mut files = self.read_with(repo, at, Some(active), load)?;
        if !files.unreadable.is_empty() {
            // An unreadable successor may have submitted even a draft
            // which had no request ID in an older generation.
            for root in &mut files.roots {
                for entry in &mut root.entries {
                    entry.text.perhaps = true;
                }
            }
        }
        let id = random().map_err(io::Error::other)?;
        if files.takes.contains(&id) || active.contains(&id) {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
        }
        let active = registry.entry(prefix.clone()).or_default();
        active.insert(id);
        active.extend(&files.found);
        Ok((
            Window {
                files: self.clone(),
                id,
                prefix,
                unreadable: files.unreadable,
                found: files.found,
                takes: files.takes,
            },
            files.roots,
        ))
    }
}

fn checked_backup(data: &[u8], repo: RepoId, at: Address, file: FileId) -> io::Result<Backup> {
    let b = Backup::decode(data)?;
    if b.repo != repo || b.address != at || b.takes.contains(&file) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(b)
}

struct Inventory<T = Backup> {
    roots: Vec<T>,
    found: Vec<FileId>,
    takes: BTreeSet<FileId>,
    unreadable: Vec<PathBuf>,
}

fn inventory(
    valid: BTreeMap<FileId, Backup>,
    unreadable: Vec<PathBuf>,
    path: impl Fn(FileId) -> PathBuf,
) -> Inventory {
    inventory_by(valid, unreadable, path, |b| &b.takes)
}

// Both whole backups and their summaries must select exactly the same
// roots, including an empty successor that suppresses older texts.
fn inventory_by<T>(
    valid: BTreeMap<FileId, T>,
    mut unreadable: Vec<PathBuf>,
    path: impl Fn(FileId) -> PathBuf,
    predecessors: impl Fn(&T) -> &BTreeSet<FileId>,
) -> Inventory<T> {
    let mut found: Vec<_> = valid.keys().copied().collect();
    let takes: BTreeSet<_> = valid
        .values()
        .flat_map(|b| predecessors(b).iter().copied())
        .collect();
    let roots: Vec<_> = valid
        .into_iter()
        .filter_map(|(id, b)| (!takes.contains(&id)).then_some(b))
        .collect();
    // A cycle could otherwise suppress every copy of a text. Each
    // ignored file must have a live successor naming it directly, since
    // a takeover always keeps the entire ancestry.
    let covered: BTreeSet<_> = roots
        .iter()
        .flat_map(|b| predecessors(b).iter().copied())
        .collect();
    found.retain(|&id| {
        if takes.contains(&id) && !covered.contains(&id) {
            unreadable.push(path(id));
            return false;
        }
        true
    });
    // A crash can leave this list as the next opening's proof of
    // ownership. Never promote names from a rejected cycle into it.
    let mut takes = covered;
    takes.extend(&found);
    Inventory {
        roots,
        found,
        takes,
        unreadable,
    }
}

pub(crate) struct Window {
    pub unreadable: Vec<PathBuf>,
    files: Files,
    prefix: String,
    id: FileId,
    found: Vec<FileId>,
    takes: BTreeSet<FileId>,
}

impl Window {
    fn path(&self, id: FileId) -> PathBuf {
        self.files
            .path()
            .join(format!("{}{}.bak", self.prefix, hex(&id)))
    }

    fn retire(&mut self) {
        if !self.found.is_empty() {
            let mut registry = self.files.0.active.lock().unwrap();
            retire(registry.get_mut(&self.prefix).unwrap(), &mut self.found);
            self.takes.clear();
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // An interrupted takeover may still have both generations on disk.
        // An opener must never see a predecessor alone while we close.
        let mut registry = self.files.0.active.lock().unwrap();
        let active = registry.get_mut(&self.prefix).unwrap();
        retire(active, &mut self.found);
        #[cfg(test)]
        if let Some(open) = tests::MID_CLOSE.take() {
            open(&self.files);
        }
        active.remove(&self.id);
        if active.is_empty() {
            registry.remove(&self.prefix);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
