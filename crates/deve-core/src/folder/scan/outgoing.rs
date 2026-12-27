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

fn invalid_spelling(error: &std::io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::ENAMETOOLONG | libc::EINVAL | libc::EILSEQ)
    )
}

// APFS can reject a name at create after stat reported ENOENT.
// HFS+ can accept it but return a different byte spelling. Ask this
// directory's volume about both before we put the name in an open row.
// O_EXCL protects earlier stages. Isolate this check so a kill never
// makes an unrelated empty file in new/ look like our probe.
fn spelling(fs: &impl Files, leaf: String) -> Result<Option<String>> {
    if leaf.is_ascii() {
        return Ok(Some(leaf));
    }
    let parent = Path::new(publish::NEW);
    let dir = parent.join(format!(
        "spell-{}",
        crate::folder::binding::hex(&fs.token()?)
    ));
    fs.mkdir(&dir, 0o700)?;
    fs.sync(&dir, true)?;
    fs.sync(parent, true)?;
    let probe = dir.join(&leaf);
    let observed = match fs.create(&probe, &[], 0o600, None) {
        Ok(file) => {
            let names = fs.list(&dir)?;
            let [name] = names.as_slice() else {
                return Err(Error::Stale);
            };
            if fs.stat(&dir.join(name))? != file {
                return Err(Error::Stale);
            }
            fs.remove(&probe, false)?;
            Some(name.to_str().ok_or(BLOCKED)?.to_owned())
        }
        Err(e) if invalid_spelling(&e) => None,
        Err(e) => return Err(e.into()),
    };
    fs.sync(&dir, true)?;
    fs.remove(&dir, true)?;
    fs.sync(parent, true)?;
    Ok(observed)
}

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

impl Report {
    // Without any readable rules, do not list, match, move or
    // create names. Only an active binding at its chosen place
    // can receive an edit. Stage will check its exact bytes.
    pub(super) fn unchanged(tree: &Tree, catalog: &Catalog) -> Vec<publish::Target> {
        catalog
            .rows
            .iter()
            .filter_map(|(&node, info)| {
                let chosen = tree.place(node)?;
                if info.kind != NodeKind::Doc
                    || info.gone
                    || info.present.is_none()
                    || info.missing.is_some()
                    || info.pause.is_some()
                    || info.answer != Answer::None
                    || info.chosen.as_ref() != Some(chosen)
                    || catalog.opens.contains_key(&node)
                {
                    return None;
                }
                let path = catalog.path(&info.at).ok()?;
                Some(publish::Target {
                    node,
                    path,
                    missing: false,
                    to: Destination {
                        at: info.at.clone(),
                        chosen_for: chosen.clone(),
                    },
                })
            })
            .collect()
    }

    // If the ledger refused the entire name transaction, only
    // a clean record at the same place can still receive an edit.
    pub(super) fn without_author(
        &mut self,
        code: Code,
        catalog: &Catalog,
        tree: &Tree,
        walk: &Walk,
        records: &[names::Record],
        pairs: &names::Pairs,
    ) {
        let mut targets = Vec::new();
        self.missing.clear();
        self.fill.clear();
        for (i, record) in records.iter().enumerate() {
            if record.kind != NodeKind::Doc || record.gone {
                continue;
            }
            let node = record.node;
            if let Some((index, _)) = pairs.at[i]
                && let Some(info) = catalog.rows.get(&node)
                && let Some(place) = tree.place(node)
                && info.chosen.as_ref() == Some(place)
                && !catalog.opens.contains_key(&node)
                && info.pause.is_none()
                && info.answer == Answer::None
                && info.missing.is_none()
                && info.file == walk.stats[index].id
                && record.hash.is_some()
                && record.hash == walk.listing.entries[index].hash
                && let Ok(path) = catalog.path(&record.at)
                && path == walk.paths[index]
            {
                // The name transaction could not commit the observed
                // attributes. The bytes at this exact path still matched.
                self.checked
                    .insert(node, publish::attributes(walk.stats[index]));
                targets.push(publish::Target {
                    node,
                    path,
                    missing: false,
                    to: Destination {
                        at: record.at.clone(),
                        chosen_for: place.clone(),
                    },
                });
            } else {
                self.problems.entry(node).or_insert(code);
            }
        }
        for (i, owner) in pairs.owner.iter().enumerate() {
            if owner.is_none() && walk.listing.entries[i].kind == NodeKind::Doc {
                self.blocked.entry(walk.paths[i].clone()).or_insert(code);
            }
        }
        self.restricted = Some(targets);
    }
}

