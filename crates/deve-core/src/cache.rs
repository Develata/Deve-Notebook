//! Byte-budgeted, current branch replicas. Historical cuts replay cold.

use crate::events::{CommitEvent, Interest, RunEdits, ViewChanges, ViewDelta, tree_changes};
use crate::read::{DocumentPage, Scope, document_page};
use crate::rope::Viewer;
use crate::version::{self, ViewTarget};
use deve_ledger::store::{
    CommitInfo, DeliveryPosition, ReadCut, Reader, Result, StoreError, TextView, TreeEntry,
    TreeView, ViewReplayWork,
};
use deve_model::{BranchId, DocId, Frontier, NodeId};
use std::collections::{BTreeMap, BTreeSet};

type Key = (ViewTarget, BranchId);
const MAIN_TREE: Key = (ViewTarget::Tree, BranchId::MAIN);

enum Replica {
    Text(Box<TextView>, Option<Viewer>),
    Tree(Box<TreeView>),
}

struct Entry {
    replica: Replica,
    heads: Frontier,
    position: DeliveryPosition,
    used: u128,
    charge: Option<u64>,
}

impl Entry {
    fn charge(&self) -> Option<u64> {
        match &self.replica {
            Replica::Tree(view) => view.charge(),
            Replica::Text(view, viewer) => view
                .charge()?
                .checked_add(viewer.as_ref().map_or(0, Viewer::charge)),
        }
    }

    fn set_interest(&mut self, interested: bool) {
        if let Replica::Text(view, viewer) = &mut self.replica {
            if interested && viewer.is_none() {
                *viewer = Some(Viewer::from_view(view));
            } else if !interested {
                *viewer = None;
            }
        }
    }
}

/// View-cache work counted independently of the ledger's judging cache.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ViewWork {
    /// Reads served from a replica with a matching proof.
    pub hits: u64,
    /// Cold replica materializations.
    pub loads: u64,
    /// Log rows visited when loading cold.
    pub scanned: u64,
    /// Log rows fed to cold replicas.
    pub fed: u64,
    /// Inclusive membership probes when loading cold.
    pub membership: u64,
    /// Entry updates that consumed an admission commit.
    pub updates: u64,
}

pub(crate) struct Views {
    budget: u64,
    bytes: u128,
    use_id: u128,
    by_use: BTreeSet<(u128, Key)>,
    entries: BTreeMap<Key, Entry>,
    main: Option<Entry>,
    applied: DeliveryPosition,
    tip: DeliveryPosition,
    work: ViewWork,
    pub(crate) interest: Interest,
}

impl Views {
    pub(crate) fn new(reader: &Reader, budget: u64) -> Result<Self> {
        let position = reader.live_tip(&[])?.position;
        let mut views = Self {
            budget,
            bytes: 0,
            use_id: 0,
            by_use: BTreeSet::new(),
            entries: BTreeMap::new(),
            main: None,
            applied: position,
            tip: position,
            work: ViewWork::default(),
            interest: Interest::default(),
        };
        reader.at_cut(|cut| {
            let heads = cut.heads(MAIN_TREE.0.target(), MAIN_TREE.1)?;
            views.main = Some(views.load(&cut, MAIN_TREE, &heads, heads.clone(), position)?);
            Ok(())
        })?;
        Ok(views)
    }

    pub(crate) fn take_work(&mut self) -> ViewWork {
        std::mem::take(&mut self.work)
    }

    pub(crate) fn subscribe(&mut self, branch: BranchId, scope: Scope) -> crate::Subscription {
        let subscription = self.interest.subscribe(branch, scope);
        let key = (scope.target(), branch);
        if let Some(mut entry) = self.remove(key) {
            entry.set_interest(true);
            self.insert(key, entry);
            self.trim();
        }
        subscription
    }

    pub(crate) fn clear(&mut self) {
        self.bytes = 0;
        self.by_use.clear();
        self.entries.clear();
        self.main = None;
    }

    pub(crate) fn rebuilt(&mut self, reader: &Reader) -> Result<()> {
        self.clear();
        self.tip = reader.live_tip(&[])?.position;
        self.applied = self.tip;
        Ok(())
    }

