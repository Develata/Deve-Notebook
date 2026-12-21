//! Current and immutable branch replicas share one byte-budgeted LRU.

use crate::events::{CommitEvent, Interest, RunEdits, ViewChanges, ViewDelta, tree_changes};
use crate::read::{DocumentPage, Scope, document_page};
use crate::rope::Viewer;
use crate::version::{self, ViewTarget};
use deve_ledger::store::{
    CommitInfo, DeliveryPosition, ReadCut, Reader, Result, StoreError, TextView, TreeView,
    ViewReplayWork,
};
use deve_model::{BranchId, DocId, Frontier, NodeKind, OpId};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

type Key = (ViewTarget, BranchId);
const MAIN_TREE: Key = (ViewTarget::Tree, BranchId::MAIN);

// Keep live keys contiguous by target. Only the current MAIN tree is exempt.
// The two indexes share a single copy of each immutable version.
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
enum CacheKey {
    Live(Key),
    Fixed(Key, Arc<Frontier>),
}

use CacheKey::{Fixed, Live};

enum Replica {
    Text(Box<TextView>, Option<Viewer>),
    Tree(Box<TreeView>),
}

struct Entry {
    replica: Replica,
    heads: Frontier,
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

    fn set_interest(&mut self, interested: bool, budget: u64) -> bool {
        if let Replica::Text(view, viewer) = &mut self.replica {
            if interested && viewer.is_none() {
                *viewer = view
                    .charge()
                    .and_then(|base| budget.checked_sub(base))
                    .and_then(|available| Viewer::from_view(view, available));
                return viewer.is_some();
            } else if !interested {
                *viewer = None;
            }
        }
        true
    }
}

