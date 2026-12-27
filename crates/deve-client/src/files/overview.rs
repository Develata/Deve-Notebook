//! Offline recovery is a read, never a claim. Keep names to group the
//! generations of one document. Drop each file's contents before the next.
use super::{
    FileError, FileId, Files, Record, checked_backup, commands, hex, id, inventory_by, prefix,
    temporary, unhex,
};
use crate::{Address, TreeEntry};
use deve_model::{BranchId, NodeId, RepoId, code::Code, request::CommandMethod};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

const LIMIT: usize = 10_000;

/// An offline inventory of the private directory. One document, refusal,
/// command or unreadable path counts as one of at most 10,000 entries.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Overview {
    /// One row per repository, branch and document with surviving texts.
    pub documents: Vec<SavedDocument>,
    /// Checked records, in file name order.
    pub rejected: Vec<Refusal>,
    /// As in [Files::commands], in creation order within each repository.
    pub commands: Vec<TreeEntry>,
    /// Path and reason, including invalid or foreign names.
    pub unreadable: Vec<(PathBuf, io::ErrorKind)>,
    /// Further entries exist beyond this overview's limit.
    pub more: bool,
    /// Published files kept changing across four passes. Show what is
    /// available and refresh before treating any absence as final.
    pub changing: bool,
}

/// Use [Files::saved] with this repository and address to read the texts.
#[derive(Debug, Eq, PartialEq)]
pub struct SavedDocument {
    /// Repository containing the document.
    pub repo: RepoId,
    /// The branch and document. No path lookup.
    pub address: Address,
    /// Every listed text is held by a living window. For mixed rows see [TextSize::open].
    pub open: bool,
    /// One size per kept text, in the order returned by [Files::saved]
    /// if the files have not changed since this read.
    pub texts: Vec<TextSize>,
}

/// Counts are UTF-8 bytes across all swaps of one kept edit or draft.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextSize {
    /// A window of this process holds the file, directly or by takeover.
    pub open: bool,
    /// Bytes removed.
    pub gone: usize,
    /// Bytes inserted.
    pub come: usize,
    /// May be in the document. Always true without a host.
    pub perhaps: bool,
    /// Modification time of the file containing this text.
    pub modified: SystemTime,
}

/// A refusal without the command bytes or pages of detail.
#[derive(Debug, Eq, PartialEq)]
pub struct Refusal {
    /// Inspect via [Record::read]. Only [Files::dispose] removes it.
    pub record: Record,
    /// Repository in the request.
    pub repo: RepoId,
    /// The request's exact method.
    pub method: CommandMethod,
    /// Target or creation parent when present. Undo and redo omit it.
    pub node: Option<NodeId>,
    /// The full refusal code, including RequestConflict.
    pub code: Code,
}

type Document = (RepoId, BranchId, NodeId);

#[derive(Default, Eq, PartialEq)]
struct Names {
    backups: BTreeMap<Document, BTreeSet<FileId>>,
    others: BTreeSet<PathBuf>,
    foreign: BTreeSet<PathBuf>,
    errors: Vec<io::ErrorKind>,
}

fn backup_name(name: &str) -> Option<(Document, FileId)> {
    let mut fields = name.strip_suffix(".bak")?.split('-');
    let repo = RepoId(unhex(fields.next()?)?);
    let branch = BranchId(unhex(fields.next()?)?);
    let node = NodeId(unhex(fields.next()?)?);
    let file = id(fields.next()?)?;
    fields
        .next()
        .is_none()
        .then_some(((repo, branch, node), file))
}

impl Names {
    fn list(home: &Path) -> io::Result<Self> {
        Ok(Self::collect(fs::read_dir(home)?))
    }

    fn collect(entries: impl IntoIterator<Item = io::Result<fs::DirEntry>>) -> Self {
        let mut names = Self::default();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    names.errors.push(error.kind());
                    continue;
                }
            };
            let name = entry.file_name();
            if name == "client.lock" || temporary(&name) {
                continue;
            }
            if let Some((doc, file)) = name.to_str().and_then(backup_name) {
                names.backups.entry(doc).or_default().insert(file);
            } else {
                let path = entry.path();
                if name.to_str().is_some_and(super::rejected::named)
                    || command_name(&path).is_some()
                {
                    names.others.insert(path);
                } else {
                    names.foreign.insert(path);
                }
            }
        }
        names
    }
}

