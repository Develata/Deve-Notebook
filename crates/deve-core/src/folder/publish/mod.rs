//! Publish a particular version. The only way into the public tree is
//! from old/, after the host has made the departure from new/ durable.
mod old;
mod swap;
pub(super) use old::{Displaced, Inspection, Sample};
pub(super) use swap::move_out;
pub(super) mod restart;
use super::{
    Code, Error, Result, SameFile,
    binding::{self, Bound, hex},
    bridge::Writer,
    files::{Files, Kind, Move, Stat},
    state::{self, Change, Snapshot},
};
use deve_ledger::store::folder::{
    Answer, Attributes, Destination, Document, Fingerprint, Folder, Halt, Old, Publish, Record,
    Strategy, Time, Token, Version,
};
use deve_model::{DocId, Frontier};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Component, Path, PathBuf},
};

pub(super) const NEW: &str = ".deve/new";
pub(super) const OLD: &str = ".deve/old";
pub(super) const LIMIT: u64 = 256_000_000;
pub(super) const GROUP: usize = 64;
const WAIT: u64 = 600_000;
const BLOCKED: Error = Error::Code(Code::PathBlocked);
const FULL: Error = Error::Code(Code::OldFilesFull);

pub(super) fn private(dir: &str, name: Token) -> PathBuf {
    Path::new(dir).join(hex(&name))
}

