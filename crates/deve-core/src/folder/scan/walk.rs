//! A listing indexes only traversable directories and Markdown files.
//! A blocked path is not evidence of a deletion.
use super::*;
use crate::folder::{
    files::Kind,
    names::spelling::{Rules, markdown},
};
use std::collections::VecDeque;

pub(super) fn rules(fs: &impl Files) -> Result<Rules> {
    let path = Path::new(".deveignore");
    let text = match publish::stat(fs, path)? {
        None => String::new(),
        Some(stat) if stat.kind == Kind::File => {
            let (_, bytes) = fs.read(path, intake::MAX_FILE)?;
            String::from_utf8(bytes).map_err(|error| {
                let valid = &error.as_bytes()[..error.utf8_error().valid_up_to()];
                Error::Ignore {
                    code: Code::NotUtf8,
                    line: 1 + valid.iter().filter(|&&byte| byte == b'\n').count() as u64,
                }
            })?
        }
        Some(_) => return Err(BLOCKED),
    };
    Rules::parse(&text).map_err(|(at, e)| match at {
        Some(line) => Error::Ignore {
            code: Code::FolderIo,
            line,
        },
        None => Error::Io(std::io::Error::other(e)),
    })
}

#[derive(Default)]
pub(super) struct Walk {
    pub listing: names::Listing,
    pub paths: Vec<PathBuf>,
    pub stats: Vec<Stat>,
    pub blocked: BTreeMap<PathBuf, Code>,
    pub unfit: BTreeMap<usize, Code>,
    pub changing: BTreeSet<usize>,
    pub recent: BTreeSet<NodeId>,
}

pub(super) struct Input<'a> {
    pub rules: &'a Rules,
    pub at: BTreeMap<PathBuf, NodeId>,
    pub catalog: &'a Catalog,
    pub frozen: BTreeSet<NodeId>,
    pub options: Options<'a>,
}

pub(super) fn young(time: Time, now: Option<u64>) -> bool {
    let ms = i128::from(time.seconds) * 1000 + i128::from(time.nanos) / 1_000_000;
    now.is_none_or(|n| ms + 2000 > i128::from(n))
}

impl Input<'_> {
    fn cached(&self, out: &mut Walk, path: &Path, stat: Stat) -> Option<Fingerprint> {
        let node = *self.at.get(path)?;
        let row = &self.catalog.rows[&node];
        let recent = young(stat.mtime, self.options.now) || young(stat.ctime, self.options.now);
        if recent {
            out.recent.insert(node);
        }
        if self.options.full
            || self.options.again.contains(&node)
            || recent
            || row.pause.is_some()
            || row.file != stat.id
            || row.read != Some(publish::attributes(stat))
        {
            None
        } else {
            row.observed
        }
    }

    pub fn walk(&self, fs: &impl Files) -> Result<Walk> {
        let mut out = Walk::default();
        let mut pending = VecDeque::from([(PathBuf::new(), None)]);
        while let Some((dir, parent)) = pending.pop_front() {
            let found = fs.stat(&dir).and_then(|stat| Ok((stat, fs.list(&dir)?)));
            let (before, names) = match found {
                Ok(pair) => pair,
                Err(e) if dir.as_os_str().is_empty() => return Err(e.into()),
                Err(_) => {
                    out.blocked.insert(dir, Code::PathBlocked);
                    continue;
                }
            };
            out.listing.times.extend([before.mtime, before.ctime]);
            for name in names {
                if name.as_encoded_bytes().starts_with(b".") {
                    continue;
                }
                let path = dir.join(&name);
                let Some(name) = name.to_str() else {
                    out.blocked.insert(path, Code::PathBlocked);
                    continue;
                };
                if self.at.get(&path).is_some_and(|n| self.frozen.contains(n)) {
                    continue;
                }
                let stat = match fs.stat(&path) {
                    Ok(stat) => stat,
                    Err(_) => {
                        out.blocked.insert(path, Code::PathBlocked);
                        continue;
                    }
                };
                if self.rules.ignored(&path, stat.kind == Kind::Directory) {
                    continue;
                }
                let index = out.paths.len();
                let (kind, hash) = match stat.kind {
                    Kind::Directory => {
                        pending.push_back((path.clone(), Some(index)));
                        (NodeKind::Dir, None)
                    }
                    Kind::File if markdown(name) => {
                        let hash = if let Some(fp) = self.cached(&mut out, &path, stat) {
                            Some(fp.hash)
                        } else if stat.size > intake::MAX_FILE as u64 {
                            out.unfit.insert(index, Code::FileTooLarge);
                            None
                        } else {
                            match fs.read(&path, intake::MAX_FILE) {
                                Ok((seen, bytes)) if seen == stat => {
                                    if std::str::from_utf8(&bytes).is_err() {
                                        out.unfit.insert(index, Code::NotUtf8);
                                    }
                                    Some(Fingerprint::of(&bytes).hash)
                                }
                                Err(e)
                                    if !matches!(
                                        e.kind(),
                                        std::io::ErrorKind::WouldBlock
                                            | std::io::ErrorKind::NotFound
                                            | std::io::ErrorKind::FileTooLarge
                                    ) =>
                                {
                                    out.unfit.insert(index, Code::FolderIo);
                                    None
                                }
                                _ => {
                                    // Preserve the name and identity. A writer
                                    // can change the attributes before or
                                    // during the bounded read.
                                    out.changing.insert(index);
                                    None
                                }
                            }
                        };
                        (NodeKind::Doc, hash)
                    }
                    Kind::Blocked => {
                        out.blocked.insert(path, Code::PathBlocked);
                        continue;
                    }
                    _ => continue,
                };
                out.listing.entries.push(names::Entry {
                    parent,
                    name: name.to_owned(),
                    kind,
                    file: stat.id,
                    hash,
                });
                out.paths.push(path);
                out.stats.push(stat);
            }
        }
        Ok(out)
    }
}

impl Walk {
    pub fn blocked(&self, path: &Path) -> bool {
        path.ancestors().any(|p| self.blocked.contains_key(p))
    }

    /// Only directories needed by documents enter the ledger. A file
    /// found to have become invalid still needs its existing parents.
    pub fn necessary(&self, pairs: &names::Pairs) -> BTreeSet<usize> {
        let mut keep = BTreeSet::new();
        for (i, entry) in self.listing.entries.iter().enumerate().rev() {
            if self.changing.contains(&i) {
                continue;
            }
            if pairs.owner[i].is_some()
                || keep.contains(&i)
                || (entry.kind == NodeKind::Doc && !self.unfit.contains_key(&i))
            {
                keep.insert(i);
                if let Some(p) = entry.parent {
                    keep.insert(p);
                }
            }
        }
        keep
    }
}
