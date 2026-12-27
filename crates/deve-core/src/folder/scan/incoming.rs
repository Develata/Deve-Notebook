use super::*;
use crate::command::folder::Parent;
use names::spelling::proposals;

pub(super) struct Pass<'a, F: Files> {
    pub fs: &'a F,
    pub folder: &'a Folder,
    pub id: Token,
    pub reader: &'a store::Reader,
    pub tree: &'a Tree,
    pub catalog: &'a Catalog,
    pub recs: &'a [names::Record],
    pub pairs: &'a names::Pairs,
    pub walk: &'a Walk,
    pub now: Option<u64>,
    pub plan: Plan,
    pub report: &'a mut Report,
}

type Slots = BTreeMap<(NodeKind, u64, Option<Time>), NodeId>;

#[derive(Default)]
struct Proposals {
    names: BTreeMap<(String, NodeKind), NodeId>,
    slots: Option<Slots>,
}

#[derive(Default)]
pub(super) struct Homes(BTreeMap<NodeId, Proposals>);

impl Homes {
    // Use the volume's definition of "taken", including its spelling
    // of a composed character. This compares two lookups in this scan,
    // never an inode from a past scan on a volume without identity.
    pub fn get(
        &mut self,
        parent: NodeId,
        fs: &impl Files,
        walk: &Walk,
        i: usize,
    ) -> Option<NodeId> {
        use crate::folder::files::Kind as FileKind;
        let group = self.0.get_mut(&parent)?;
        let dir = walk.paths[i].parent()?;
        let slots = group.slots.get_or_insert_with(|| {
            let mut slots = Slots::new();
            for ((name, kind), &node) in &group.names {
                let Ok(stat) = fs.stat(&dir.join(name)) else {
                    continue;
                };
                if !matches!(
                    (*kind, stat.kind, stat.links),
                    (NodeKind::Doc, FileKind::File, 1) | (NodeKind::Dir, FileKind::Directory, _)
                ) {
                    continue;
                }
                let key = (*kind, stat.id.inode, stat.id.birth);
                slots
                    .entry(key)
                    .and_modify(|n| *n = (*n).min(node))
                    .or_insert(node);
            }
            slots
        });
        let entry = &walk.listing.entries[i];
        slots
            .get(&(entry.kind, entry.file.inode, entry.file.birth))
            .or_else(|| group.names.get(&(entry.name.clone(), entry.kind)))
            .copied()
    }
}

pub(super) fn mark(record: &Record, kind: Kind) -> Option<Mark> {
    let heads = record
        .doc
        .as_ref()?
        .history
        .visits
        .last()?
        .version
        .heads
        .clone();
    Some(Mark {
        kind,
        intent: None,
        heads,
        range: 0..0,
    })
}

pub(super) fn homes(tree: &Tree, catalog: &Catalog) -> Homes {
    let mut homes = Homes::default();
    for &id in &tree.live {
        if !catalog.rows.contains_key(&id) && !catalog.opens.contains_key(&id) {
            let node = &tree.nodes[&id];
            if let Some(name) = proposals(id, node.kind, &node.at.name, false).next() {
                homes
                    .0
                    .entry(node.at.parent)
                    .or_default()
                    .names
                    .entry((name, node.kind))
                    .or_insert(id);
            }
        }
    }
    homes
}

impl Report {
    fn confirm(&mut self, node: NodeId, file: Stat, now: Option<u64>) -> Option<Attributes> {
        let reusable = publish::reusable(file, now);
        if reusable.is_none() {
            self.checked.insert(node, publish::attributes(file));
        }
        reusable
    }
}

