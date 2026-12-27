//! Compare only the rows on which a filesystem decision rests. In
//! particular a later edit on MAIN is a reason for another publish, not
//! for refusing to account for this one.
use super::{Error, Result, bridge::Writer, jobs};
use deve_ledger::store::{self, folder::*};
use deve_model::NodeId;
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub(super) struct Snapshot {
    pub node: NodeId,
    pub record: Option<Record>,
    pub open: Option<Publish>,
}

impl Snapshot {
    pub fn read(writer: &impl Writer, id: Token, node: NodeId) -> Result<Self> {
        Self::at(writer.reader(), id, node)
    }

    pub fn at(reader: &store::Reader, id: Token, node: NodeId) -> Result<Self> {
        Ok(reader.folder(|view| {
            Ok(Self {
                node,
                record: view.get((id, node))?,
                open: view.get((id, node))?,
            })
        })?)
    }

    pub fn current(&self, view: &View, id: Token) -> store::Result<bool> {
        let key = (id, self.node);
        Ok(self.record == view.get::<Record>(key)? && self.open == view.get::<Publish>(key)?)
    }

    pub fn change(self) -> Change {
        Change {
            record: self.record.clone(),
            open: self.open.clone(),
            before: self,
            displaced: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub(super) struct Change {
    pub before: Snapshot,
    pub record: Option<Record>,
    pub open: Option<Publish>,
    pub displaced: Vec<(Token, Old)>,
}

impl Change {
    pub fn apply(&self, id: Token, view: &View, writes: &mut Changes) -> store::Result<bool> {
        if !self.before.current(view, id)? {
            return Ok(false);
        }
        let key = (id, self.before.node);
        if self.record != self.before.record {
            match &self.record {
                Some(value) => writes.set(key, value)?,
                None => writes.remove::<Record>(key),
            }
        }
        if self.open != self.before.open {
            // Closing either a completed or an interrupted rename also
            // releases the reservation. A retarget keeps the same hop.
            if self.open.is_none()
                && let Some(Publish::Rename {
                    via: Some(name), ..
                }) = self.before.open
                && let Some(old) = view.get::<Old>((id, name))?
            {
                let source = self.before.record.as_ref().and_then(|r| r.doc.as_ref());
                if old.doc != self.before.node
                    || source.is_none_or(|d| {
                        d.observed != old.expected || d.history != old.history || old.also.is_some()
                    })
                {
                    return Err(store::StoreError::FolderCorrupt("inconsistent parked file"));
                }
                writes.remove::<Old>((id, name));
            }
            match &self.open {
                Some(value) => writes.set(key, value)?,
                None => writes.remove::<Publish>(key),
            }
        }
        for (name, old) in &self.displaced {
            if view.get::<Old>((id, *name))?.is_some() {
                return Ok(false);
            }
            writes.set((id, *name), old)?;
        }
        Ok(true)
    }
}

pub(super) fn commit(
    writer: &mut impl Writer,
    id: Token,
    folder: &Folder,
    changes: Vec<Change>,
) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let expected = folder.clone();
    jobs::local(writer, move |_, view, writes, _, _| {
        if view.get::<Folder>(id)?.as_ref() != Some(&expected) {
            return Ok(Write::Skip(Err(Error::Stale)));
        }
        let mut owners = BTreeSet::new();
        let mut names = BTreeSet::new();
        for change in changes {
            if !owners.insert(change.before.node)
                || change.displaced.iter().any(|(n, _)| !names.insert(*n))
                || !change.apply(id, view, writes)?
            {
                return Ok(Write::Skip(Err(Error::Stale)));
            }
        }
        Ok(Write::Rows(Ok(())))
    })
}

// Keep the oldest witness even when more than one window has slid past.
pub(super) fn visit(history: &mut History, version: Version, save: bool) {
    if let Some(last) = history.visits.last_mut()
        && last.version.text == version.text
    {
        // A record-only advance must not turn an external save into a publish.
        last.version = version;
        last.save |= save;
        return;
    }
    if history.visits.len() == 256 {
        let first = history.visits.remove(0);
        history.witness.get_or_insert(first);
    }
    history.visits.push(Visit { version, save });
}

pub(super) fn history(version: Version, save: bool) -> History {
    History {
        witness: None,
        visits: vec![Visit { version, save }],
    }
}
