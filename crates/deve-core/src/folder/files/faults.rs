//! Test adapter. Only a private temporary root can be rewound. Invert
//! unsynced name operations as units, preserving the inode across renames.
//! A file sync and a directory sync discharge different obligations.
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::PathBuf;

use tempfile::TempDir;

use super::unix::Disk;
use super::*;

pub(in crate::folder) struct Faults {
    pub locks_both: bool,
    pub misses_mapping: bool,
    mapped: Cell<bool>,
    pub disk: Disk,
    _root: TempDir,
    pub calls: RefCell<Vec<(&'static str, PathBuf)>>,
    pub fail: Cell<Option<usize>>,
    pub stop: Cell<Option<usize>>,
    pending: RefCell<Vec<(BTreeSet<PathBuf>, Undo)>>,
    loose: RefCell<Vec<FileId>>,
}

enum Undo {
    Create(PathBuf, bool),
    Move(PathBuf, PathBuf, Move, Option<Copy>),
    Remove(PathBuf, Option<Copy>),
}

struct Copy(Stat, Vec<u8>);

impl Copy {
    fn put(self, disk: &Disk, path: &Path) {
        disk.create(path, &self.1, self.0.mode, Some(self.0.mtime))
            .unwrap();
    }
}

impl Faults {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self {
            disk: Disk::open(dir.path()).unwrap(),
            locks_both: false,
            misses_mapping: false,
            mapped: Cell::new(false),
            _root: dir,
            calls: Default::default(),
            fail: Cell::new(None),
            stop: Cell::new(None),
            pending: Default::default(),
            loose: Default::default(),
        }
    }

    fn call<T>(
        &self,
        what: &'static str,
        path: &Path,
        run: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<T> {
        self.calls.borrow_mut().push((what, path.to_owned()));
        let n = Some(self.calls.borrow().len());
        if self.fail.get() == n {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        let result = run();
        if self.stop.get() == n {
            panic!("stopped after {what}");
        }
        result
    }

    fn undo(&self, paths: &[&Path], action: Undo) {
        let dirs = paths
            .iter()
            .map(|p| p.parent().unwrap().to_owned())
            .collect();
        self.pending.borrow_mut().push((dirs, action));
    }

    fn copy(&self, path: &Path) -> io::Result<Copy> {
        let (s, b) = self.disk.read(path, 16 * 1024 * 1024 + 1)?;
        Ok(Copy(s, b))
    }

    pub fn power(&self) {
        for (_, action) in self.pending.borrow_mut().drain(..).rev() {
            match action {
                Undo::Create(p, dir) => self.disk.remove(&p, dir).unwrap(),
                Undo::Move(from, to, how, was) => {
                    let back = if how == Move::Run {
                        Move::Exclusive
                    } else {
                        how
                    };
                    self.disk.rename(&to, &from, back).unwrap();
                    if let Some(saved) = was {
                        saved.put(&self.disk, &to);
                    }
                }
                Undo::Remove(p, Some(saved)) => saved.put(&self.disk, &p),
                Undo::Remove(p, None) => self.disk.mkdir(&p).unwrap(),
            }
        }
        let loose = self.loose.take();
        if !loose.is_empty() {
            let paths: BTreeSet<_> = self.calls.borrow().iter().map(|(_, p)| p.clone()).collect();
            for path in paths {
                if let Ok(attr) = self.disk.stat(&path)
                    && loose.contains(&attr.id)
                {
                    self.disk.discard(&path).unwrap();
                }
            }
        }
    }
}

impl Files for Faults {
    type Guard = <Disk as Files>::Guard;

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
    fn read(&self, p: &Path, limit: usize) -> io::Result<(Stat, Vec<u8>)> {
        self.call("read", p, || self.disk.read(p, limit))
    }
    fn mkdir(&self, p: &Path) -> io::Result<()> {
        self.call("mkdir", p, || {
            self.disk.mkdir(p)?;
            self.undo(&[p], Undo::Create(p.to_owned(), true));
            Ok(())
        })
    }
    fn create(&self, p: &Path, b: &[u8], mode: u32, time: Option<Time>) -> io::Result<Stat> {
        self.call("create", p, || {
            let attr = self.disk.create(p, b, mode, time)?;
            self.loose.borrow_mut().push(attr.id);
            self.undo(&[p], Undo::Create(p.to_owned(), false));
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
                let saved = if how == Move::Run {
                    self.copy(b).ok()
                } else {
                    None
                };
                self.disk.rename(a, b, how)?;
                self.undo(&[a, b], Undo::Move(a.to_owned(), b.to_owned(), how, saved));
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
    fn remove(&self, p: &Path, dir: bool) -> io::Result<()> {
        self.call("remove", p, || {
            let saved = if dir { None } else { Some(self.copy(p)?) };
            self.disk.remove(p, dir)?;
            self.undo(&[p], Undo::Remove(p.to_owned(), saved));
            Ok(())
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
                self.undo(&[p], Undo::Create(p.to_owned(), false));
            }
            Ok(handle)
        })
    }
    fn open_elsewhere(&self, p: &Path) -> io::Result<bool> {
        self.call("open", p, || {
            if self.misses_mapping && self.mapped.take() {
                Ok(false)
            } else {
                self.disk.open_elsewhere(p)
            }
        })
    }
}
