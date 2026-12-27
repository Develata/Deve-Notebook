//! The byte copy, the pause, and the old file's new expectation are
//! one local job. A byte count alone can never authorize replacement.
use super::{
    Code, Error, Result,
    binding::Bound,
    bridge::Writer,
    files::Files,
    intake::{Limits, Saved, Taken},
    jobs,
    publish::{self, Displaced},
    state::Snapshot,
};
use deve_ledger::store::{
    self,
    folder::{
        Answer, Changes, Fingerprint, Folder, Kept, Old, Pause, PauseCode, Record, Token, View,
        Write,
    },
};
use deve_model::DocId;
use std::path::Path;

const VERSIONS: usize = 64;

// Copies are global, but their references are per directory. Include
// detached bindings. Inspect only this document's public record in
// each, then the displaced rows, all on the cut that would discard it.
pub(super) fn referenced(view: &View, doc: DocId, hash: [u8; 32]) -> store::Result<bool> {
    let mut held = false;
    view.visit::<Folder>(&[], |id, _| {
        held = view
            .get::<Record>((id, doc))?
            .and_then(|r| r.doc)
            .is_some_and(|d| d.observed.hash == hash);
        Ok(!held)
    })?;
    if !held {
        view.visit::<Old>(&[], |_, old| {
            held = old.doc == doc
                && (old.expected.hash == hash || old.also.is_some_and(|fp| fp.hash == hash));
            Ok(!held)
        })?;
    }
    Ok(held)
}

pub(super) fn reason(pause: PauseCode) -> Code {
    match pause {
        PauseCode::NotUtf8 => Code::NotUtf8,
        PauseCode::FileTooLarge => Code::FileTooLarge,
        PauseCode::KeptFull => Code::KeptFull,
        PauseCode::TooManyChanges => Code::TooManyChanges,
        PauseCode::BaseNotRepresentable => Code::BaseNotRepresentable,
        PauseCode::CapacityExceeded => Code::CapacityExceeded,
    }
}

fn why(code: Code) -> Result<PauseCode> {
    Ok(match code {
        Code::NotUtf8 => PauseCode::NotUtf8,
        Code::FileTooLarge => PauseCode::FileTooLarge,
        Code::TooManyChanges => PauseCode::TooManyChanges,
        Code::BaseNotRepresentable => PauseCode::BaseNotRepresentable,
        Code::CapacityExceeded => PauseCode::CapacityExceeded,
        _ => return Err(Error::Code(code)),
    })
}

// Get, reuse and discard must agree on what makes one intact copy.
// Decoding the payload verifies its hash. Compare its paired length
// even if no bytes were found, before authorizing any replacement.
pub(super) fn checked(
    view: &View,
    key: (DocId, [u8; 32]),
    index: &[(DocId, [u8; 32], u64)],
) -> store::Result<Option<Kept>> {
    let bytes = view.get::<Kept>(key)?;
    let length = index
        .iter()
        .find_map(|&(id, hash, len)| ((id, hash) == key).then_some(len));
    if bytes.as_ref().map(|value| value.0.len() as u64) != length {
        return Err(store::StoreError::FolderCorrupt("kept length mismatch"));
    }
    Ok(bytes)
}

struct Copy {
    fingerprint: Fingerprint,
    contents: Kept,
    available: u64,
}

impl Copy {
    fn new(bytes: Vec<u8>, available: u64) -> Self {
        Self {
            fingerprint: Fingerprint::of(&bytes),
            contents: Kept(bytes),
            available,
        }
    }
    fn fits(&self, used: u64, count: usize) -> bool {
        count < VERSIONS && used.saturating_add(self.fingerprint.len) <= publish::LIMIT
    }
    fn enter(
        self,
        doc: DocId,
        view: &View,
        writes: &mut Changes,
    ) -> store::Result<std::result::Result<Fingerprint, Code>> {
        let fp = self.fingerprint;
        let key = (doc, fp.hash);
        let list = view.kept()?;
        if let Some(existing) = checked(view, key, &list)? {
            if existing != self.contents {
                return Err(store::StoreError::FolderCorrupt("kept content mismatch"));
            }
            return Ok(Ok(fp));
        }
        let used = list.iter().fold(0u64, |n, row| n.saturating_add(row.2));
        if !self.fits(used, list.len()) {
            return Ok(Err(Code::KeptFull));
        }
        if self.available < publish::LIMIT.saturating_add(fp.len) {
            return Ok(Err(Code::LowSpace));
        }
        writes.set(key, &self.contents)?;
        Ok(Ok(fp))
    }
}

struct Observed {
    before: Snapshot,
    displaced: Option<Displaced>,
    folder: Folder,
    id: Token,
}

impl Observed {
    fn load(binding: &Bound<'_, impl Files>, writer: &impl Writer, saved: &Saved) -> Result<Self> {
        let id = binding.id;
        let before = Snapshot::read(writer, id, saved.node)?;
        let displaced = saved
            .old
            .map(|name| Displaced::read(writer, id, name))
            .transpose()?;
        Ok(Self {
            before,
            displaced,
            folder: binding.row.clone(),
            id,
        })
    }

