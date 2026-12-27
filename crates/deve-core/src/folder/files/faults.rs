//! Test adapter. Only a private temporary root can be rewound. Invert
//! unsynced name operations as units, preserving the inode across renames.
//! A file sync and a directory sync discharge different obligations.
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::PathBuf;

use tempfile::TempDir;

use super::unix::Disk;
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(in crate::folder) enum Bytes {
    #[default]
    Empty,
    Half,
    All,
}
#[derive(Clone, Copy, Default, Debug)]
pub(in crate::folder) struct Power {
    pub keep: usize,
    pub bytes: Bytes,
}

type BeforeCall = RefCell<Option<(usize, Box<dyn FnOnce()>)>>;
type Before = RefCell<Option<(PathBuf, Box<dyn FnOnce(&Disk)>)>>;

pub(in crate::folder) struct Faults {
    pub cannot_ask: bool,
    before_rename: Before,
    before_read: Before,
    pub before_call: BeforeCall,
    pub at_transfer: RefCell<Option<Box<dyn FnMut()>>>,
    pub opened: Cell<Option<bool>>,
    pub space: Cell<Option<(bool, u64)>>,
    pub draws: RefCell<Vec<[u8; 16]>>,
    pub fail_after: Cell<Option<usize>>,
    /// Stop this many calls after the next successful rename.
    pub after_move: Cell<Option<usize>>,
    pub locks_both: bool,
    pub misses_mapping: bool,
    mapped: Cell<bool>,
    pub disk: Disk,
    _root: TempDir,
    pub calls: RefCell<Vec<(&'static str, PathBuf)>>,
    pub fail: Cell<Option<usize>>,
    pub stop: Cell<Option<usize>>,
    pending: RefCell<Vec<(BTreeSet<PathBuf>, Undo)>>,
    #[cfg(target_os = "macos")]
    aliases: RefCell<std::collections::BTreeMap<PathBuf, PathBuf>>,
    #[cfg(target_os = "macos")]
    pub link_error: Cell<Option<i32>>,
    loose: RefCell<Vec<FileId>>,
}

enum Undo {
    Create(PathBuf, bool, FileId),
    Move {
        from: PathBuf,
        to: PathBuf,
        how: Move,
        saved: Option<Copy>,
        source: FileId,
        other: Option<FileId>,
    },
    #[cfg(target_os = "macos")]
    Unlink(PathBuf, PathBuf, FileId),
    Remove(PathBuf, FileId, Option<Copy>),
}

struct Copy(Stat, Vec<u8>);

impl Copy {
    fn put(self, disk: &Disk, path: &Path) -> (FileId, FileId) {
        let now = disk
            .create(path, &self.1, self.0.mode, Some(self.0.mtime))
            .unwrap();
        (self.0.id, now.id)
    }
}

impl Faults {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self {
            disk: Disk::open(dir.path()).unwrap(),
            locks_both: false,
            cannot_ask: false,
            before_rename: Default::default(),
            before_read: Default::default(),
            before_call: Default::default(),
            at_transfer: Default::default(),
            opened: Default::default(),
            space: Default::default(),
            draws: Default::default(),
            fail_after: Cell::new(None),
            after_move: Cell::new(None),
            misses_mapping: false,
            mapped: Cell::new(false),
            _root: dir,
            calls: Default::default(),
            fail: Cell::new(None),
            stop: Cell::new(None),
            pending: Default::default(),
            #[cfg(target_os = "macos")]
            aliases: Default::default(),
            #[cfg(target_os = "macos")]
            link_error: Default::default(),
            loose: Default::default(),
        }
    }