struct Summary {
    id: FileId,
    takes: BTreeSet<FileId>,
    texts: Vec<TextSize>,
}

fn summarize(path: &Path, repo: RepoId, at: Address, id: FileId) -> io::Result<Summary> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Take time and bytes from the same open generation across a rename.
    let mut file = File::open(path)?;
    let modified = file.metadata()?.modified()?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    let mut backup = checked_backup(&data, repo, at, id)?;
    drop(data);
    let takes = std::mem::take(&mut backup.takes);
    let texts = backup
        .offline()
        .map(|k| TextSize {
            open: false,
            gone: k.words.iter().map(|w| w.gone.len()).sum(),
            come: k.words.iter().map(|w| w.come.len()).sum(),
            perhaps: k.perhaps,
            modified,
        })
        .collect();
    Ok(Summary { id, takes, texts })
}

impl Overview {
    fn remaining(&self) -> usize {
        LIMIT.saturating_sub(
            self.documents.len()
                + self.rejected.len()
                + self.commands.len()
                + self.unreadable.len(),
        )
    }

    fn room(&mut self) -> bool {
        self.more = self.remaining() == 0;
        !self.more
    }
}

// Cache decoded summaries only for this call. A directory change can
// accompany a replacement under an unchanged name, even in the same
// document. Recheck that generation before reusing the summary.
#[derive(Eq, PartialEq)]
struct Stamp {
    len: u64,
    time: SystemTime,
    #[cfg(unix)]
    inode: u64,
}

impl Stamp {
    fn at(path: &Path) -> Option<Self> {
        let m = path.symlink_metadata().ok()?;
        m.is_file().then_some(Self {
            len: m.len(),
            time: m.modified().ok()?,
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(&m),
        })
    }
}

struct Cached<T> {
    stamp: Option<Stamp>,
    value: Result<T, io::ErrorKind>,
}

impl<T> Cached<T> {
    fn read(path: &Path, previous: Option<Self>, load: impl FnOnce() -> io::Result<T>) -> Self {
        let stamp = Stamp::at(path);
        if stamp.is_some()
            && let Some(old) = previous
            && old.stamp == stamp
        {
            return old;
        }
        #[cfg(test)]
        tests::read_at(path);
        Self {
            stamp,
            value: load().map_err(|e| e.kind()),
        }
    }
}

enum Other {
    Refused(Refusal),
    Command(TreeEntry),
}

fn command_name(path: &Path) -> Option<(RepoId, &str)> {
    let (repo, suffix) = path
        .file_name()?
        .to_str()?
        .strip_suffix(".tree")?
        .split_once('-')?;
    id(suffix)?;
    Some((RepoId(unhex(repo)?), suffix))
}

fn other(path: &Path) -> io::Result<Other> {
    if let Some(record) = Record::from_path(path) {
        let r = record.read()?;
        Ok(Other::Refused(Refusal {
            record,
            repo: r.repo,
            method: r.method,
            node: r.node,
            code: r.code,
        }))
    } else {
        let (repo, suffix) = command_name(path).ok_or(io::ErrorKind::InvalidInput)?;
        commands::read_entry(path, repo, suffix).map(Other::Command)
    }
}

#[derive(Default)]
struct Scan {
    page: Overview,
    backups: BTreeMap<Document, BTreeMap<FileId, Cached<Summary>>>,
    others: BTreeMap<PathBuf, Cached<Other>>,
}

