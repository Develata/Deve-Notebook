//! Project ledger placements after pairing the entire visible tree.
//! Each public rename is exclusive. A private hop breaks cycles and
//! handles a case-only change on a case-insensitive volume.
use super::*;
use crate::folder::{
    files::Kind as FileKind,
    names::spelling::{Rules, proposals},
};
use publish::{Inventory, stat};
use transfers::Rename;
pub(super) mod occupied;
pub(super) mod transfers;

struct Project<'a, 'fs, F: Files, W: Writer> {
    binding: &'a mut Bound<'fs, F>,
    writer: &'a mut W,
    report: &'a mut Report,
    tree: Tree,
    catalog: Catalog,
    rules: Rules,
    inventory: Inventory,
    claimed: BTreeSet<PathBuf>,
    moving: BTreeSet<(u64, Option<Time>)>,
    parked: Vec<Rename>,
    now: Option<u64>,
}

impl<F: Files> Bound<'_, F> {
    pub fn project_names(
        &mut self,
        writer: &mut impl Writer,
        report: &mut Report,
        now: Option<u64>,
    ) -> Result<Vec<publish::Target>> {
        self.verify(writer)?;
        if report.deferred {
            return Ok(vec![]);
        }
        let tree = Tree::load(writer.reader())?;
        let catalog = Catalog::load(writer.reader(), self.id)?;
        let rules = walk::rules(self.fs)?;
        let inventory = Inventory::load(self.fs, writer, self.id)?;
        let mut moving = BTreeSet::new();
        let mut claimed = BTreeSet::new();
        for (&id, info) in &catalog.rows {
            if info.gone || report.fill.contains(&id) {
                continue;
            }
            if tree
                .place(id)
                .is_some_and(|p| Some(p) != info.chosen.as_ref())
                && !report.stopped(id)
                && !report.missing.contains(&id)
            {
                moving.insert((info.file.inode, info.file.birth));
            } else if let Ok(path) = catalog.path(&info.at) {
                claimed.insert(path);
            }
        }
        let mut project = Project {
            binding: self,
            writer,
            report,
            tree,
            catalog,
            rules,
            inventory,
            claimed,
            moving,
            parked: vec![],
            now,
        };
        project.remove_dead()?;
        project.place()
    }
}

impl<F: Files, W: Writer> Project<'_, '_, F, W> {
    fn fault(&mut self, id: NodeId, e: Error) -> Result<()> {
        if matches!(e, Error::Code(Code::FolderHalted)) {
            binding::halt(
                self.writer,
                self.binding.id,
                &self.binding.row,
                Halt::Occupied,
            )?;
            self.binding.row.halt = Some(Halt::Occupied);
            return Err(e);
        }
        self.report.fault(id, e)
    }

    fn remove_dead(&mut self) -> Result<()> {
        let mut gone = Vec::new();
        let mut remaining = BTreeMap::<NodeId, usize>::new();
        for (&id, row) in &self.catalog.rows {
            if !row.gone {
                *remaining.entry(row.at.parent).or_default() += 1;
            }
            if self.tree.live.contains(&id)
                || self.tree.hidden.contains(&id)
                || self.report.stopped(id)
                || self.catalog.opens.contains_key(&id)
                || row.gone
                || row.paused
                || row.missing.is_some()
            {
                continue;
            }
            if let Ok(path) = self.catalog.path(&row.at) {
                gone.push((path.components().count(), id, path, row.kind));
            }
        }
        gone.sort_unstable_by(|a, b| b.cmp(a));
        for (_, id, path, kind) in gone {
            // A failed, ignored or paused child still needs its path,
            // even when it no longer belongs to the visible tree.
            if remaining.get(&id).is_some_and(|n| *n != 0) {
                continue;
            }
            let result = (|| {
                let name = if kind == NodeKind::Doc {
                    Some(self.inventory.draw(self.binding.fs)?)
                } else {
                    None
                };
                transfers::retire(self.binding, self.writer, id, &path, name, self.now)
            })();
            match result {
                Ok(()) => {
                    let Some(parent) = self.catalog.rows.remove(&id) else {
                        return Err(CORRUPT);
                    };
                    *remaining.get_mut(&parent.at.parent).ok_or(CORRUPT)? -= 1;
                    self.report.retired.insert(id);
                }
                Err(e) => self.fault(id, e)?,
            }
        }
        Ok(())
    }

    fn place(&mut self) -> Result<Vec<publish::Target>> {
        let children = self.tree.children();
        let mut queue = vec![NodeId::ROOT];
        let mut texts = Vec::new();
        while !queue.is_empty() {
            let mut pending = Vec::new();
            let mut files = Vec::new();
            for parent in queue.drain(..) {
                let Some(nodes) = children.get(&parent) else {
                    continue;
                };
                for &id in nodes {
                    if self.report.stopped(parent) || self.report.missing.contains(&parent) {
                        let reason = self
                            .report
                            .problems
                            .get(&parent)
                            .copied()
                            .unwrap_or(Code::PathBlocked);
                        self.report.problems.insert(id, reason);
                    }
                    let kind = self.tree.nodes[&id].kind;
                    if kind == NodeKind::Dir {
                        pending.push(id);
                    }
                    if self.report.stopped(id)
                        || self.report.missing.contains(&id)
                        || self.catalog.opens.contains_key(&id)
                    {
                        continue;
                    }
                    match self.choose(id) {
                        Ok(Some(target)) => files.push(target),
                        Ok(None) => {}
                        Err(e) => self.fault(id, e)?,
                    }
                }
            }
            for transfer in std::mem::take(&mut self.parked) {
                let id = transfer.node;
                match transfer.finish(self.binding, self.writer) {
                    Ok((id, info)) => {
                        self.catalog.rows.insert(id, info);
                    }
                    Err(e) => self.fault(id, e)?,
                }
            }
            texts.extend(
                files
                    .into_iter()
                    .filter(|target| !self.report.stopped(target.node)),
            );
            queue = pending;
        }
        Ok(texts)
    }