    pub(in crate::folder) fn call<T>(
        &self,
        what: &'static str,
        path: &Path,
        run: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<T> {
        self.calls.borrow_mut().push((what, path.to_owned()));
        let n = Some(self.calls.borrow().len());
        if self
            .before_call
            .borrow()
            .as_ref()
            .is_some_and(|(at, _)| Some(*at) == n)
        {
            let (_, act) = self.before_call.take().unwrap();
            act();
        }
        if self.fail.get() == n {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        if matches!(what, "rename" | "sync dir")
            && let Some(save) = self.at_transfer.borrow_mut().as_mut()
        {
            save();
        }
        let result = run();
        if result.is_ok()
            && matches!(what, "rename" | "exchange")
            && let Some(delay) = self.after_move.take()
        {
            self.stop.set(n.map(|n| n + delay));
        }
        if self.fail_after.get() == n {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        if self.stop.get() == n {
            panic!("stopped after {what}");
        }
        result
    }

    pub fn before_rename(&self, path: &Path, work: impl FnOnce(&Disk) + 'static) {
        self.before_rename
            .replace(Some((path.to_owned(), Box::new(work))));
    }

    pub fn before_read(&self, path: &Path, work: impl FnOnce(&Disk) + 'static) {
        self.before_read
            .replace(Some((path.to_owned(), Box::new(work))));
    }

    fn before(&self, hook: &Before, path: &Path) {
        if hook.borrow().as_ref().is_some_and(|(at, _)| at == path) {
            let (_, run) = hook.take().unwrap();
            run(&self.disk);
        }
    }

    fn undo(&self, paths: &[&Path], action: Undo) {
        let dirs = paths
            .iter()
            .map(|p| p.parent().unwrap().to_owned())
            .collect();
        self.pending.borrow_mut().push((dirs, action));
    }

    fn unlink(
        &self,
        p: &Path,
        dir: bool,
        remove: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let id = self.disk.stat(p)?.id;
        #[cfg(target_os = "macos")]
        if let Some(first) = self.aliases.borrow().get(p)
            && self.disk.stat(first).is_ok_and(|s| s.id == id)
        {
            remove()?;
            self.undo(&[p], Undo::Unlink(first.clone(), p.to_owned(), id));
            return Ok(());
        }
        let saved = if dir { None } else { Some(self.copy(p)?) };
        remove()?;
        self.undo(&[p], Undo::Remove(p.to_owned(), id, saved));
        Ok(())
    }
    fn copy(&self, path: &Path) -> io::Result<Copy> {
        let (s, b) = self.disk.read(path, 16 * 1024 * 1024 + 1)?;
        Ok(Copy(s, b))
    }

    /// Persist a prefix of unsynced name changes, then cut the
    /// remaining contents independently of the names.
    pub fn power(&self, schedule: Power) {
        let mut restored = Vec::new();
        let resolve = |id: FileId, ids: &[(FileId, FileId)]| {
            ids.iter()
                .rev()
                .find(|(was, _)| *was == id)
                .map_or(id, |(_, now)| *now)
        };
        let mut paths: BTreeSet<_> = self.calls.borrow().iter().map(|(_, p)| p.clone()).collect();
        for (_, action) in self.pending.take().into_iter().skip(schedule.keep).rev() {
            match action {
                Undo::Create(p, dir, id) => {
                    if self
                        .disk
                        .stat(&p)
                        .is_ok_and(|s| s.id == resolve(id, &restored))
                    {
                        // Rewinding a test creation can include a public name.
                        // Production remove is deliberately unable to do this.
                        let path = self._root.path().join(p);
                        if dir {
                            if let Err(e) = std::fs::remove_dir(path) {
                                assert_eq!(e.kind(), io::ErrorKind::DirectoryNotEmpty)
                            }
                        } else {
                            std::fs::remove_file(path).unwrap()
                        }
                    }
                }
                Undo::Move {
                    from,
                    to,
                    how,
                    saved,
                    source,
                    other,
                } => {
                    paths.insert(from.clone());
                    let at = |p: &Path| self.disk.stat(p).ok().map(|s| s.id);
                    // An independent writer can have replaced either name.
                    if at(&to) != Some(resolve(source, &restored))
                        || at(&from) != other.map(|id| resolve(id, &restored))
                    {
                        continue;
                    }
                    let back = if how == Move::Run {
                        Move::Exclusive
                    } else {
                        how
                    };
                    self.disk.rename(&to, &from, back).unwrap();
                    if let Some(saved) = saved {
                        restored.push(saved.put(&self.disk, &to))
                    }
                }
                #[cfg(target_os = "macos")]
                Undo::Unlink(first, second, id) => {
                    // Restoring bytes into another inode would turn
                    // an interrupted check into two unrelated files.
                    if self
                        .disk
                        .stat(&first)
                        .is_ok_and(|s| s.id == resolve(id, &restored))
                        && self
                            .disk
                            .stat(&second)
                            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                    {
                        self.disk.link(&first, &second).unwrap();
                    }
                }
                Undo::Remove(p, id, saved) => {
                    if self.disk.stat(&p).is_ok() {
                        continue;
                    }
                    if let Some(saved) = saved {
                        restored.push(saved.put(&self.disk, &p))
                    } else {
                        self.disk.mkdir(&p, 0o700).unwrap();
                        restored.push((id, self.disk.stat(&p).unwrap().id));
                    }
                }
            }
        }
        let loose = self.loose.take();
        if !loose.is_empty() && schedule.bytes != Bytes::All {
            for path in paths {
                if let Ok(attr) = self.disk.stat(&path)
                    && loose.iter().any(|&id| resolve(id, &restored) == attr.id)
                {
                    self.disk
                        .discard(
                            &path,
                            if schedule.bytes == Bytes::Half {
                                attr.size / 2
                            } else {
                                0
                            },
                        )
                        .unwrap();
                }
            }
        }
    }
}

impl Files for Faults {
    type Guard = <Disk as Files>::Guard;

    fn token(&self) -> io::Result<[u8; 16]> {
        self.call("token", Path::new(""), || {
            self.draws
                .borrow_mut()
                .pop()
                .map_or_else(|| self.disk.token(), Ok)
        })
    }
    fn location(&self) -> io::Result<PathBuf> {
        self.call("location", Path::new(""), || self.disk.location())
    }
    fn nested(&self) -> io::Result<bool> {
        self.call("nested", Path::new(""), || self.disk.nested())
    }
    fn store_space(&self, store: &Path) -> io::Result<(bool, u64)> {
        self.call("space", Path::new(""), || {
            self.space
                .get()
                .map_or_else(|| self.disk.store_space(store), Ok)
        })
    }
    fn ignore_sync(&self, dir: &Path) -> io::Result<()> {
        self.call("ignore", dir, || self.disk.ignore_sync(dir))
    }
    fn root_here(&self) -> io::Result<bool> {
        self.call("root", Path::new(""), || self.disk.root_here())
    }
    fn free(&self) -> io::Result<u64> {
        self.call("free", Path::new(""), || self.disk.free())
    }
    fn filesystem(&self) -> io::Result<String> {
        self.call("filesystem", Path::new(""), || self.disk.filesystem())
    }
    fn stat(&self, p: &Path) -> io::Result<Stat> {
        self.call("stat", p, || self.disk.stat(p))
    }
    fn list(&self, p: &Path) -> io::Result<Vec<OsString>> {
        self.call("list", p, || self.disk.list(p))
    }
    fn fingerprint(&self, p: &Path) -> io::Result<(Stat, Fingerprint)> {
        self.call("fingerprint", p, || self.disk.fingerprint(p))
    }
    fn read(&self, p: &Path, limit: usize) -> io::Result<(Stat, Vec<u8>)> {
        self.call("read", p, || {
            self.before(&self.before_read, p);
            self.disk.read(p, limit)
        })
    }
    fn mkdir(&self, p: &Path, mode: u32) -> io::Result<()> {
        self.call("mkdir", p, || {
            self.disk.mkdir(p, mode)?;
            self.undo(
                &[p],
                Undo::Create(p.to_owned(), true, self.disk.stat(p)?.id),
            );
            Ok(())
        })
    }
    fn create(&self, p: &Path, b: &[u8], mode: u32, time: Option<Time>) -> io::Result<Stat> {
        self.call("create", p, || {
            let attr = self.disk.create(p, b, mode, time)?;
            self.loose.borrow_mut().push(attr.id);
            self.undo(
                &[p],
                Undo::Create(p.to_owned(), false, self.disk.stat(p)?.id),
            );
            Ok(attr)
        })
    }
    fn rename(&self, a: &Path, b: &Path, how: Move) -> io::Result<()> {
        self.call(
            match how {
                Move::Exclusive => "rename",
                Move::Exchange => "exchange",
                Move::Run => "run",
            },
            b,
            || {
                self.before(&self.before_rename, b);
                let saved = if how == Move::Run {
                    self.copy(b).ok()
                } else {
                    None
                };
                let source = self.disk.stat(a)?.id;
                let other = if how == Move::Exchange {
                    Some(self.disk.stat(b)?.id)
                } else {
                    None
                };
                self.disk.rename(a, b, how)?;
                self.undo(
                    &[a, b],
                    Undo::Move {
                        from: a.to_owned(),
                        to: b.to_owned(),
                        how,
                        saved,
                        source,
                        other,
                    },
                );
                Ok(())
            },
        )
    }
    fn sync(&self, p: &Path, dir: bool) -> io::Result<()> {
        self.call(if dir { "sync dir" } else { "sync file" }, p, || {
            self.disk.sync(p, dir)?;
            if dir {
                self.pending.borrow_mut().retain_mut(|(dirs, _)| {
                    dirs.remove(p);
                    !dirs.is_empty()
                });
            } else {
                let id = self.disk.stat(p)?.id;
                self.loose.borrow_mut().retain(|&f| f != id);
            }
            Ok(())
        })
    }
    fn remove_empty(&self, p: &Path) -> io::Result<()> {
        self.call("rmdir", p, || {
            let id = self.disk.stat(p)?.id;
            self.disk.remove_empty(p)?;
            self.undo(&[p], Undo::Remove(p.to_owned(), id, None));
            Ok(())
        })
    }
    #[cfg(target_os = "macos")]
    fn link(&self, source: &Path, to: &Path) -> io::Result<()> {
        self.call("link", to, || {
            if let Some(errno) = self.link_error.get() {
                return Err(io::Error::from_raw_os_error(errno));
            }
            self.disk.link(source, to)?;
            let id = self.disk.stat(source)?.id;
            self.aliases
                .borrow_mut()
                .insert(to.to_owned(), source.to_owned());
            self.undo(&[to], Undo::Create(to.to_owned(), false, id));
            Ok(())
        })
    }
    #[cfg(target_os = "macos")]
    fn remove_idle(&self, p: &Path) -> io::Result<()> {
        self.call("remove idle", p, || {
            if p.ends_with("question") {
                if self.cannot_ask {
                    return Err(io::Error::from_raw_os_error(libc::EINVAL));
                }
                if self.misses_mapping && self.mapped.take() {
                    return self.unlink(p, false, || self.disk.remove(p, false));
                }
            } else if p.starts_with(".deve/new") && self.opened.get() == Some(true) {
                return Err(io::Error::from_raw_os_error(libc::EBUSY));
            }
            self.unlink(p, false, || self.disk.remove_idle(p))
        })
    }
    fn remove(&self, p: &Path, dir: bool) -> io::Result<()> {
        self.call("remove", p, || {
            self.unlink(p, dir, || self.disk.remove(p, dir))
        })
    }
    fn hold(&self, p: &Path, how: Hold) -> io::Result<Self::Guard> {
        self.call("hold", p, || {
            if self.locks_both && how == Hold::Lock {
                return self.disk.hold(p, Hold::Descriptor);
            }
            let handle = self.disk.hold(p, how)?;
            self.mapped.set(how == Hold::Mapping);
            if how == Hold::NewLock {
                self.undo(
                    &[p],
                    Undo::Create(p.to_owned(), false, self.disk.stat(p)?.id),
                );
            }
            Ok(handle)
        })
    }
    fn open_elsewhere(&self, p: &Path) -> io::Result<bool> {
        self.call("open", p, || {
            if let Some(answer) = self.opened.get() {
                return Ok(answer);
            }
            if self.cannot_ask {
                return Err(io::ErrorKind::Unsupported.into());
            }
            if self.misses_mapping && self.mapped.take() {
                Ok(false)
            } else {
                self.disk.open_elsewhere(p)
            }
        })
    }
}
