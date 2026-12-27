//! A file with no ledger owner can be exported or explicitly discarded.
//! Consult both types of durable ownership before touching the path.
//! During a move the name can be reserved without an Old row.
use super::*;
use crate::folder::files::Kind;
use deve_ledger::store::folder::{Old, Publish};

/// A private regular file for which no row supplies a document.
pub struct Unknown {
    /// A digest of the selected bytes followed by the exact native name.
    pub key: Vec<u8>,
    /// Exact byte count at the last look.
    pub size: u64,
}

const CHANGED: Error = Error::Code(Code::PathBlocked);

impl Run<'_> {
    /// Include empty copies left by a restore. Fingerprint only this
    /// page, without buffering even one complete old file in memory.
    pub fn unknown(
        &mut self,
        writer: &mut Connection,
        offset: u64,
        count: usize,
    ) -> Result<(Vec<Unknown>, bool)> {
        // The store still owns its own copies while the root is gone.
        // Never supplement that list with names from a replacement.
        if self.bound.row.halt == Some(Halt::Folder) {
            return Ok((Vec::new(), false));
        }
        let names = match self.bound.unknown(writer) {
            Err(Error::Code(Code::FolderHalted)) if self.bound.row.halt == Some(Halt::Folder) => {
                return Ok((Vec::new(), false));
            }
            result => result?,
        };
        let skip = usize::try_from(offset).unwrap_or(usize::MAX);
        let count = count.min(super::super::library::PAGE);
        let more = names.len().saturating_sub(skip) > count;
        let mut items = Vec::new();
        for name in names.into_iter().skip(skip).take(count) {
            let path = Path::new(publish::OLD).join(&name);
            let (_, bytes) = self.bound.fs.fingerprint(&path)?;
            let mut key = Vec::with_capacity(32 + name.len());
            key.extend(bytes.hash);
            key.extend(name.as_bytes());
            items.push(Unknown {
                key,
                size: bytes.len,
            });
        }
        Ok((items, more))
    }

    /// Read a bounded block. The client checks the complete stream
    /// against the selected key before making an export visible.
    pub fn fragment(
        &mut self,
        writer: &mut Connection,
        key: &[u8],
        offset: u64,
        max: usize,
    ) -> Result<(Vec<u8>, [u8; 32], Option<u64>)> {
        let (path, expected) = self.bound.unowned(writer, key)?;
        let (stat, data) = self.bound.fs.fragment(&path, offset, max)?;
        let end = offset + data.len() as u64;
        #[cfg(feature = "testkit")]
        if end < stat.size {
            crate::folder::probe::at(if offset == 0 {
                "ExportBlock"
            } else {
                "ExportMiddle"
            })?;
        }
        // One extra streaming read per export, never one per block.
        // A writer can replace the bytes without changing any times.
        if end == stat.size {
            let (last, value) = self.bound.fs.fingerprint(&path)?;
            if last != stat || value.hash != expected {
                return Err(CHANGED);
            }
        }
        Ok((data, expected, (end < stat.size).then_some(end)))
    }

    /// Only a user-selected, still unowned revision may be discarded.
    pub fn discard_unknown(&mut self, writer: &mut Connection, key: &[u8]) -> Result<()> {
        self.bound.verify(writer)?;
        let (path, expected) = self.bound.unowned(writer, key)?;
        let fs = self.bound.fs;
        #[cfg(target_os = "linux")]
        if self.bound.row.can_ask && fs.open_elsewhere(&path).unwrap_or(false) {
            return Err(CHANGED);
        }
        let (seen, value) = fs.fingerprint(&path)?;
        if value.hash != expected || seen.links != 1 || fs.stat(&path)? != seen {
            return Err(CHANGED);
        }
        match crate::folder::files::remove_old(fs, &path, self.bound.row.can_ask) {
            #[cfg(target_os = "macos")]
            Err(e) if e.raw_os_error() == Some(libc::EBUSY) => return Err(CHANGED),
            result => result?,
        }
        fs.sync(Path::new(publish::OLD), true)?;
        Ok(())
    }
}

impl<F: Files> Bound<'_, F> {
    fn unknown(&mut self, writer: &mut impl Writer) -> Result<Vec<std::ffi::OsString>> {
        // A restored store can still list and export its own copies.
        // Only inspect the marked directory. Discarding a disk file
        // additionally requires a live run number.
        if self.row.halt.is_some() {
            self.root_matches(writer)?;
        } else {
            self.verify(writer)?;
        }
        let mut owned = BTreeSet::new();
        writer.reader().folder(|view| {
            view.visit::<Old>(&self.id, |(_, name), _| {
                owned.insert(name);
                Ok(true)
            })?;
            view.visit::<Publish>(&self.id, |_, row| {
                owned.extend(publish::reserved(&row).into_iter().flatten());
                Ok(true)
            })
        })?;
        let dir = Path::new(publish::OLD);
        let mut unknown = Vec::new();
        for name in self.fs.list(dir)? {
            let bytes = name.as_bytes();
            if binding::token(&bytes.to_ascii_lowercase()).is_some_and(|n| owned.contains(&n)) {
                continue;
            }
            if let Some(file) = publish::stat(self.fs, &dir.join(&name))?
                && file.kind == Kind::File
            {
                unknown.push(name);
            }
        }
        Ok(unknown)
    }

    fn unowned(&mut self, writer: &mut impl Writer, key: &[u8]) -> Result<(PathBuf, [u8; 32])> {
        let (hash, name) = key.split_first_chunk::<32>().ok_or(CHANGED)?;
        // Use the spelling actually returned by the directory. This
        // also rules out traversal, aliases and other path components.
        if !self.unknown(writer)?.iter().any(|f| f.as_bytes() == name) {
            return Err(Error::Code(Code::PathBlocked));
        }
        Ok((Path::new(publish::OLD).join(OsStr::from_bytes(name)), *hash))
    }
}