pub(super) fn stat(fs: &impl Files, path: &Path) -> Result<Option<Stat>> {
    match fs.stat(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn public(path: &Path) -> Result<&Path> {
    if path.components().any(|part| {
        !matches!(part, Component::Normal(name)
        if !name.as_encoded_bytes().starts_with(b"."))
    }) {
        return Err(BLOCKED);
    }
    path.parent().ok_or(BLOCKED)
}

// The file can have come from another program. Before accepting
// its observed contents, persist both the file and its name, then
// check that the observation still applies.
pub(super) fn sync_observed(fs: &impl Files, path: &Path, seen: Stat) -> Result<()> {
    fs.sync(path, false)?;
    fs.sync(path.parent().ok_or(BLOCKED)?, true)?;
    if stat(fs, path)? != Some(seen) {
        return Err(Error::Stale);
    }
    Ok(())
}

pub(super) fn attributes(file: Stat) -> Attributes {
    Attributes {
        size: file.size,
        modified: file.mtime,
        changed: file.ctime,
    }
}

// Sample the clock before looking at the file. Even an equal
// fingerprint cannot stand in for a future read
// while the filesystem can still report the same timestamp.
pub(super) fn reusable(file: Stat, looked: Option<u64>) -> Option<Attributes> {
    let cutoff = (i128::from(looked?) - 2_000) * 1_000_000;
    let newest = file.mtime.max(file.ctime);
    let stamp = i128::from(newest.seconds) * 1_000_000_000 + i128::from(newest.nanos);
    (stamp <= cutoff).then(|| attributes(file))
}

// A document can be on its way to a new public name. Its Old
// row accounts for the private hop, never a licence to retire it.
pub(super) fn parked(open: Option<&Publish>, name: Token) -> bool {
    matches!(open, Some(Publish::Rename { via: Some(n), .. }) if *n == name)
}

pub(super) fn reserved(open: &Publish) -> [Option<Token>; 2] {
    match open {
        Publish::Write { stage, old, .. } => [Some(*stage), *old],
        Publish::Rename { via, .. } => [*via, None],
        Publish::Remove(name) => [Some(*name), None],
        Publish::RemoveDir => [None, None],
    }
}

#[derive(Default)]
pub(super) struct Inventory {
    names: BTreeSet<Token>,
    by_doc: BTreeMap<DocId, Vec<Token>>,
    bytes: u64,
    pub largest: Option<(Token, u64)>,
}

impl Inventory {
    pub fn load(fs: &impl Files, writer: &impl Writer, id: Token) -> Result<Self> {
        let mut list = Self::default();
        writer.reader().folder(|view| {
            view.visit::<Publish>(&id, |_, p| {
                for n in reserved(&p).into_iter().flatten() {
                    if !list.names.insert(n) {
                        return Err(deve_ledger::store::StoreError::FolderCorrupt(
                            "private name in two publishes",
                        ));
                    }
                }
                Ok(true)
            })?;
            view.visit::<Old>(&id, |(_, name), old| {
                if !list.names.insert(name) {
                    let open = view.get::<Publish>((id, old.doc))?;
                    if parked(open.as_ref(), name) {
                        return Ok(true);
                    }
                    return Err(deve_ledger::store::StoreError::FolderCorrupt(
                        "private name already owned",
                    ));
                }
                list.by_doc.entry(old.doc).or_default().push(name);
                Ok(true)
            })
        })?;
        // No file of the folder is ever opened on the engine thread or
        // while pinning a read transaction.
        for names in list.by_doc.values() {
            for &name in names {
                if let Some(file) = stat(fs, &private(OLD, name))? {
                    list.bytes = list.bytes.saturating_add(file.size);
                    if list.largest.is_none_or(|(_, size)| file.size > size) {
                        list.largest = Some((name, file.size));
                    }
                }
            }
        }
        Ok(list)
    }

    pub fn draw(&mut self, fs: &impl Files) -> Result<Token> {
        for _ in 0..64 {
            let name = fs.token()?;
            if self.names.insert(name)
                && stat(fs, &private(NEW, name))?.is_none()
                && stat(fs, &private(OLD, name))?.is_none()
            {
                return Ok(name);
            }
        }
        Err(Error::Io(io::Error::other("no unused private name")))
    }

    pub fn documents(&self) -> &BTreeMap<DocId, Vec<Token>> {
        &self.by_doc
    }
    pub fn old(&self, doc: DocId) -> &[Token] {
        self.by_doc.get(&doc).map_or(&[], Vec::as_slice)
    }
}

pub(super) struct Target {
    pub node: DocId,
    pub path: PathBuf,
    pub to: Destination,
    /// The scan authorizes filling a gap. A missing file can also be
    /// an intentional deletion, which must be left for the scan.
    pub missing: bool,
}

pub(super) struct Batch<'a, F: Files> {
    fs: &'a F,
    id: Token,
    row: &'a mut Folder,
    store: PathBuf,
    inventory: Inventory,
    opening: Vec<Change>,
    work: Vec<Staged>,
}

struct Staged {
    snapshot: Snapshot,
    path: PathBuf,
    replacing: bool,
}

impl<F: Files> Bound<'_, F> {
    pub fn batch(&mut self, writer: &mut impl Writer, store: &Path) -> Result<Batch<'_, F>> {
        self.verify(writer)?;
        let inventory = Inventory::load(self.fs, writer, self.id)?;
        Ok(Batch {
            fs: self.fs,
            id: self.id,
            row: &mut self.row,
            store: store.to_path_buf(),
            inventory,
            opening: Vec::new(),
            work: Vec::new(),
        })
    }
}

fn mtime(file: Option<Stat>, now: Option<u64>) -> Option<Time> {
    let previous = file.map(|s| Time {
        seconds: s.mtime.seconds.saturating_add(2),
        nanos: s.mtime.nanos,
    });
    let clock = now.map(|ms| Time {
        seconds: (ms / 1000) as i64,
        nanos: (ms % 1000) as u32 * 1_000_000,
    });
    previous.max(clock)
}

fn observed(
    previous: Option<&Record>,
    to: &Destination,
    file: super::FileId,
    version: Version,
    read: Option<Attributes>,
    published: Option<u64>,
) -> Record {
    let mut history = match previous.and_then(|rec| rec.doc.as_deref()) {
        Some(doc) => doc.history.clone(),
        None => state::history(version.clone(), false),
    };
    let observed = version.text;
    state::visit(&mut history, version, false);
    Record {
        at: to.at.clone(),
        chosen_for: Some(to.chosen_for.clone()),
        file,
        gone: false,
        missing: None,
        present: previous.and_then(|rec| rec.present).or(published),
        trashed: None,
        answer: Answer::None,
        doc: Some(Box::new(Document {
            history,
            observed,
            read,
            pause: None,
            published,
        })),
    }
}