    fn load(
        &mut self,
        cut: &ReadCut<'_>,
        key: Key,
        frontier: &Frontier,
        heads: Frontier,
        position: DeliveryPosition,
    ) -> Result<Entry> {
        let (replica, work) = match key.0 {
            ViewTarget::Doc(doc) => {
                let (view, work) = cut
                    .text_view(doc, frontier, key.1)?
                    .ok_or(StoreError::StoreCorrupt("document view version"))?;
                (Replica::Text(Box::new(view), None), work)
            }
            ViewTarget::Tree => {
                let (view, work) = cut
                    .tree_view(frontier, key.1)?
                    .ok_or(StoreError::StoreCorrupt("tree view version"))?;
                (Replica::Tree(Box::new(view)), work)
            }
        };
        let ViewReplayWork {
            scanned,
            fed,
            membership,
        } = work;
        self.work.loads = self.work.loads.saturating_add(1);
        self.work.scanned = self.work.scanned.saturating_add(scanned);
        self.work.fed = self.work.fed.saturating_add(fed);
        self.work.membership = self.work.membership.saturating_add(membership);
        Ok(Entry {
            replica,
            heads,
            position,
            used: self.use_id,
            charge: None,
        })
    }

    fn get(&self, key: Key) -> Option<&Entry> {
        if key == MAIN_TREE {
            self.main.as_ref()
        } else {
            self.entries.get(&key)
        }
    }

    fn remove(&mut self, key: Key) -> Option<Entry> {
        if key == MAIN_TREE {
            return self.main.take();
        }
        let entry = self.entries.remove(&key)?;
        self.by_use.remove(&(entry.used, key));
        self.bytes -= u128::from(entry.charge.expect("resident entry charge"));
        Some(entry)
    }

    fn insert(&mut self, key: Key, mut entry: Entry) {
        if key == MAIN_TREE {
            self.main = Some(entry);
        } else if let Some(charge) = entry.charge().filter(|&charge| charge <= self.budget)
            && self.budget != 0
        {
            entry.charge = Some(charge);
            self.bytes += u128::from(charge);
            self.by_use.insert((entry.used, key));
            self.entries.insert(key, entry);
        }
    }

    fn trim(&mut self) {
        while self.bytes > u128::from(self.budget) {
            let &(_, key) = self.by_use.first().expect("charged view");
            self.remove(key);
        }
    }

    fn read<T>(
        &mut self,
        cut: &ReadCut<'_>,
        frontier: &Frontier,
        key: Key,
        extract: impl FnOnce(&Replica) -> T,
    ) -> Result<T> {
        let heads = cut.heads(key.0.target(), key.1)?;
        // A read cut comes from this engine's writer prefix. Its closure is
        // a subset of that prefix. Covering all current R heads therefore
        // proves equality on this target after the branch filter.
        let mut current = true;
        for &id in heads.iter() {
            if !version::contains(cut, frontier, id)? {
                current = false;
                break;
            }
        }
        if !current {
            let entry = self.load(cut, key, frontier, Frontier::root(), self.tip)?;
            return Ok(extract(&entry.replica));
        }

        self.use_id += 1;
        let mut entry = match self.remove(key) {
            Some(entry) if entry.position == self.tip && entry.heads == heads => {
                self.work.hits = self.work.hits.saturating_add(1);
                entry
            }
            _ => self.load(cut, key, frontier, heads, self.tip)?,
        };
        // A zero-budget entry remains transient even with a subscriber.
        entry.set_interest(self.budget != 0 && self.interest.has(key));
        let result = extract(&entry.replica);
        entry.used = self.use_id;
        self.insert(key, entry);
        self.trim();
        Ok(result)
    }

    pub(crate) fn document(
        &mut self,
        cut: &ReadCut<'_>,
        frontier: &Frontier,
        branch: BranchId,
        doc: DocId,
        start: usize,
        limit: usize,
    ) -> Result<(DocumentPage, Option<usize>)> {
        self.read(cut, frontier, (ViewTarget::Doc(doc), branch), |replica| {
            let Replica::Text(view, viewer) = replica else {
                unreachable!("text entry")
            };
            match viewer {
                Some(viewer) => viewer.page(start, limit),
                None => document_page(view, start, limit),
            }
        })
    }

    pub(crate) fn tree(
        &mut self,
        cut: &ReadCut<'_>,
        frontier: &Frontier,
        branch: BranchId,
    ) -> Result<BTreeMap<NodeId, TreeEntry>> {
        self.read(cut, frontier, (ViewTarget::Tree, branch), |replica| {
            let Replica::Tree(view) = replica else {
                unreachable!("tree entry")
            };
            view.nodes()
        })
    }

