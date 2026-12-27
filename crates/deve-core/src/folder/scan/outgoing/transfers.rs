//! Open a name change before moving anything. Close only after both
//! directories have acknowledged the new names.
use super::*;
use crate::folder::files::Kind;
use publish::{OLD, move_out, private, public, stat};

pub(super) fn begin(
    binding: &Bound<'_, impl Files>,
    writer: &mut impl Writer,
    node: NodeId,
    open: Publish,
) -> Result<Snapshot> {
    use store::folder::Write;
    let id = binding.id;
    let expected = binding.row.clone();
    crate::folder::jobs::local(writer, move |_, view, writes, _, now| {
        let key = (id, node);
        let record = view.get::<Record>(key)?;
        if record.is_none()
            || view.get::<Publish>(key)?.is_some()
            || view.get::<Folder>(id)?.as_ref() != Some(&expected)
        {
            return Ok(Write::Skip(Err(Error::Stale)));
        }
        // A parked document must have its history and expectation
        // even if the next system call is the last one of this run.
        if let Publish::Rename {
            via: Some(name), ..
        } = &open
            && let Some(doc) = record.as_ref().and_then(|r| r.doc.as_deref())
        {
            if view.get::<Old>((id, *name))?.is_some() {
                return Ok(Write::Skip(Err(Error::Stale)));
            }
            writes.set((id, *name), &restart::old(node, doc, now))?;
        }
        writes.set(key, &open)?;
        Ok(Write::Rows(Ok(Snapshot {
            node,
            record,
            open: Some(open),
        })))
    })
}

fn durable(fs: &impl Files, from: &Path, to: &Path) -> Result<()> {
    let a = from.parent().ok_or(BLOCKED)?;
    let b = to.parent().ok_or(BLOCKED)?;
    fs.sync(b, true)?;
    if a != b {
        fs.sync(a, true)?;
    }
    Ok(())
}

pub(in crate::folder::scan) struct Rename {
    pub node: NodeId,
    pub from: PathBuf,
    pub to: PathBuf,
    pub location: Destination,
    pub via: Option<Token>,
}

