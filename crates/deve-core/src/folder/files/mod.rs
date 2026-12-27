//! The projection talks only to Files. All paths are relative to the
//! opened folder, including the names in .deve. Only run can be replaced.
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use super::{FileId, Time};
use deve_ledger::store::folder::Fingerprint;

#[allow(unsafe_code)]
pub(super) mod unix;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Directory,
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stat {
    pub id: FileId,
    pub kind: Kind,
    pub size: u64,
    pub mtime: Time,
    pub ctime: Time,
    pub links: u64,
    pub mode: u32,
    pub ours: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Move {
    Exclusive,
    Exchange,
    Run,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Hold {
    Descriptor,
    Mapping,
    NewLock,
    Lock,
}

pub(super) trait Files {
    /// Closing this releases the mapping, open descriptor or exclusive lock.
    type Guard;
    fn token(&self) -> io::Result<[u8; 16]>;
    fn location(&self) -> io::Result<PathBuf>;
    fn nested(&self) -> io::Result<bool>;
    fn store_space(&self, store: &Path) -> io::Result<(bool, u64)>;
    fn ignore_sync(&self, admin: &Path) -> io::Result<()>;
    fn root_here(&self) -> io::Result<bool>;
    fn free(&self) -> io::Result<u64>;
    fn filesystem(&self) -> io::Result<String>;
    fn stat(&self, path: &Path) -> io::Result<Stat>;
    fn list(&self, dir: &Path) -> io::Result<Vec<OsString>>;
    fn fingerprint(&self, path: &Path) -> io::Result<(Stat, Fingerprint)>;
    fn read(&self, path: &Path, limit: usize) -> io::Result<(Stat, Vec<u8>)>;
    fn mkdir(&self, dir: &Path, mode: u32) -> io::Result<()>;
    /// Always creates a fresh file. Splitting durability out lets a test
    /// lose the contents, the name, or both.
    fn create(&self, path: &Path, bytes: &[u8], mode: u32, mtime: Option<Time>)
    -> io::Result<Stat>;
    fn rename(&self, from: &Path, to: &Path, how: Move) -> io::Result<()>;
    fn sync(&self, path: &Path, dir: bool) -> io::Result<()>;
    /// Only an empty directory, never a document or a link.
    fn remove_empty(&self, path: &Path) -> io::Result<()>;
    fn remove(&self, path: &Path, dir: bool) -> io::Result<()>;
    fn hold(&self, path: &Path, how: Hold) -> io::Result<Self::Guard>;
    fn open_elsewhere(&self, path: &Path) -> io::Result<bool>;
}

#[cfg(test)]
pub(super) mod faults;
#[cfg(test)]
mod tests;