    pub(crate) fn update(&mut self, reader: &Reader, commit: &CommitInfo) -> Result<CommitEvent> {
        self.tip = commit.position();
        let previous = self.applied;
        self.applied = self.tip;
        self.interest.prune();
        if previous.generation != self.tip.generation
            || previous.number.checked_add(1) != Some(self.tip.number)
        {
            self.clear();
            return Ok(CommitEvent::reset(commit));
        }

        let watched = self.interest.keys();
        let keys: BTreeSet<_> = self
            .entries
            .keys()
            .copied()
            .chain(watched.iter().copied())
            .chain([MAIN_TREE])
            .collect();
        let admitted: BTreeSet<_> = commit
            .admissions
            .iter()
            .filter_map(|entry| Some((ViewTarget::from_target(entry.target)?, entry.branch)))
            .collect();
        let touched: BTreeSet<_> = keys
            .iter()
            .copied()
            .filter(|&key @ (target, _)| {
                admitted.contains(&key) || admitted.contains(&(target, BranchId::MAIN))
            })
            .collect();

        let missing: Vec<_> = keys
            .iter()
            .copied()
            .filter(|&key| {
                (touched.contains(&key) || key == MAIN_TREE)
                    && self.get(key).is_none_or(|entry| entry.position != previous)
            })
            .collect();
        let groups: Vec<_> = missing
            .iter()
            .flat_map(|&(target, branch)| {
                [(target.target(), branch), (target.target(), BranchId::MAIN)]
            })
            .collect();
        let Ok(prior) = reader.live_cut(previous, &groups)? else {
            self.clear();
            return Ok(CommitEvent::reset(commit));
        };
        let mut before = BTreeMap::new();
        let mut after = BTreeMap::new();
        reader.at_cut(|cut| {
            for (&key, groups) in missing.iter().zip(prior.heads.chunks_exact(2)) {
                let mut heads: Vec<_> = groups[0].iter().copied().collect();
                if key.1 != BranchId::MAIN {
                    for &main in groups[1].iter() {
                        let mut covered = false;
                        for &proposal in groups[0].iter() {
                            if cut.covers_r(proposal, main)? == Some(true) {
                                covered = true;
                                break;
                            }
                        }
                        if !covered {
                            heads.push(main);
                        }
                    }
                }
                let heads: Frontier = heads.into_iter().collect();
                before.insert(key, self.load(&cut, key, &heads, heads.clone(), previous)?);
            }
            for &(target, branch) in &touched {
                after.insert((target, branch), cut.heads(target.target(), branch)?);
            }
            Ok(())
        })?;

        let mut deltas = BTreeMap::new();
        for key in keys {
            let Some(mut entry) = self
                .remove(key)
                .filter(|entry| entry.position == previous)
                .or_else(|| before.remove(&key))
            else {
                continue;
            };
            let live = watched.contains(&key);
            if let Some(heads) = after.remove(&key) {
                let delta = match &mut entry.replica {
                    Replica::Text(view, viewer) => {
                        let mut sink = RunEdits::default();
                        if !reader.update_text(view, commit, &mut sink)? {
                            self.clear();
                            return Ok(CommitEvent::reset(commit));
                        }
                        let edits = sink.finish(view);
                        if let Some(viewer) = viewer.as_mut().filter(|_| live) {
                            viewer.apply(&edits);
                        }
                        ViewDelta::Text(edits)
                    }
                    Replica::Tree(view) => {
                        let old = view.nodes();
                        if !reader.update_tree(view, commit)? {
                            self.clear();
                            return Ok(CommitEvent::reset(commit));
                        }
                        ViewDelta::Tree(reader.at_cut(|cut| tree_changes(&cut, old, view.nodes()))?)
                    }
                };
                self.work.updates = self.work.updates.saturating_add(1);
                entry.heads = heads;
                deltas.insert(key, delta);
            }
            entry.position = self.tip;
            entry.set_interest(live && self.budget != 0);
            self.insert(key, entry);
        }
        self.trim();
        let views = reader.at_cut(|cut| {
            let keys: BTreeSet<_> = watched.into_iter().chain(deltas.keys().copied()).collect();
            keys.into_iter()
                .map(|key @ (target, branch)| {
                    let (scope, doc) = match target {
                        ViewTarget::Tree => (Scope::Tree, None),
                        ViewTarget::Doc(doc) => (Scope::Document(doc), Some(doc)),
                    };
                    Ok(ViewChanges {
                        branch,
                        scope,
                        version: version::branch_tip(&cut, branch, doc, false)?,
                        delta: deltas
                            .remove(&key)
                            .unwrap_or_else(|| ViewDelta::empty(target)),
                    })
                })
                .collect::<Result<Vec<_>>>()
        })?;
        Ok(CommitEvent::from_commit(commit, views))
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn cache_state(
        &self,
        branch: BranchId,
        scope: Scope,
    ) -> Option<(DeliveryPosition, Frontier, bool)> {
        let entry = self.get((scope.target(), branch))?;
        Some((
            entry.position,
            entry.heads.clone(),
            matches!(entry.replica, Replica::Text(_, Some(_))),
        ))
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn miss(&mut self, commit: &CommitInfo) {
        self.tip = commit.position();
    }
}