impl Scan {
    fn finish(mut self, foreign: BTreeSet<PathBuf>) -> Overview {
        let out = &mut self.page;
        for (path, item) in self.others {
            match item.value {
                Ok(Other::Refused(r)) => out.rejected.push(r),
                Ok(Other::Command(r)) => out.commands.push(r),
                Err(kind) => out.unreadable.push((path, kind)),
            }
        }
        for path in foreign {
            if !out.room() {
                break;
            }
            out.unreadable.push((path, io::ErrorKind::InvalidInput));
        }
        out.commands.sort_by_key(|r| (r.repo, r.seq, r.id));
        out.unreadable.sort_by(|a, b| a.0.cmp(&b.0));
        self.page
    }
}

impl Files {
    /// List published material across repositories, with no host or layout
    /// file. This does disk I/O. Never takes over or modifies any file.
    pub fn overview(&self) -> Result<Overview, FileError> {
        self.overview_from(Names::list(self.path())?)
    }

    fn overview_from(&self, names: Names) -> Result<Overview, FileError> {
        self.recheck(names, || Names::list(self.path()))
    }

    fn recheck(
        &self,
        mut names: Names,
        mut list: impl FnMut() -> io::Result<Names>,
    ) -> Result<Overview, FileError> {
        let mut previous = Scan::default();
        // A takeover can retire several old names and then remove their
        // IDs from its successor while we read. Rebuild from the new set.
        for pass in 1..=4 {
            let mut scan = self.inspect(&names, previous);
            let now = list()?;
            scan.page.changing |= names.backups != now.backups
                || names.others != now.others
                || names.errors != now.errors;
            if !scan.page.changing || pass == 4 {
                return Ok(scan.finish(now.foreign));
            }
            previous = scan;
            names = now;
        }
        unreachable!()
    }

    fn inspect(&self, names: &Names, mut previous: Scan) -> Scan {
        drop(previous.page);
        let mut scan = Scan::default();
        let out = &mut scan.page;
        for &kind in &names.errors {
            if kind == io::ErrorKind::NotFound {
                out.changing = true;
                continue;
            }
            if !out.room() {
                return scan;
            }
            out.unreadable.push((self.path().to_owned(), kind));
        }
        for (&key @ (repo, branch, doc), ids) in &names.backups {
            let address = Address { branch, doc };
            let stem = prefix(repo, address);
            let path = |id: FileId| self.path().join(format!("{stem}{}.bak", hex(&id)));
            let mut old = previous.backups.remove(&key).unwrap_or_default();
            let current = scan.backups.entry(key).or_default();
            for &id in ids {
                let file = path(id);
                let item = Cached::read(&file, old.remove(&id), || {
                    summarize(&file, repo, address, id)
                });
                if let Err(kind) = item.value {
                    // A file can disappear and return between equal lists.
                    if kind == io::ErrorKind::NotFound {
                        out.changing = true;
                        continue;
                    }
                    if !out.room() {
                        return scan;
                    }
                    out.unreadable.push((file, kind));
                }
                current.insert(id, item);
            }
            let valid = current
                .iter()
                .filter_map(|(&id, item)| Some((id, item.value.as_ref().ok()?)))
                .collect();
            let inventory = inventory_by(valid, vec![], path, |b| &b.takes);
            for file in inventory.unreadable {
                if !out.room() {
                    return scan;
                }
                out.unreadable.push((file, io::ErrorKind::InvalidData));
            }
            let mut texts = Vec::new();
            let registry = self.0.active.lock().unwrap();
            let held = registry.get(&stem);
            for root in inventory.roots {
                let open = held.is_some_and(|ids| ids.contains(&root.id));
                texts.extend(root.texts.iter().map(|t| TextSize { open, ..*t }));
            }
            drop(registry);
            if !texts.is_empty() {
                if !out.room() {
                    return scan;
                }
                out.documents.push(SavedDocument {
                    repo,
                    address,
                    open: texts.iter().all(|t| t.open),
                    texts,
                });
            }
        }
        for path in &names.others {
            if scan.others.len() == out.remaining() {
                out.more = true;
                break;
            }
            let item = Cached::read(path, previous.others.remove(path), || other(path));
            if matches!(item.value, Err(io::ErrorKind::NotFound)) {
                out.changing = true;
            } else {
                scan.others.insert(path.clone(), item);
            }
        }
        scan
    }
}

#[cfg(test)]
mod tests;