    fn choose(&mut self, id: NodeId) -> Result<Option<publish::Target>> {
        let fs = self.binding.fs;
        let node = &self.tree.nodes[&id];
        let current = self.catalog.rows.get(&id);
        if current.is_some_and(|r| r.kind != node.kind) {
            return Err(CORRUPT);
        }
        let missing = self.report.fill.contains(&id);
        let source = current.map(|r| self.catalog.path(&r.at)).transpose()?;
        let held = current.is_some_and(|r| r.chosen.as_ref() == Some(&node.at))
            && (!missing
                || match &source {
                    Some(path) => !self.claimed.contains(path) && stat(fs, path)?.is_none(),
                    None => false,
                });
        let mut selected = None;
        let mut via = false;
        let mut split = false;
        if held {
            let info = current.unwrap();
            let dest = source.clone().ok_or(BLOCKED)?;
            selected = Some((info.at.clone(), dest));
        } else {
            let mut tried = BTreeSet::new();
            for name in [false, true]
                .into_iter()
                .flat_map(|ascii| proposals(id, node.kind, &node.at.name, ascii))
            {
                if !tried.insert(name.clone()) {
                    continue;
                }
                let at = Place {
                    parent: node.at.parent,
                    name,
                };
                let path = self.catalog.path(&at)?;
                if self.rules.ignored(&path, node.kind == NodeKind::Dir) {
                    return Err(Error::Code(Code::Ignored));
                }
                if (missing || source.as_ref() != Some(&path)) && self.claimed.contains(&path) {
                    continue;
                }
                match stat(fs, &path) {
                    Ok(Some(_)) if missing => continue,
                    Ok(Some(_)) if source.as_ref() == Some(&path) => {}
                    Ok(Some(attr))
                        if current.is_some()
                            && self.moving.contains(&(attr.id.inode, attr.id.birth))
                            && (node.kind == NodeKind::Dir || attr.links == 1) =>
                    {
                        via = true;
                    }
                    Ok(Some(attr))
                        if node.kind == NodeKind::Dir && attr.kind != FileKind::Directory =>
                    {
                        return Err(BLOCKED);
                    }
                    Ok(Some(attr))
                        if node.kind == NodeKind::Dir
                            && current.is_some()
                            && attr.kind == FileKind::Directory =>
                    {
                        split = true;
                    }
                    Ok(Some(_)) => continue,
                    Err(Error::Io(e))
                        if matches!(
                            e.raw_os_error(),
                            Some(libc::ENAMETOOLONG | libc::EINVAL | libc::EILSEQ)
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e),
                    Ok(None) => {}
                }
                selected = Some((at, path));
                break;
            }
        }
        let (at, path) = selected.ok_or(BLOCKED)?;
        self.claimed.insert(path.clone());
        let to = Destination {
            at,
            chosen_for: node.at.clone(),
        };
        if let Some(from) = source
            && !missing
            && from != path
        {
            let hop = if via {
                Some(self.inventory.draw(fs)?)
            } else {
                None
            };
            let transfer = Rename {
                node: id,
                from,
                to: path.clone(),
                location: to.clone(),
                via: hop,
            };
            transfer.start(self.binding, self.writer)?;
            if split {
                occupied::split(self.binding, self.writer, transfer, self.report)?;
                self.catalog = Catalog::load(self.writer.reader(), self.binding.id)?;
            } else if via {
                self.parked.push(transfer);
            } else {
                let (_, info) = transfer.finish(self.binding, self.writer)?;
                self.catalog.rows.insert(id, info);
            }
        } else if node.kind == NodeKind::Dir {
            if !held || missing {
                let parent = publish::public(&path)?;
                let rights = fs.stat(parent)?.mode;
                binding::directory(fs, &path, rights)?;
                let found = fs.stat(&path)?;
                let mut change = Snapshot::read(self.writer, self.binding.id, id)?.change();
                let mut row = commit::initial(NodeKind::Dir, to.at, found.id, self.now);
                row.chosen_for = Some(to.chosen_for);
                let info = Info::from_record(row.clone());
                change.record = Some(row);
                state::commit(
                    self.writer,
                    self.binding.id,
                    &self.binding.row,
                    vec![change],
                )?;
                self.catalog.rows.insert(id, info);
            }
            return Ok(None);
        }
        Ok((node.kind == NodeKind::Doc).then_some(publish::Target {
            node: id,
            path,
            to,
            missing,
        }))
    }
}
