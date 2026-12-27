//! A file with no ledger owner can be exported or explicitly discarded.
//! Consult both types of durable ownership before touching the path.
//! During a move the name can be reserved without an Old row.
use super::*;
use crate::folder::files::Kind;
use deve_ledger::store::folder::{Fingerprint, Old, Publish};

/// A private regular file for which no row supplies a document.
pub struct Unknown {
    /// A single directory entry, in the filesystem's encoding.
    pub name: Vec<u8>,
    /// Exact byte count at the last look.
    pub size: u64,
}

impl Run<'_> {
    /// Include empty copies left by a restore. Do not infer ownership
    /// from the shape or the contents of a name.
    pub fn unknown(&mut self, writer: &mut Connection) -> Result<Vec<Unknown>> {
        // The store still owns its own copies while the root is gone.
        // Never supplement that list with names from a replacement.
        if self.bound.row.halt == Some(Halt::Folder) {
            return Ok(Vec::new());
        }
        match self.bound.unknown(writer) {
            Err(Error::Code(Code::FolderHalted)) if self.bound.row.halt == Some(Halt::Folder) => {
                Ok(Vec::new())
            }
            result => result,
        }
    }

    /// Read a bounded part. A caller joins only parts of one revision.
    pub fn fragment(
        &mut self,
        writer: &mut Connection,
        name: &[u8],
        offset: u64,
        max: usize,
    ) -> Result<(Vec<u8>, [u8; 32], Option<u64>)> {
        let path = self.bound.unowned(writer, name)?;
        let (stat, data) = self.bound.fs.fragment(&path, offset, max)?;
        let mut tag = Vec::new();
        tag.extend(stat.id.inode.to_be_bytes());
        tag.extend(stat.size.to_be_bytes());
        for t in [stat.id.birth, Some(stat.mtime), Some(stat.ctime)]
            .into_iter()
            .flatten()
        {
            tag.extend(t.seconds.to_be_bytes());
            tag.extend(t.nanos.to_be_bytes());
        }
        let end = offset + data.len() as u64;
        Ok((
            data,
            Fingerprint::of(&tag).hash,
            (end < stat.size).then_some(end),
        ))
    }

    /// Discard a single unknown copy selected by the user. This is the
    /// only operation allowed to remove an untracked old file.
    pub fn discard_unknown(&mut self, writer: &mut Connection, name: &[u8]) -> Result<()> {
        self.bound.verify(writer)?;
        let path = self.bound.unowned(writer, name)?;
        self.bound.fs.remove(&path, false)?;
        self.bound.fs.sync(Path::new(publish::OLD), true)?;
        Ok(())
    }
}

impl<F: Files> Bound<'_, F> {
    fn unknown(&mut self, writer: &mut impl Writer) -> Result<Vec<Unknown>> {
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
                unknown.push(Unknown {
                    name: bytes.to_vec(),
                    size: file.size,
                });
            }
        }
        Ok(unknown)
    }

    fn unowned(&mut self, writer: &mut impl Writer, name: &[u8]) -> Result<PathBuf> {
        // Use the spelling actually returned by the directory. This
        // also rules out traversal, aliases and other path components.
        if !self.unknown(writer)?.iter().any(|f| f.name == name) {
            return Err(Error::Code(Code::PathBlocked));
        }
        Ok(Path::new(publish::OLD).join(OsStr::from_bytes(name)))
    }
}