#[cfg(feature = "testkit")]
thread_local! {
    static HELD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Command views alive outside the cache on this thread.
#[cfg(feature = "testkit")]
pub(crate) fn held() -> usize {
    HELD.get()
}

/// Marks a view a command loaded, until the cache takes it or it is dropped.
struct Held(());

impl Held {
    fn new() -> Self {
        #[cfg(feature = "testkit")]
        HELD.set(HELD.get() + 1);
        Self(())
    }
}

#[cfg(feature = "testkit")]
impl Drop for Held {
    fn drop(&mut self) {
        HELD.set(HELD.get() - 1);
    }
}

struct Loaded<V> {
    key: Key,
    heads: Frontier,
    view: V,
    held: Held,
}

/// One current view a command loads at its cut, lent to the rest of the
/// command and offered to the cache once it has settled.
pub(crate) struct Slot<V>(OnceCell<Loaded<V>>);

impl<V> Default for Slot<V> {
    fn default() -> Self {
        Self(OnceCell::new())
    }
}

impl<V> Slot<V> {
    /// The view loaded for `key` at `heads`, loading it into an empty slot.
    /// None if the slot holds another view.
    fn get_or_load(
        &self,
        key: Key,
        heads: &Frontier,
        load: impl FnOnce() -> Result<V>,
    ) -> Result<Option<&V>> {
        if let Some(loaded) = self.0.get() {
            return Ok((loaded.key == key && loaded.heads == *heads).then_some(&loaded.view));
        }
        let view = load()?;
        let loaded = self.0.get_or_init(|| Loaded {
            key,
            heads: heads.clone(),
            view,
            held: Held::new(),
        });
        Ok(Some(&loaded.view))
    }
}

/// The current views one command loads: one tree and one document at most.
#[derive(Default)]
pub(crate) struct Loads {
    tree: Slot<TreeView>,
    text: Slot<TextView>,
}

/// The loaded views the cache will keep after the command settles. Its
/// size was decided before the trial: every other loaded view is gone.
pub(crate) struct Kept(Vec<(Key, Entry, Held)>);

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

/// One resident view. Only the live MAIN tree is exempt from the LRU budget.
#[cfg(feature = "testkit")]
#[derive(Debug, Eq, PartialEq)]
pub struct CacheCharge {
    /// View branch.
    pub branch: BranchId,
    /// Tree or document.
    pub scope: Scope,
    /// The immutable key for a fixed view, or None for a live view.
    pub fixed: Option<Frontier>,
    /// Estimated bytes, including the viewer and fixed key where present.
    /// Only the exempt MAIN tree may exceed the charge representation.
    pub bytes: Option<u64>,
}

/// Point-in-time accounting, independent of the judging replica cache.
#[cfg(feature = "testkit")]
#[derive(Debug, Eq, PartialEq)]
pub struct CacheCharges {
    /// Configured LRU limit in bytes.
    pub budget: u64,
    /// Actual LRU accounting, excluding the live MAIN tree.
    pub charged: u128,
    /// Including the live MAIN tree, unless its charge overflowed.
    pub resident: Option<u128>,
    /// All resident views, including fixed versions and the live MAIN tree.
    pub entries: Vec<CacheCharge>,
}

pub(crate) struct Views {
    budget: u64,
    bytes: u128,
    use_id: u128,
    by_use: BTreeSet<(u128, CacheKey)>,
    entries: BTreeMap<CacheKey, Entry>,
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
            views.main = Some(views.load(&cut, MAIN_TREE, &heads, heads.clone())?);
            Ok(())
        })?;
        Ok(views)
    }

    /// Whether the cache can keep the current view of `key` that a command
    /// loads. Without it the command loads a view of its own, as before.
    fn keeps(&self, key: Key) -> bool {
        self.applied == self.tip && (self.budget != 0 || key == MAIN_TREE)
    }

    /// The current tree at `heads`: the cache's, or one loaded into `loads`
    /// for the cache. None when the cache could not keep it.
    pub(crate) fn command_tree<'v>(
        &'v self,
        loads: &'v Loads,
        branch: BranchId,
        heads: &Frontier,
        load: impl FnOnce() -> Result<TreeView>,
    ) -> Result<Option<&'v TreeView>> {
        let key = (ViewTarget::Tree, branch);
        if let Some(view) = self.current_tree(branch, heads) {
            return Ok(Some(view));
        }
        if !self.keeps(key) {
            return Ok(None);
        }
        loads.tree.get_or_load(key, heads, load)
    }

    /// The current text of `doc` at `heads`, as [`Self::command_tree`].
    pub(crate) fn command_text<'v>(
        &'v self,
        loads: &'v Loads,
        doc: DocId,
        branch: BranchId,
        heads: &Frontier,
        load: impl FnOnce() -> Result<TextView>,
    ) -> Result<Option<&'v TextView>> {
        let key = (ViewTarget::Doc(doc), branch);
        if let Some(view) = self.current_text(doc, branch, heads) {
            return Ok(Some(view));
        }
        if !self.keeps(key) {
            return Ok(None);
        }
        loads.text.get_or_load(key, heads, load)
    }

    /// Decides, before the trial, which loaded views the cache will keep:
    /// those a read would keep. The others are dropped here.
    pub(crate) fn kept(&self, loads: Loads) -> Kept {
        let Loads { tree, text } = loads;
        let tree = tree.0.into_inner().map(|l| {
            let replica = Replica::Tree(Box::new(l.view));
            (l.key, l.heads, replica, l.held)
        });
        let text = text.0.into_inner().map(|l| {
            let replica = Replica::Text(Box::new(l.view), None);
            (l.key, l.heads, replica, l.held)
        });
        Kept(
            tree.into_iter()
                .chain(text)
                .filter_map(|(key, heads, replica, held)| {
                    let mut entry = Entry {
                        replica,
                        heads,
                        used: 0,
                        charge: None,
                    };
                    (entry.set_interest(self.interest.has(key), self.budget)
                        && (key == MAIN_TREE || self.charge(&Live(key), &entry).is_some()))
                    .then_some((key, entry, held))
                })
                .collect(),
        )
    }

    /// Stores the views a settled command kept, as a read stores a load.
    pub(crate) fn keep(&mut self, kept: Kept) {
        if self.applied != self.tip {
            return;
        }
        for (key, mut entry, _held) in kept.0 {
            self.use_id += 1;
            entry.used = self.use_id;
            self.remove(&Live(key));
            self.insert(Live(key), entry);
        }
        self.trim();
    }

    pub(crate) fn take_work(&mut self) -> ViewWork {
        std::mem::take(&mut self.work)
    }

    pub(crate) fn subscribe(&mut self, branch: BranchId, scope: Scope) -> crate::Subscription {
        let subscription = self.interest.subscribe(branch, scope);
        let key = (scope.target(), branch);
        if let Some(mut entry) = self.remove(&Live(key))
            && entry.set_interest(true, self.budget)
        {
            self.insert(Live(key), entry);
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
            used: self.use_id,
            charge: None,
        })
    }

    fn get(&self, key: Key) -> Option<&Entry> {
        if key == MAIN_TREE {
            self.main.as_ref()
        } else {
            self.entries.get(&Live(key))
        }
    }

    fn remove(&mut self, key: &CacheKey) -> Option<Entry> {
        if *key == Live(MAIN_TREE) {
            return self.main.take();
        }
        let entry = self.entries.remove(key)?;
        self.by_use.remove(&(entry.used, key.clone()));
        self.bytes -= u128::from(entry.charge.expect("resident entry charge"));
        Some(entry)
    }

    /// What `insert` charges for `entry` under `key`, if it keeps it.
    fn charge(&self, key: &CacheKey, entry: &Entry) -> Option<u64> {
        if self.budget == 0 {
            return None;
        }
        entry
            .charge()?
            .checked_add(match key {
                Live(_) => 0,
                Fixed(_, f) => (f.len() * size_of::<OpId>()) as u64,
            })
            .filter(|&charge| charge <= self.budget)
    }

    fn insert(&mut self, key: CacheKey, mut entry: Entry) {
        if key == Live(MAIN_TREE) {
            self.main = Some(entry);
        } else if let Some(charge) = self.charge(&key, &entry) {
            entry.charge = Some(charge);
            self.bytes += u128::from(charge);
            self.by_use.insert((entry.used, key.clone()));
            self.entries.insert(key, entry);
        }
    }

    fn trim(&mut self) {
        while self.bytes > u128::from(self.budget) {
            let (_, key) = self.by_use.first().expect("charged view").clone();
            self.remove(&key);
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
        if let ViewTarget::Doc(doc) = key.0
            && heads.is_empty()
            && !cut
                .header(OpId(doc.0))?
                .is_some_and(|h| h.creates == Some(NodeKind::Doc))
        {
            return Ok(extract(&self.load(cut, key, frontier, heads)?.replica));
        }

        self.use_id += 1;
        let cache_key = if current {
            Live(key)
        } else if self.budget == 0 {
            return Ok(extract(
                &self.load(cut, key, frontier, Frontier::root())?.replica,
            ));
        } else {
            Fixed(key, Arc::new(frontier.clone()))
        };
        // The fixed key itself proves the replica. Only live replicas
        // consume commits, and they all share the same applied prefix.
        let mut entry = match self.remove(&cache_key) {
            Some(entry) if !current || (self.applied == self.tip && entry.heads == heads) => {
                self.work.hits = self.work.hits.saturating_add(1);
                entry
            }
            _ => self.load(
                cut,
                key,
                frontier,
                if current { heads } else { Frontier::root() },
            )?,
        };
        if !entry.set_interest(current && self.interest.has(key), self.budget) {
            return Ok(extract(&entry.replica));
        }
        let result = extract(&entry.replica);
        entry.used = self.use_id;
        self.insert(cache_key, entry);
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

    /// Borrow only with both the live prefix and the writer's R heads proven.
    pub(crate) fn current_text(
        &self,
        doc: DocId,
        branch: BranchId,
        heads: &Frontier,
    ) -> Option<&TextView> {
        let entry = self.get((ViewTarget::Doc(doc), branch))?;
        let Replica::Text(text, _) = &entry.replica else {
            return None;
        };
        (self.applied == self.tip && entry.heads == *heads).then_some(text)
    }

    /// Borrow only with both the live prefix and the writer's R heads proven.
    pub(crate) fn current_tree(&self, branch: BranchId, heads: &Frontier) -> Option<&TreeView> {
        let entry = self.get((ViewTarget::Tree, branch))?;
        let Replica::Tree(tree) = &entry.replica else {
            return None;
        };
        (self.applied == self.tip && entry.heads == *heads).then_some(tree)
    }

    pub(crate) fn tree<T>(
        &mut self,
        cut: &ReadCut<'_>,
        frontier: &Frontier,
        branch: BranchId,
        extract: impl FnOnce(&TreeView) -> T,
    ) -> Result<T> {
        self.read(cut, frontier, (ViewTarget::Tree, branch), |replica| {
            let Replica::Tree(view) = replica else {
                unreachable!("tree entry")
            };
            extract(view)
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
        let admitted: BTreeSet<_> = commit
            .admissions
            .iter()
            .filter_map(|entry| Some((ViewTarget::from_target(entry.target)?, entry.branch)))
            .collect();
        let mut touched = BTreeSet::new();
        for key @ (target, branch) in admitted {
            if branch == BranchId::MAIN {
                let last = (target, BranchId([u8::MAX; 16]));
                for (cache_key, _) in self.entries.range(Live(key)..=Live(last)) {
                    if let Live(key) = cache_key {
                        touched.insert(*key);
                    }
                }
                touched.extend(watched.range(key..=last).copied());
                if key == MAIN_TREE {
                    touched.insert(key);
                }
            } else if watched.contains(&key) || self.get(key).is_some() {
                touched.insert(key);
            }
        }
        let mut missing: Vec<_> = touched
            .iter()
            .copied()
            .filter(|&key| self.get(key).is_none())
            .collect();
        if self.main.is_none() && !touched.contains(&MAIN_TREE) {
            missing.push(MAIN_TREE);
        }
        let groups: Vec<_> = missing
            .iter()
            .flat_map(|&(target, branch)| {
                [(target.target(), branch), (target.target(), BranchId::MAIN)]
            })
            .collect();
        let prior = if missing.is_empty() {
            Vec::new()
        } else {
            let Ok(prior) = reader.live_cut(previous, &groups)? else {
                self.clear();
                return Ok(CommitEvent::reset(commit));
            };
            prior.heads
        };
        let mut before = BTreeMap::new();
        let mut after = BTreeMap::new();
        reader.at_cut(|cut| {
            for (&key, groups) in missing.iter().zip(prior.chunks_exact(2)) {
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
                before.insert(key, self.load(&cut, key, &heads, heads.clone())?);
            }
            for &(target, branch) in &touched {
                after.insert((target, branch), cut.heads(target.target(), branch)?);
            }
            Ok(())
        })?;

        let mut deltas = BTreeMap::new();
        touched.extend(missing);
        for key in touched {
            let mut entry = self
                .remove(&Live(key))
                .or_else(|| before.remove(&key))
                .expect("resident or loaded view");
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
            if entry.set_interest(live, self.budget) {
                self.insert(Live(key), entry);
            }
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
    pub(crate) fn charges(&self) -> CacheCharges {
        let mut entries = Vec::with_capacity(self.entries.len() + usize::from(self.main.is_some()));
        let mut resident = Some(self.bytes);
        if let Some(main) = &self.main {
            let bytes = main.charge();
            resident = bytes.map(|n| self.bytes + u128::from(n));
            entries.push(CacheCharge {
                branch: BranchId::MAIN,
                scope: Scope::Tree,
                fixed: None,
                bytes,
            });
        }
        for (key, entry) in &self.entries {
            let (&(target, branch), fixed) = match key {
                Live(key) => (key, None),
                Fixed(key, frontier) => (key, Some(frontier.as_ref().clone())),
            };
            entries.push(CacheCharge {
                branch,
                scope: match target {
                    ViewTarget::Tree => Scope::Tree,
                    ViewTarget::Doc(doc) => Scope::Document(doc),
                },
                fixed,
                bytes: entry.charge,
            });
        }
        CacheCharges {
            budget: self.budget,
            charged: self.bytes,
            resident,
            entries,
        }
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn cache_state(
        &self,
        branch: BranchId,
        scope: Scope,
    ) -> Option<(DeliveryPosition, Frontier, bool)> {
        let entry = self.get((scope.target(), branch))?;
        Some((
            self.applied,
            entry.heads.clone(),
            matches!(entry.replica, Replica::Text(_, Some(_))),
        ))
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn miss(&mut self, commit: &CommitInfo) {
        self.tip = commit.position();
    }
}
