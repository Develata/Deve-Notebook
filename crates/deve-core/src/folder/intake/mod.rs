//! Intake of an observed file. All file operations, history reads and
//! diff work run here on the folder side of the writer connection.
mod ranges;
mod versions;
pub(super) mod write;
use super::{
    Code, Error, Result, base,
    binding::Bound,
    bridge::Writer,
    files::{Files, Kind, Stat},
    publish::{self, Displaced},
    state::{self, Snapshot},
};
use crate::diff::lines::{self, Script};
use deve_ledger::store::{
    self, DiffRun,
    folder::{
        Answer, Attributes, Candidate, Document, FileId, Fingerprint, Folder, History, Mark, Old,
        Reason, Token, Version, Visit,
    },
};
use deve_model::{BranchId, DocId, Frontier};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
pub(super) use versions::text;

const CORRUPT: Error = Error::Code(Code::FolderCorrupt);
pub(super) const MAX_FILE: usize = 16 * 1024 * 1024;
pub(super) const QUIET: Duration = Duration::from_secs(2);
pub(super) const LONG: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub ops: usize,
    pub body: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            ops: 100_000,
            body: deve_ledger::MAX_BODY_LEN,
        }
    }
}

impl From<base::Error> for Error {
    fn from(err: base::Error) -> Self {
        match err {
            base::Error::Read(e) => Self::Store(e),
            base::Error::Invalid => CORRUPT,
            base::Error::Diff(lines::Error::TooManyChanges) => Self::Code(Code::TooManyChanges),
            base::Error::Diff(lines::Error::Defect(_)) => Self::Code(Code::BuilderDefect),
        }
    }
}

#[derive(Debug)]
pub(super) enum Taken {
    Wait(Duration),
    Recorded,
    Paused(Code),
    Edited,
    Asked,
    Keep(Code, Option<Vec<u8>>),
}

pub(super) struct Saved {
    pub node: DocId,
    pub old: Option<Token>,
    pub path: PathBuf,
    pub seen: Stat,
    pub looked: Option<u64>,
    pub quiet: Duration,
}

struct Source {
    before: Snapshot,
    old: Option<Displaced>,
    file: FileId,
    read: Option<Attributes>,
    answer: Answer,
}

impl Source {
    fn load(writer: &impl Writer, id: Token, folder: &Folder, saved: &Saved) -> Result<Self> {
        let before = Snapshot::read(writer, id, saved.node)?;
        let record = before.record.as_ref();
        if before.open.is_some() || record.is_some_and(|r| r.doc.is_none()) {
            return Err(Error::Stale);
        }
        let old = match saved.old {
            Some(name) => {
                let item = Displaced::read(writer, id, name)?;
                if item.row.doc != saved.node || item.path() != saved.path {
                    return Err(Error::Stale);
                }
                Some(item)
            }
            None => {
                publish::public(&saved.path)?;
                if saved.path.file_name() != Some(record.ok_or(Error::Stale)?.at.name.as_ref()) {
                    return Err(Error::Stale);
                }
                None
            }
        };
        let answer = record
            .map(|r| r.answer)
            .filter(|a| *a != Answer::None)
            .unwrap_or(folder.answer);
        Ok(Self {
            before,
            old,
            file: saved.seen.id,
            read: publish::reusable(saved.seen, saved.looked),
            answer,
        })
    }

    fn document(&self) -> &Document {
        self.before
            .record
            .as_ref()
            .and_then(|r| r.doc.as_deref())
            .expect("source is a document")
    }

    fn history(&self) -> &History {
        self.old
            .as_ref()
            .map_or_else(|| &self.document().history, |old| &old.row.history)
    }

    fn answer(&self) -> Answer {
        self.answer
    }

    fn current(&self, view: &store::folder::View, id: Token) -> store::Result<bool> {
        if !self.before.current(view, id)? {
            return Ok(false);
        }
        if let Some(old) = &self.old {
            return Ok(view.get::<Old>((id, old.name))?.as_ref() == Some(&old.row));
        }
        Ok(true)
    }

    fn remember(
        self,
        id: Token,
        writes: &mut store::folder::Changes,
        fingerprint: Fingerprint,
        version: Option<Version>,
        save: bool,
    ) -> store::Result<()> {
        if let Some(mut old) = self.old {
            if let Some(version) = version {
                state::visit(&mut old.row.history, version, save);
            }
            old.row.expected = fingerprint;
            old.row.also = None;
            writes.set((id, old.name), &old.row)
        } else {
            let mut record = self.before.record.expect("source is a document");
            record.file = self.file;
            record.missing = None;
            record.answer = Answer::None;
            let doc = record.doc.as_deref_mut().expect("source is a document");
            if let Some(version) = version {
                state::visit(&mut doc.history, version, save);
            }
            doc.observed = fingerprint;
            doc.read = self.read;
            doc.pause = None;
            writes.set((id, self.before.node), &record)
        }
    }
}