impl<F: Files> Batch<'_, F> {
    // 1 Look. Do not use an inode or a cached timestamp as a proof of text.
    fn look(
        &self,
        writer: &impl Writer,
        target: &Target,
        version: &Version,
    ) -> Result<(Snapshot, Option<Stat>, bool)> {
        public(&target.path)?;
        if target.path.file_name() != Some(target.to.at.name.as_ref()) {
            return Err(BLOCKED);
        }
        let snapshot = Snapshot::read(writer, self.id, target.node)?;
        if snapshot.open.is_some()
            || self.opening.iter().any(|c| c.before.node == target.node)
            || self.opening.len() >= GROUP
            || self.row.halt.is_some()
        {
            return Err(Error::Stale);
        }
        let doc = if let Some(record) = snapshot.record.as_ref() {
            let doc = record.doc.as_deref().ok_or(BLOCKED)?;
            let displaced = target.missing
                && record.present.is_none()
                && record.missing.is_none()
                && doc.read.is_none();
            if record.gone || record.at != target.to.at && !displaced || doc.pause.is_some() {
                return Err(Error::Stale);
            }
            Some(doc)
        } else {
            None
        };
        let Some(file) = stat(self.fs, &target.path)? else {
            if doc.is_some() && !target.missing {
                return Err(Error::Stale);
            }
            return Ok((snapshot, None, false));
        };
        // Filling a known gap is create-only. Even the same text
        // can belong to another node which has just taken the name.
        if target.missing {
            return Err(Error::Stale);
        }
        if file.kind != Kind::File {
            return Err(BLOCKED);
        }
        if file.size != doc.map_or(version.text.len, |d| d.observed.len) {
            return Err(if doc.is_some() { Error::Stale } else { BLOCKED });
        }
        let (file, bytes) = self.fs.fingerprint(&target.path)?;
        // Equal texts can exchange their names. Until the next
        // pairing, do not publish an edit into the other file.
        if self.row.identity
            && let Some(record) = &snapshot.record
            && !record.file.matches(file.id)
        {
            return Err(Error::Stale);
        }
        if let Some(doc) = doc
            && bytes != doc.observed
        {
            return Err(Error::Stale);
        }
        if bytes == version.text {
            return Ok((snapshot, Some(file), true));
        }
        if doc.is_none() {
            return Err(BLOCKED);
        }
        if file.links != 1 {
            return Err(Error::Code(Code::HardLinked));
        }
        Ok((snapshot, Some(file), false))
    }

    // 2 Stage. Consume each text before asking for another document in
    // this batch. Two short ledger transactions can then cover the group.
    pub fn stage(
        &mut self,
        writer: &mut impl Writer,
        target: Target,
        heads: Frontier,
        text: &str,
        now: Option<u64>,
    ) -> Result<()> {
        let version = Version {
            heads,
            text: Fingerprint::of(text.as_bytes()),
        };
        let (snapshot, file, same) = self.look(writer, &target, &version)?;
        let mut change = Change {
            before: snapshot,
            record: None,
            open: None,
            displaced: Vec::new(),
        };
        let previous = change.before.record.as_ref();
        let last = previous.and_then(|r| r.doc.as_ref()?.published);
        let old = self.inventory.old(target.node);
        let mut fallback = false;
        for &name in old {
            let old = Displaced::read(writer, self.id, name)?;
            match old.inspect(self.fs, writer, self.id, self.row, now)? {
                Inspection::Waiting { timed } => fallback |= timed,
                Inspection::Retire(_) => {}
                Inspection::Changed(_) => return Err(Error::Stale),
            }
        }
        fallback |= !self.row.can_ask;
        if same {
            let file = file.expect("equal file exists");
            // Already there, possibly by the hand of another program.
            sync_observed(self.fs, &target.path, file)?;
            let mut current = observed(
                previous,
                &target.to,
                file.id,
                version,
                reusable(file, now),
                last,
            );
            current.present = current.present.or(now);
            change.record = Some(current);
            if change.record != change.before.record {
                self.opening.push(change);
            }
            return Ok(());
        }
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("Look")?;
        if fallback && old.len() >= 21 {
            return Err(FULL);
        }
        if fallback
            && let Some(last) = last
            && now.is_none_or(|time| time.saturating_sub(last) < 30_000)
        {
            return Err(Error::Stale);
        }
        let space = self
            .inventory
            .bytes
            .saturating_add(file.map_or(0, |s| s.size));
        if self.inventory.bytes >= LIMIT || space > LIMIT {
            return Err(FULL);
        }
        let (same_disk, free) = self.fs.store_space(&self.store)?;
        if same_disk && free < LIMIT.saturating_add(version.text.len) {
            return Err(Error::Code(Code::LowSpace));
        }
        let stage = self.inventory.draw(self.fs)?;
        let old = if self.row.strategy == Strategy::TwoRenames && file.is_some() {
            Some(self.inventory.draw(self.fs)?)
        } else {
            None
        };
        let path = private(NEW, stage);
        let created = match self.fs.create(
            &path,
            text.as_bytes(),
            file.map_or(0o600, |f| f.mode),
            mtime(file, now),
        ) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                binding::halt(writer, self.id, self.row, Halt::Occupied)?;
                self.row.halt = Some(Halt::Occupied);
                return Err(Error::Code(Code::FolderHalted));
            }
            result => result?,
        };
        self.fs.sync(&path, false)?;
        self.fs.sync(Path::new(NEW), true)?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("Stage")?;
        // If the previous name is occupied, record the new choice
        // together with Open. A crash must not make that alias a move
        // by an external editor.
        change.record = previous.cloned();
        if target.missing
            && let Some(record) = &mut change.record
        {
            record.at = target.to.at.clone();
            record.chosen_for = Some(target.to.chosen_for.clone());
        }
        change.open = Some(Publish::Write {
            to: target.to,
            stage,
            old,
            file: created.id,
            version,
        });
        self.inventory.bytes = space;
        self.work.push(Staged {
            snapshot: Snapshot {
                node: target.node,
                record: change.record.clone(),
                open: change.open.clone(),
            },
            path: target.path,
            replacing: file.is_some(),
        });
        self.opening.push(change);
        Ok(())
    }

    // 3 Open. No rename happens before this returns successfully.
    fn open(&mut self, writer: &mut impl Writer) -> Result<()> {
        state::commit(writer, self.id, self.row, std::mem::take(&mut self.opening))
    }

    pub fn publish(
        mut self,
        writer: &mut impl Writer,
        now: impl Fn() -> Option<u64>,
    ) -> Result<Vec<(DocId, Error)>> {
        #[cfg(feature = "testkit")]
        let installing = !self.work.is_empty();
        self.open(writer)?;
        #[cfg(feature = "testkit")]
        if installing {
            crate::folder::probe::at("Open")?;
        }
        let mut closing = Vec::new();
        let mut errors = Vec::new();
        for work in self.work {
            let doc = work.snapshot.node;
            match work.install(self.fs, self.row.strategy, now()) {
                Ok(change) => closing.push(change),
                Err(Error::Code(Code::FolderHalted)) => {
                    binding::halt(writer, self.id, self.row, Halt::Occupied)?;
                    self.row.halt = Some(Halt::Occupied);
                    return Err(Error::Code(Code::FolderHalted));
                }
                Err(e) => errors.push((doc, e)),
            }
        }
        // 7 Close. Failed swaps remain open for settle on the next scan.
        state::commit(writer, self.id, self.row, closing)?;
        #[cfg(feature = "testkit")]
        if installing {
            crate::folder::probe::at("Close")?;
        }
        Ok(errors)
    }
}

#[cfg(test)]
mod tests;