    fn current(&self, view: &View) -> store::Result<bool> {
        if !self.before.current(view, self.id)?
            || view.get::<Folder>(self.id)?.as_ref() != Some(&self.folder)
        {
            return Ok(false);
        }
        if let Some(file) = &self.displaced {
            return Ok(view.get::<Old>((self.id, file.name))?.as_ref() == Some(&file.row));
        }
        Ok(true)
    }

    fn pause(self, writer: &mut impl Writer, code: Code, contents: Option<Copy>) -> Result<Taken> {
        let mut cause = why(code)?;
        jobs::local(writer, move |_, view, writes, _, now| {
            if !self.current(view)? {
                return Ok(Write::Skip(Err(Error::Stale)));
            }
            let node = self.before.node;
            let old = self.displaced.is_some();
            let copied = if let Some(value) = contents {
                match value.enter(node, view, writes)? {
                    Ok(fp) => Some(fp),
                    Err(Code::KeptFull) => {
                        cause = PauseCode::KeptFull;
                        None
                    }
                    Err(code) => return Ok(Write::Skip(Err(Error::Code(code)))),
                }
            } else {
                None
            };
            if let (Some(mut saved), Some(fp)) = (self.displaced, copied) {
                saved.row.expected = fp;
                saved.row.also = None;
                writes.set((self.id, saved.name), &saved.row)?;
            }
            let mut outcome = Taken::Paused(reason(cause));
            if let Some(mut row) = self.before.record {
                let doc = row
                    .doc
                    .as_deref_mut()
                    .ok_or(store::StoreError::FolderRefused("non-document pause"))?;
                let last = doc.pause;
                let since = last
                    .filter(|p| p.old == old && p.code == cause && p.copied == copied)
                    .and_then(|p| p.since)
                    .or(now);
                doc.pause = Some(Pause {
                    code: cause,
                    copied,
                    old,
                    since,
                });
                if !old {
                    doc.read = None;
                    if let Some(fp) = copied {
                        doc.observed = fp;
                    }
                    if row.answer == Answer::Notebook {
                        // A restore answers one pause. Consume it with
                        // this observation, even if publishing is delayed.
                        row.answer = Answer::None;
                        if copied.is_some() && last.is_none_or(|p| p.copied == copied) {
                            doc.pause = None;
                            outcome = Taken::Recorded;
                        }
                    }
                }
                writes.set((self.id, node), &row)?;
            }
            Ok(Write::Rows(Ok(outcome)))
        })
    }
}

impl<F: Files> Bound<'_, F> {
    pub fn observe(
        &mut self,
        writer: &mut impl Writer,
        store: &Path,
        saved: &Saved,
        limits: Limits,
    ) -> Result<Taken> {
        let observed = Observed::load(self, writer, saved)?;
        let pause = observed
            .before
            .record
            .as_ref()
            .and_then(|r| r.doc.as_ref()?.pause);
        if saved.old.is_none()
            && let Some(pause) = pause
            && (pause.old
                || matches!(
                    pause.code,
                    PauseCode::TooManyChanges
                        | PauseCode::BaseNotRepresentable
                        | PauseCode::CapacityExceeded
                ) && observed
                    .before
                    .record
                    .as_ref()
                    .is_none_or(|r| r.answer == Answer::None))
        {
            return Ok(Taken::Paused(reason(pause.code)));
        }
        match self.take_save(writer, store, saved, limits)? {
            Taken::Keep(code, bytes) => {
                let kept = if let Some(bytes) = bytes {
                    let (_, available) = self.fs.store_space(store)?;
                    Some(Copy::new(bytes, available))
                } else {
                    None
                };
                #[cfg(feature = "testkit")]
                crate::folder::probe::at("BeforePause")?;
                let outcome = observed.pause(writer, code, kept)?;
                #[cfg(feature = "testkit")]
                crate::folder::probe::at("AfterPause")?;
                Ok(outcome)
            }
            taken => Ok(taken),
        }
    }

    pub fn answer_document(
        &mut self,
        writer: &mut impl Writer,
        node: DocId,
        answer: Answer,
    ) -> Result<()> {
        self.verify(writer)?;
        let mut change = Snapshot::read(writer, self.id, node)?.change();
        let row = change.record.as_mut().ok_or(Error::Stale)?;
        let doc = row.doc.as_mut().ok_or(Error::Stale)?;
        if let Some(pause) = doc.pause {
            if pause.old {
                if answer != Answer::Files {
                    return Err(Error::Code(reason(pause.code)));
                }
                doc.pause = None;
            } else if answer == Answer::Files {
                doc.pause = None;
            }
        }
        if answer == Answer::Notebook && row.chosen_for.as_ref().is_some_and(|p| *p != row.at) {
            // A per-document restore retries the preferred spelling.
            // Keep the reverse binding if the file has already moved,
            // so the next scan can still recognise the external move.
            let catalog = super::scan::Catalog::load(writer.reader(), self.id)?;
            if let Ok(path) = catalog.path(&row.at)
                && publish::stat(self.fs, &path)?.is_some_and(|s| s.id == row.file)
            {
                row.chosen_for = None;
            }
        }
        row.answer = answer;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("BeforeResume")?;
        super::state::commit(writer, self.id, &self.row, vec![change])?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("AfterResume")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
