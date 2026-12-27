//! Reestablish durability before pairing any path. A private name can
//! establish a transfer by itself. Otherwise the whole scan decides.
use super::*;
use publish::{
    OLD, private,
    restart::{settle, sync_parent},
    stat,
};

pub(super) fn begin<F: Files>(
    binding: &Bound<'_, F>,
    writer: &mut impl Writer,
    catalog: &mut Catalog,
    report: &mut Report,
    now: Option<u64>,
) -> Result<()> {
    let mut changed = false;
    for (&id, open) in &catalog.opens {
        if report.stopped(id) {
            continue;
        }
        match resume(binding, writer, catalog, id, open, now, report) {
            Ok(closed) => changed |= closed,
            Err(e) => report.fault(id, e)?,
        }
    }
    if changed {
        *catalog = Catalog::load(writer.reader(), binding.id)?;
    }
    Ok(())
}

fn resume<F: Files>(
    binding: &Bound<'_, F>,
    writer: &mut impl Writer,
    catalog: &Catalog,
    id: NodeId,
    open: &Publish,
    now: Option<u64>,
    report: &Report,
) -> Result<bool> {
    let fs = binding.fs;
    if let Publish::Write { to, .. } = open {
        settle(fs, &catalog.path(&to.at)?, open)?;
        return Ok(false);
    }
    let record = catalog.rows.get(&id).ok_or(CORRUPT)?;
    let original = catalog.path(&record.at)?;
    let parent = publish::public(&original)?;
    sync_parent(fs, parent)?;
    fs.sync(Path::new(OLD), true)?;
    match open {
        Publish::Rename { to, via } => {
            let dest = catalog.path(&to.at)?;
            sync_parent(fs, publish::public(&dest)?)?;
            if record.kind == NodeKind::Dir
                && via.is_none()
                && stat(fs, &original)?.is_some_and(|s| s.id == record.file)
                && stat(fs, &dest)?.is_some_and(|s| {
                    s.kind == crate::folder::files::Kind::Directory && s.id != record.file
                })
            {
                super::outgoing::occupied::split(
                    binding,
                    writer,
                    super::outgoing::transfers::Rename {
                        node: id,
                        from: original,
                        to: dest,
                        location: to.clone(),
                        via: None,
                    },
                    report,
                )?;
                return Ok(true);
            }
            if let Some(name) = via {
                let saved = private(OLD, *name);
                if stat(fs, &saved)?.is_some() {
                    // An interrupted cycle may still need the original
                    // slot. Put it back if it is free and replan the
                    // cycle together. If both are taken, finish with
                    // an exclusive changed name as on a live pass.
                    if stat(fs, &dest)?.is_some() && stat(fs, &original)?.is_none() {
                        match fs.rename(&saved, &original, Move::Exclusive) {
                            Ok(()) => {
                                fs.sync(Path::new(OLD), true)?;
                                fs.sync(parent, true)?;
                                return Ok(false);
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                            Err(e) => return Err(e.into()),
                        }
                    }
                    super::outgoing::transfers::Rename {
                        node: id,
                        from: original,
                        to: dest,
                        location: to.clone(),
                        via: Some(*name),
                    }
                    .finish(binding, writer)?;
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Publish::Remove(name) => {
            let old = private(OLD, *name);
            if let Some(file) = stat(fs, &old)? {
                if file.kind != crate::folder::files::Kind::File {
                    fs.rename(&old, &original, Move::Exclusive)?;
                    fs.sync(Path::new(OLD), true)?;
                    fs.sync(parent, true)?;
                    return Err(BLOCKED);
                }
                let snap = Snapshot::read(writer, binding.id, id)?;
                let change = removed(snap, *name, now)?;
                state::commit(writer, binding.id, &binding.row, vec![change])?;
                return Ok(true);
            }
            Ok(false)
        }
        Publish::RemoveDir => {
            if stat(fs, &original)?.is_none() {
                let mut change = Snapshot::read(writer, binding.id, id)?.change();
                change.open = None;
                change.record = None;
                state::commit(writer, binding.id, &binding.row, vec![change])?;
                return Ok(true);
            }
            Ok(false)
        }
        Publish::Write { .. } => unreachable!(),
    }
}

pub(super) fn old(node: NodeId, doc: &Document, now: Option<u64>) -> Old {
    Old {
        doc: node,
        history: doc.history.clone(),
        expected: doc.observed,
        also: None,
        since: now,
    }
}

pub(super) fn removed(snapshot: Snapshot, name: Token, now: Option<u64>) -> Result<Change> {
    let mut change = snapshot.change();
    let record = change.record.as_mut().ok_or(CORRUPT)?;
    let doc = record.doc.as_ref().ok_or(CORRUPT)?;
    change
        .displaced
        .push((name, old(change.before.node, doc, now)));
    // No public name survives the app deletion. A new file at the
    // same place is a new document even while an old descriptor lives.
    change.record = None;
    change.open = None;
    Ok(change)
}