struct Decision {
    main: Frontier,
    choice: Choice,
}

enum Choice {
    Known(Option<Version>),
    Ask {
        reason: Reason,
        script: Script,
    },
    Edit {
        parents: Frontier,
        script: Script,
        delta: Vec<DiffRun>,
        marks: Vec<Mark>,
    },
}

fn limited(code: Code) -> bool {
    matches!(
        code,
        Code::TooManyChanges | Code::CapacityExceeded | Code::BaseNotRepresentable
    )
}

impl<F: Files> Bound<'_, F> {
    pub fn take_save(
        &mut self,
        writer: &mut impl Writer,
        store: &Path,
        saved: &Saved,
        limits: Limits,
    ) -> Result<Taken> {
        self.verify(writer)?;
        let file = Source::load(writer, self.id, &self.row, saved)?;
        let path = &saved.path;
        if saved.seen.kind != Kind::File {
            return Err(Error::Code(Code::PathBlocked));
        }
        if saved.quiet < QUIET {
            return Ok(Taken::Wait(QUIET - saved.quiet));
        }
        // A private old file was already checked by the kernel.
        // Do not give a public path another name, even momentarily.
        #[cfg(target_os = "macos")]
        let ask = saved.old.is_none();
        #[cfg(target_os = "linux")]
        let ask = self.row.can_ask;
        if saved.quiet < LONG && ask && self.fs.open_elsewhere(path).unwrap_or(false) {
            return Ok(Taken::Wait(LONG - saved.quiet));
        }
        if saved.seen.size > MAX_FILE as u64 {
            if self.fs.stat(path)? != saved.seen {
                return Err(Error::Stale);
            }
            return Ok(Taken::Keep(Code::FileTooLarge, None));
        }
        let (seen, bytes) = self.fs.read(path, MAX_FILE)?;
        if seen != saved.seen {
            return Err(Error::Stale);
        }
        let fingerprint = Fingerprint::of(&bytes);
        let draft = match String::from_utf8(bytes) {
            Ok(draft) => draft,
            Err(e) => {
                publish::sync_observed(self.fs, path, saved.seen)?;
                return Ok(Taken::Keep(Code::NotUtf8, Some(e.into_bytes())));
            }
        };
        if let Some(old) = &file.old {
            // Another invalid version is kept by the byte path above.
            // A later valid save must wait for the explicit resume, even
            // if a writer still holds the same old descriptor.
            if let Some(pause) = file
                .before
                .record
                .as_ref()
                .and_then(|r| r.doc.as_ref()?.pause)
                .filter(|p| p.old)
            {
                return Ok(Taken::Paused(super::kept::reason(pause.code)));
            }
            if old.row.expected == fingerprint || old.row.also == Some(fingerprint) {
                return Ok(Taken::Recorded);
            }
        } else if file.document().observed == fingerprint
            && file.document().pause.is_none()
            && file.document().read == file.read
            && file
                .before
                .record
                .as_ref()
                .is_some_and(|r| r.file == seen.id && r.answer == Answer::None)
        {
            return Ok(Taken::Recorded);
        }
        let decision = match versions::decide(writer.reader(), self.id, &file, &draft, fingerprint)
        {
            Err(Error::Code(code)) if limited(code) => {
                publish::sync_observed(self.fs, path, saved.seen)?;
                return Ok(Taken::Keep(code, Some(draft.into_bytes())));
            }
            result => result?,
        };
        if matches!(
            decision.choice,
            Choice::Ask {
                reason: Reason::CutShort,
                ..
            }
        ) && saved.quiet < LONG
        {
            return Ok(Taken::Wait(LONG - saved.quiet));
        }
        let (_, free) = self.fs.store_space(store)?;
        #[cfg(feature = "testkit")]
        let limits = if crate::folder::probe::at("Ops").is_err() {
            Limits { ops: 0, ..limits }
        } else if crate::folder::probe::at("Body").is_err() {
            Limits {
                body: 150,
                ..limits
            }
        } else {
            limits
        };
        let pending = write::Pending::new(self, file, decision, fingerprint, free, limits)?;
        publish::sync_observed(self.fs, path, saved.seen)?;
        pending.apply(writer, draft)
    }
}

#[cfg(test)]
mod tests;