impl Rename {
    pub fn start(&self, binding: &Bound<'_, impl Files>, writer: &mut impl Writer) -> Result<()> {
        let fs = binding.fs;
        public(&self.from)?;
        public(&self.to)?;
        let before = fs.stat(&self.from)?;
        let open = Publish::Rename {
            to: self.location.clone(),
            via: self.via,
        };
        let snap = begin(binding, writer, self.node, open)?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("BeforeRename")?;
        let row = snap.record.ok_or(CORRUPT)?;
        if row.file != before.id
            || before.kind
                != if row.doc.is_some() {
                    Kind::File
                } else {
                    Kind::Directory
                }
        {
            return Err(Error::Stale);
        }
        if let Some(name) = self.via {
            let tmp = private(OLD, name);
            move_out(fs, &self.from, &tmp)?;
            durable(fs, &self.from, &tmp)?;
            #[cfg(feature = "testkit")]
            crate::folder::probe::at("Parked")?;
        }
        Ok(())
    }
    // A failed exclusive rename has not changed either name. Before
    // each new attempt persist the exact target used by crash recovery.
    fn alternative(
        &mut self,
        binding: &Bound<'_, impl Files>,
        writer: &mut impl Writer,
        source: &Path,
        mut snap: Snapshot,
    ) -> Result<Snapshot> {
        let fs = binding.fs;
        let rules = walk::rules(fs)?;
        let dir = snap.record.as_ref().ok_or(CORRUPT)?.doc.is_none();
        let kind = if dir { NodeKind::Dir } else { NodeKind::Doc };
        let wanted = self.location.chosen_for.name.clone();
        let mut tried = BTreeSet::from([self.location.at.name.clone()]);
        for leaf in [false, true]
            .into_iter()
            .flat_map(|ascii| proposals(self.node, kind, &wanted, ascii))
        {
            if !tried.insert(leaf.clone()) {
                continue;
            }
            let Some(leaf) = spelling(fs, leaf)? else {
                continue;
            };
            let path = self.to.with_file_name(&leaf);
            if rules.ignored(&path, dir) {
                continue;
            }
            match stat(fs, &path) {
                Ok(Some(_)) => continue,
                Err(Error::Io(e)) if invalid_spelling(&e) => continue,
                Err(e) => return Err(e),
                Ok(None) => {}
            }
            self.to = path;
            self.location.at.name = leaf;
            let mut change = snap.change();
            change.open = Some(Publish::Rename {
                to: self.location.clone(),
                via: self.via,
            });
            state::commit(writer, binding.id, &binding.row, vec![change])?;
            snap = Snapshot::read(writer, binding.id, self.node)?;
            match fs.rename(source, &self.to, Move::Exclusive) {
                Ok(()) => return Ok(snap),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(BLOCKED)
    }

    pub fn finish(
        mut self,
        binding: &Bound<'_, impl Files>,
        writer: &mut impl Writer,
    ) -> Result<(NodeId, Info)> {
        let fs = binding.fs;
        let mut snap = Snapshot::read(writer, binding.id, self.node)?;
        let Some(Publish::Rename { to, via }) = &snap.open else {
            return Err(Error::Stale);
        };
        if *to != self.location || *via != self.via {
            return Err(Error::Stale);
        }
        let source = self
            .via
            .map_or_else(|| self.from.clone(), |n| private(OLD, n));
        if let Err(e) = fs.rename(&source, &self.to, Move::Exclusive) {
            if e.kind() != std::io::ErrorKind::AlreadyExists
                || (self.via.is_none() && snap.record.as_ref().is_some_and(|r| r.doc.is_none()))
            {
                return Err(e.into());
            }
            snap = self.alternative(binding, writer, &source, snap)?;
        }
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("Renamed")?;
        durable(fs, &source, &self.to)?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("RenameSynced")?;
        let found = fs.stat(&self.to)?;
        let mut change = snap.change();
        let row = change.record.as_mut().ok_or(CORRUPT)?;
        if found.kind
            != if row.doc.is_some() {
                Kind::File
            } else {
                Kind::Directory
            }
        {
            // Do not replace an editor's file even when undoing a race.
            fs.rename(&self.to, &self.from, Move::Exclusive)?;
            durable(fs, &self.to, &self.from)?;
            return Err(BLOCKED);
        }
        row.at = self.location.at;
        row.chosen_for = Some(self.location.chosen_for);
        row.file = found.id;
        if let Some(doc) = row.doc.as_mut() {
            doc.read = None;
        }
        let info = Info::from_record(row.clone());
        change.open = None;
        state::commit(writer, binding.id, &binding.row, vec![change])?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("RenameClosed")?;
        Ok((self.node, info))
    }
}

pub(super) fn retire(
    binding: &Bound<'_, impl Files>,
    writer: &mut impl Writer,
    node: NodeId,
    path: &Path,
    token: Option<Token>,
    now: Option<u64>,
) -> Result<()> {
    let fs = binding.fs;
    let parent = public(path)?;
    let file = stat(fs, path)?;
    let change = if let Some(file) = file {
        if let Some(name) = token {
            if file.kind != Kind::File {
                return Err(BLOCKED);
            }
            let saved = private(OLD, name);
            let snapshot = begin(binding, writer, node, Publish::Remove(name))?;
            #[cfg(feature = "testkit")]
            crate::folder::probe::at("BeforeRemove")?;
            move_out(fs, path, &saved)?;
            #[cfg(feature = "testkit")]
            crate::folder::probe::at("Removed")?;
            durable(fs, path, &saved)?;
            #[cfg(feature = "testkit")]
            crate::folder::probe::at("RemoveSynced")?;
            if fs.stat(&saved)?.kind != Kind::File {
                fs.rename(&saved, path, Move::Exclusive)?;
                durable(fs, &saved, path)?;
                return Err(BLOCKED);
            }
            restart::removed(snapshot, name, now)?
        } else {
            if file.kind != Kind::Directory {
                return Err(BLOCKED);
            }
            let mut change = begin(binding, writer, node, Publish::RemoveDir)?.change();
            if fs.list(path)?.is_empty() {
                match fs.remove_empty(path) {
                    Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
                    result => result?,
                }
                fs.sync(parent, true)?;
            }
            // Untracked children keep their directory.
            change.open = None;
            change.record = None;
            change
        }
    } else {
        publish::restart::sync_parent(fs, parent)?;
        let mut change = Snapshot::read(writer, binding.id, node)?.change();
        change.record = None;
        change
    };
    state::commit(writer, binding.id, &binding.row, vec![change])?;
    #[cfg(feature = "testkit")]
    crate::folder::probe::at("RemoveClosed")?;
    Ok(())
}