impl<F: Files> Pass<'_, F> {
    pub fn prepare(&mut self) -> Result<names::Scan> {
        let mut homes = homes(self.tree, self.catalog);
        // Keep directories that are needed by a moved document.
        // A bad rule defers new documents and their empty ancestors.
        let admit = self.report.ignore.is_none();
        let necessary = self.walk.necessary(self.pairs, admit);
        let mut owner = BTreeMap::new();
        for (i, entry) in self.walk.listing.entries.iter().enumerate() {
            if self.walk.changing.contains(&i) {
                // A first encounter may be at an unbound node's home.
                // Do not publish an alias before we can compare the file.
                let parent = match entry.parent {
                    None => Some(Parent::Existing(NodeId::ROOT)),
                    Some(index) => owner.get(&index).copied(),
                };
                if let Some(Parent::Existing(parent)) = parent
                    && let Some(id) = homes.get(parent, self.fs, self.walk, i)
                {
                    self.report.busy.insert(id, self.walk.stats[i]);
                }
                continue;
            }
            if self.pairs.owner[i]
                .is_some_and(|r| self.report.busy.contains_key(&self.recs[r].node))
            {
                continue;
            }
            if !necessary.contains(&i) {
                if let Some(code) = self.walk.unfit.get(&i) {
                    self.report
                        .blocked
                        .insert(self.walk.paths[i].clone(), *code);
                }
                continue;
            }
            let parent = match entry.parent {
                Some(index) => *owner.get(&index).ok_or(CORRUPT)?,
                None => Parent::Existing(NodeId::ROOT),
            };
            let mut matched = None;
            if let Some(r) = self.pairs.owner[i] {
                let record = &self.recs[r];
                let other = self.pairs.at[r].ok_or(CORRUPT)?.1;
                match self.found(record, parent, i, other) {
                    Ok(false) => {}
                    result => {
                        if let Err(e) = result {
                            self.report.fault(record.node, e)?;
                        }
                        matched = Some(Parent::Existing(record.node));
                    }
                }
            }
            let assigned = if let Some(matched) = matched {
                matched
            } else if let Some(code) = self.walk.unfit.get(&i) {
                self.report
                    .blocked
                    .insert(self.walk.paths[i].clone(), *code);
                continue;
            } else if !admit && entry.kind == NodeKind::Doc {
                // An interrupted first publish can pair by its staged
                // text and still have no record at this path.
                continue;
            } else {
                self.new_file(parent, i, &mut homes)?
            };
            if entry.kind == NodeKind::Dir {
                owner.insert(i, assigned);
            }
        }
        self.absences()
    }

    fn new_file(&mut self, parent: Parent, i: usize, homes: &mut Homes) -> Result<Parent> {
        let entry = &self.walk.listing.entries[i];
        if let Parent::Existing(dir) = parent
            && let Some(id) = homes.get(dir, self.fs, self.walk, i)
        {
            let at = Place {
                parent: dir,
                name: entry.name.clone(),
            };
            let mut record = commit::initial(entry.kind, at, entry.file, self.now);
            record.chosen_for = self.tree.place(id).cloned();
            if let Some(doc) = record.doc.as_mut() {
                let heads = self
                    .reader
                    .at_cut(|c| c.heads(Target::Doc(id), BranchId::MAIN))?;
                let current = intake::text(self.reader, id, &heads, BranchId::MAIN)?;
                let fingerprint = Fingerprint::of(current.as_bytes());
                if Some(fingerprint.hash) != entry.hash {
                    return Ok(self.plan.create(
                        parent,
                        entry.kind,
                        entry.name.clone(),
                        entry.file,
                    ));
                }
                let seen = self.walk.stats[i];
                if let Err(error) = publish::sync_observed(self.fs, &self.walk.paths[i], seen) {
                    // Keep its home reserved without claiming the match.
                    // A neighbouring file need not wait for this one.
                    if matches!(error, Error::Stale) {
                        self.report.busy.insert(id, seen);
                        self.report.revisit = true;
                    } else {
                        self.report.fault(id, error)?;
                    }
                    return Ok(Parent::Existing(id));
                }
                self.plan.guard(id, heads.clone());
                doc.history = state::history(
                    Version {
                        heads,
                        text: fingerprint,
                    },
                    false,
                );
                doc.observed = fingerprint;
                doc.read = self.report.confirm(id, seen, self.now);
            }
            self.plan.update(
                Change {
                    before: Snapshot {
                        node: id,
                        open: None,
                        record: None,
                    },
                    record: Some(record),
                    open: None,
                    displaced: vec![],
                },
                None,
                None,
            );
            return Ok(Parent::Existing(id));
        }
        Ok(self
            .plan
            .create(parent, entry.kind, entry.name.clone(), entry.file))
    }

    pub(super) fn change(&self, node: NodeId, path: Option<&Path>) -> Result<Change> {
        let snapshot = Snapshot::at(self.reader, self.id, node)?;
        if matches!(snapshot.open, Some(Publish::Write { .. })) {
            return publish::restart::end_open(self.fs, snapshot, path, self.now);
        }
        if snapshot.open.is_some()
            && let Some(path) = path
        {
            self.fs.sync(publish::public(path)?, true)?;
        }
        let mut change = snapshot.change();
        change.open = None;
        Ok(change)
    }

    fn found(
        &mut self,
        rec: &names::Record,
        parent: Parent,
        i: usize,
        other: bool,
    ) -> Result<bool> {
        let entry = &self.walk.listing.entries[i];
        let ledger = self.tree.place(rec.node);
        let actual = Place {
            parent: match parent {
                Parent::Existing(id) => id,
                Parent::Created(_) => NodeId::ROOT,
            },
            name: entry.name.clone(),
        };
        let mut decision = rec.found(&actual, ledger);
        if matches!(parent, Parent::Created(_)) {
            decision.move_node = rec.gone || ledger.is_some() && ledger == rec.chosen_for.as_ref();
            decision.chosen_for = decision.move_node.then(|| actual.clone());
            decision.conflict = !decision.move_node && ledger.is_some();
        }
        let unchanged = self.catalog.rows.get(&rec.node).is_some_and(|row| {
            row.at == actual
                && row.file == entry.file
                && !row.gone
                && row.missing.is_none()
                && row.present.is_some()
                && row.observed.map(|x| x.hash) == entry.hash
                && (row.kind == NodeKind::Dir
                    || row.pause.is_some()
                    || row.read == publish::reusable(self.walk.stats[i], self.now))
                && row.chosen == decision.chosen_for
                && self.folder.answer == Answer::None
        });
        if unchanged
            && !self.catalog.opens.contains_key(&rec.node)
            && !decision.move_node
            && !decision.conflict
        {
            if entry.kind == NodeKind::Doc {
                self.report.confirm(rec.node, self.walk.stats[i], self.now);
            }
            return Ok(true);
        }
        let mut change = self.change(rec.node, Some(&self.walk.paths[i]))?;
        let Some(record) = change.record.as_mut() else {
            // P was taken before a first publish that never reached it.
            self.plan.update(change, None, None);
            return Ok(false);
        };
        record.at = actual;
        record.chosen_for = decision.chosen_for;
        record.file = entry.file;
        record.present = record.present.or(self.now);
        record.missing = None;
        record.trashed = None;
        record.gone = false;
        if self.folder.answer != Answer::None {
            record.answer = self.folder.answer;
        }
        if let Some(doc) = record.doc.as_mut() {
            // Only the very bytes already in the record may take the short
            // path, even after a kill between naming and reading.
            if entry.hash != Some(doc.observed.hash) {
                doc.read = None;
            } else if doc.pause.is_none() && record.answer == Answer::None {
                doc.read = self.report.confirm(rec.node, self.walk.stats[i], self.now);
            }
        }
        let note = if other {
            mark(record, Kind::OtherFile)
        } else if decision.conflict {
            mark(record, Kind::Overlap)
        } else {
            None
        };
        let movement = decision.move_node.then(|| (parent, entry.name.clone()));
        let bind = (decision.move_node || matches!(parent, Parent::Created(_))).then_some(parent);
        self.plan.at(change, movement, bind, note);
        Ok(true)
    }

    fn absences(&mut self) -> Result<names::Scan> {
        let mut count = names::Scan {
            same_folder: true,
            cohort: 0,
            missing: 0,
            changes: 0,
            new: 0,
            first_miss: false,
            answered: self.folder.answer != Answer::None,
        };
        let by_path: BTreeMap<_, _> = self
            .walk
            .paths
            .iter()
            .enumerate()
            .map(|(i, p)| (p, i))
            .collect();
        let mut absent = Vec::new();
        let mut pending: BTreeSet<_> = self.tree.live.clone();
        for (r, record) in self.recs.iter().enumerate() {
            let id = record.node;
            let busy = self.report.busy.contains_key(&id);
            // Carry the decision, not an observation, across a restart.
            // In particular do not settle an open publish here.
            if busy && self.folder.answer != Answer::None {
                let mut change = Snapshot::at(self.reader, self.id, id)?.change();
                if let Some(row) = &mut change.record {
                    row.answer = self.folder.answer;
                    self.plan.update(change, None, None);
                }
            }
            let path = self.catalog.path(&record.at).ok();
            // A busy file is still present in the ten-minute cohort.
            let missing = !busy && self.pairs.at[r].is_none();
            if missing
                && let Some(p) = &path
                && self.walk.blocked(p)
            {
                self.report.problems.insert(id, Code::PathBlocked);
                continue;
            }
            if missing
                && let Some(path) = &path
                && let Some(&i) = by_path.get(path)
                && self.walk.listing.entries[i].kind != record.kind
            {
                self.report.problems.insert(id, Code::PathBlocked);
                continue;
            }
            if let Some(row) = self.catalog.rows.get(&id)
                && record.kind == NodeKind::Doc
                && (self.tree.live.contains(&id) || row.gone)
                && !self.catalog.opens.contains_key(&id)
            {
                let before = self.now.map(|n| n.saturating_sub(WINDOW));
                // New arrivals cannot dilute an older missing cohort.
                if row
                    .present
                    .is_some_and(|start| before.is_none_or(|at| start <= at))
                    && row.missing.zip(before).is_none_or(|(m, s)| m >= s)
                    && row.trashed.zip(before).is_none_or(|(t, s)| t >= s)
                {
                    count.cohort += 1;
                    count.missing += usize::from(missing);
                }
            }
            if missing {
                absent.push((path.as_ref().map_or(0, |p| p.components().count()), r));
            }
        }
        // Decide children before a directory can be trashed.
        absent.sort_unstable_by(|a, b| b.cmp(a));
        let children = self.tree.children();
        // Hidden nodes do not participate in projection. They still
        // keep a missing parent alive, as do ignored visible nodes.
        let hidden_parents: BTreeSet<_> = self
            .tree
            .hidden
            .iter()
            .map(|id| self.tree.nodes[id].at.parent)
            .collect();
        for (_, r) in absent {
            let node = self.recs[r].node;
            let empty = !hidden_parents.contains(&node)
                && children
                    .get(&node)
                    .is_none_or(|ids| ids.iter().all(|id| !pending.contains(id)));
            // The walk visits missing nodes bottom up. A pending or
            // newly created child needs every absent parent on its way
            // back to disk. Recompute this after each interrupted pass.
            let needed = children.get(&node).is_some_and(|ids| {
                ids.iter().any(|id| {
                    pending.contains(id)
                        && !self.report.stopped(*id)
                        && (self.report.fill.contains(id)
                            || self
                                .catalog
                                .rows
                                .get(id)
                                .is_none_or(|row| row.at.parent != node))
                })
            });
            match self.missing(node, empty, needed) {
                Ok(true) => {
                    pending.remove(&node);
                }
                Ok(false) => {}
                Err(e) => self.report.fault(node, e)?,
            }
        }
        count.first_miss = self.plan.first_miss;
        count.new = self.plan.creates;
        count.changes = self.plan.moves.len() - self.plan.creates;
        Ok(count)
    }
}