impl<F: Files> Bound<'_, F> {
    pub fn project_names(
        &mut self,
        writer: &mut impl Writer,
        report: &mut Report,
        now: Option<u64>,
    ) -> Result<Vec<publish::Target>> {
        self.verify(writer)?;
        if let Some(unchanged) = report.restricted.take() {
            return Ok(unchanged);
        }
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
                || row.pause.is_some()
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

    // While all the sources are still in place, ask the volume which
    // proposed names identify the same entry. Once the first file has
    // been parked, a lookup alone would say its name is free. A change
    // of case keeps that slot. Otherwise the lowest ID has first claim.
    fn conflicts(&mut self, ids: impl Iterator<Item = NodeId>) -> Result<BTreeSet<NodeId>> {
        let mut claims = BTreeMap::new();
        let mut taken = BTreeSet::new();
        for id in ids {
            let Some(row) = self.catalog.rows.get(&id) else {
                continue;
            };
            if !self.moving.contains(&(row.file.inode, row.file.birth))
                || self.report.stopped(id)
                || self.catalog.opens.contains_key(&id)
            {
                continue;
            }
            let node = &self.tree.nodes[&id];
            let Some(name) = proposals(id, node.kind, &node.at.name, false).next() else {
                continue;
            };
            let at = Place {
                parent: node.at.parent,
                name,
            };
            let Ok(path) = self.catalog.path(&at) else {
                continue;
            };
            if self.rules.ignored(&path, node.kind == NodeKind::Dir) {
                continue;
            }
            let file = match stat(self.binding.fs, &path) {
                Ok(Some(found)) => found,
                Ok(None) => continue,
                Err(Error::Io(e)) if invalid_spelling(&e) => continue,
                Err(e) => {
                    self.fault(id, e)?;
                    continue;
                }
            };
            let key = (file.id.inode, file.id.birth);
            if !self.moving.contains(&key) || (node.kind == NodeKind::Doc && file.links != 1) {
                continue;
            }
            let rank = (row.file != file.id, id);
            let best = claims.entry(key).or_insert(rank);
            if *best != rank {
                taken.insert((*best).max(rank).1);
                *best = (*best).min(rank);
            }
        }
        Ok(taken)
    }

    fn place(&mut self) -> Result<Vec<publish::Target>> {
        let children = self.tree.children();
        let mut queue = vec![NodeId::ROOT];
        let mut texts = Vec::new();
        while !queue.is_empty() {
            let taken = self.conflicts(
                queue
                    .iter()
                    .flat_map(|p| children.get(p).into_iter().flatten().copied()),
            )?;
            let mut pending = Vec::new();
            let mut files = Vec::new();
            for parent in queue.drain(..) {
                let Some(nodes) = children.get(&parent) else {
                    continue;
                };
                for &id in nodes {
                    let kind = self.tree.nodes[&id].kind;
                    if kind == NodeKind::Dir {
                        pending.push(id);
                    }
                    // A parent's rename can change a held child's full path
                    // even before its next retry. A frozen file must also
                    // stay frozen if the rules become unreadable next.
                    let source = self
                        .catalog
                        .rows
                        .get(&id)
                        .map(|r| self.catalog.path(&r.at))
                        .transpose();
                    if let Ok(Some(path)) = &source
                        && self.rules.ignored(path, kind == NodeKind::Dir)
                    {
                        self.report.system.remove(&id);
                        self.report.problems.insert(id, Code::Ignored);
                        continue;
                    }
                    if self.report.stopped(id) || self.report.missing.contains(&id) {
                        continue;
                    }
                    if self.report.stopped(parent) || self.report.missing.contains(&parent) {
                        let reason = self
                            .report
                            .problems
                            .get(&parent)
                            .copied()
                            .unwrap_or(Code::PathBlocked);
                        self.report.problems.insert(id, reason);
                        continue;
                    }
                    if self.catalog.opens.contains_key(&id) {
                        continue;
                    }
                    match source.and_then(|path| self.choose(id, taken.contains(&id), path)) {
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
            for mut target in files {
                if self.report.stopped(target.node) {
                    continue;
                }
                // An exclusive rename can encounter a new occupant
                // after planning. Use the actual landing place.
                if !target.missing
                    && let Some(row) = self.catalog.rows.get(&target.node)
                    && row.at != target.to.at
                {
                    target.path = self.catalog.path(&row.at)?;
                    target.to.at = row.at.clone();
                }
                texts.push(target);
            }
            queue = pending;
        }
        Ok(texts)
    }

    fn choose(
        &mut self,
        id: NodeId,
        taken: bool,
        source: Option<PathBuf>,
    ) -> Result<Option<publish::Target>> {
        let fs = self.binding.fs;
        let node = &self.tree.nodes[&id];
        let current = self.catalog.rows.get(&id);
        if current.is_some_and(|r| r.kind != node.kind) {
            return Err(CORRUPT);
        }
        let missing = self.report.fill.contains(&id);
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
            let mut ascii_only = false;
            for name in [false, true]
                .into_iter()
                .flat_map(|ascii| proposals(id, node.kind, &node.at.name, ascii))
            {
                if (ascii_only && !name.is_ascii()) || !tried.insert(name.clone()) {
                    continue;
                }
                if taken && tried.len() == 1 {
                    continue;
                }
                let mut at = Place {
                    parent: node.at.parent,
                    name,
                };
                let mut path = self.catalog.path(&at)?;
                if self.rules.ignored(&path, node.kind == NodeKind::Dir) {
                    return Err(Error::Code(Code::Ignored));
                }
                let Some(written) = spelling(fs, at.name)? else {
                    ascii_only = true;
                    continue;
                };
                if path.file_name() != Some(written.as_ref()) {
                    path.set_file_name(&written);
                    if self.rules.ignored(&path, node.kind == NodeKind::Dir) {
                        return Err(Error::Code(Code::Ignored));
                    }
                }
                at.name = written;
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
                    Err(Error::Io(e)) if invalid_spelling(&e) => continue,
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
            // Do not park a later arrival over this file at its new name.
            let moved = current.ok_or(CORRUPT)?.file;
            self.moving.remove(&(moved.inode, moved.birth));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::{files::faults::Faults, tests::fixture};

    #[test]
    fn spelling_probes_survive_a_kill_without_claiming_unrelated_empty_files() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let (_dir, mut writer, _) = fixture();
        let mut fs = Faults::new();
        fs.cannot_ask = true;
        let active = Bound::attach(&fs, &mut writer, |_| {}).unwrap();
        let root = fs.location().unwrap().join(publish::NEW);
        let other = root.join("別.md");
        std::fs::write(&other, []).unwrap();
        let attempt = || spelling(&fs, "目.md".into()).unwrap();
        fs.calls.borrow_mut().clear();
        assert_eq!(attempt().as_deref(), Some("目.md"));
        let calls = fs.calls.borrow().clone();
        assert!(calls.iter().any(|(what, _)| *what == "create"));
        for (i, call) in calls.iter().enumerate() {
            fs.calls.borrow_mut().clear();
            fs.stop.set(Some(i + 1));
            assert!(catch_unwind(AssertUnwindSafe(attempt)).is_err(), "{call:?}");
            fs.stop.set(None);
            publish::restart::tidy(&active, &writer).unwrap();
            assert!(other.try_exists().unwrap(), "{call:?}");
            assert_eq!(
                fs.list(Path::new(publish::NEW)).unwrap(),
                ["別.md"],
                "{call:?}"
            );
        }
    }
}
