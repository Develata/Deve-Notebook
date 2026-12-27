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
        let mut names = Self::default();
        for entry in fs::read_dir(home)? {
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
                names.others.insert(entry.path());
            }
        }
        Ok(names)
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
    fn room(&mut self) -> bool {
        let count = self.documents.len()
            + self.rejected.len()
            + self.commands.len()
            + self.unreadable.len();
        self.more = count >= LIMIT;
        !self.more
    }

    fn other(&mut self, path: &Path) -> io::Result<()> {
        if let Some(record) = Record::from_path(path) {
            let r = record.read()?;
            self.rejected.push(Refusal {
                record,
                repo: r.repo,
                method: r.method,
                node: r.node,
                code: r.code,
            });
        } else {
            let (repo, suffix) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".tree")?.split_once('-'))
                .and_then(|(repo, suffix)| Some((RepoId(unhex(repo)?), suffix)))
                .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
            self.commands
                .push(commands::read_entry(path, repo, suffix)?);
        }
        Ok(())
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
        // A takeover can retire several old names and then remove their
        // IDs from its successor while we read. Never mix the two scans.
        for _ in 0..4 {
            let overview = self.inspect(&names);
            let now = list()?;
            // A file can disappear and come back under exactly the same name.
            if now == names
                && !overview
                    .unreadable
                    .iter()
                    .any(|(_, e)| *e == io::ErrorKind::NotFound)
            {
                return Ok(overview);
            }
            names = now;
        }
        Err(io::Error::from(io::ErrorKind::WouldBlock).into())
    }

    fn inspect(&self, names: &Names) -> Overview {
        let mut out = Overview::default();
        for &kind in &names.errors {
            if !out.room() {
                return out;
            }
            out.unreadable.push((self.path().to_owned(), kind));
        }
        for (&(repo, branch, doc), ids) in &names.backups {
            let address = Address { branch, doc };
            let stem = prefix(repo, address);
            let path = |id: FileId| self.path().join(format!("{stem}{}.bak", hex(&id)));
            let mut valid = BTreeMap::new();
            for &id in ids {
                match summarize(&path(id), repo, address, id) {
                    Ok(b) => {
                        valid.insert(id, b);
                    }
                    Err(e) => {
                        if !out.room() {
                            return out;
                        }
                        out.unreadable.push((path(id), e.kind()));
                    }
                }
            }
            let inventory = inventory_by(valid, vec![], path, |b| &b.takes);
            for file in inventory.unreadable {
                if !out.room() {
                    return out;
                }
                out.unreadable.push((file, io::ErrorKind::InvalidData));
            }
            let mut texts = Vec::new();
            let registry = self.0.active.lock().unwrap();
            for mut root in inventory.roots {
                if registry
                    .get(&stem)
                    .is_some_and(|ids| ids.contains(&root.id))
                {
                    for text in &mut root.texts {
                        text.open = true;
                    }
                }
                texts.extend(root.texts);
            }
            drop(registry);
            if !texts.is_empty() {
                if !out.room() {
                    return out;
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
            if !out.room() {
                break;
            }
            if let Err(e) = out.other(path) {
                out.unreadable.push((path.clone(), e.kind()));
            }
        }
        out.commands.sort_by_key(|r| (r.repo, r.seq, r.id));
        out.unreadable.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }
}

#[cfg(test)]
mod tests;
