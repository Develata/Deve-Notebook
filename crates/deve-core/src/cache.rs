//! Current and immutable branch replicas share one byte-budgeted LRU.

use crate::events::{
    Interest, Recorded, RecordedDelta, RunEdits, ViewChanges, ViewDelta, tree_changes,
};
use crate::read::{DocumentPage, ReadError, Scope, document_page};
use crate::rope::Viewer;
use crate::stream::{Cut, CutView};
use crate::version::{self, ViewTarget};
use deve_ledger::store::{
    Allowance, CommitInfo, DeliveryPosition, ReadCut, Reader, Result, Share, StoreError, TextView,
    TreeBefore, TreeView, ViewReplayWork, frontier_heap_bytes,
};
use deve_model::{BranchId, DocId, Frontier, NodeKind, OpId};
use std::borrow::Cow;
use std::cell::{Cell, OnceCell};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

type Key = (ViewTarget, BranchId);
const MAIN_TREE: Key = (ViewTarget::Tree, BranchId::MAIN);

/// What can be published once all recorded steps have succeeded.
#[derive(Default)]
pub(crate) struct Update {
    pub(crate) reset: bool,
    pub(crate) views: Vec<ViewChanges>,
    pub(crate) recorded: Vec<Recorded>,
}

/// The commits of a followed view, with no page of a stream of it in between,
/// at which its mark ends. Part 9 ran with it. D137 names no value for it.
const MARK_COMMITS: u16 = 256;

/// The marks held at most: one for each stream the shipped limits let be open
/// at once, 12 connections (D137) of 8 subscriptions. A stream with credit pages
/// after every commit, so at the cap the mark followed longest ago is a closed
/// stream's or one that waits for credit. Losing a mark costs a replay.
const MOST_MARKS: usize = 12 * 8;

// A stream usually owns the only copy. A listener gets an independent
// event, including the scopes that another listener or the cache kept hot.
fn for_step<T: Default + Clone>(value: &mut T, publish: bool) -> T {
    if publish {
        value.clone()
    } else {
        std::mem::take(value)
    }
}

/// What a followed view is held to.
struct Mark {
    /// The use that was its last page.
    followed: u128,
    /// The commits of its view since then.
    commits: u16,
}

// Keep live keys contiguous by target. Only the current MAIN tree is exempt.
// The two indexes share a single copy of each immutable version. `Cut` is what
// streams keep of a scope at a delivery position (`stream.rs`).
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
enum CacheKey {
    Live(Key),
    Fixed(Key, Arc<Frontier>),
    Cut(Key, u64),
}

use CacheKey::{Cut as At, Fixed, Live};

/// Borrow the page's frontier for ledger queries. Only historical cache
/// entries need to own it, and all entries from one page share one copy.
pub(crate) struct ViewVersion<'a> {
    frontier: &'a Frontier,
    fixed: OnceCell<Arc<Frontier>>,
}

impl<'a> ViewVersion<'a> {
    pub(crate) fn new(frontier: &'a Frontier) -> Self {
        Self {
            frontier,
            fixed: OnceCell::new(),
        }
    }
}

enum Replica {
    Text(Box<TextView>, Option<Viewer>),
    Tree(Box<TreeView>),
    Cut(Box<Cut>),
}

struct Entry {
    replica: Replica,
    heads: Frontier,
    used: u128,
    charge: Option<u64>,
}

/// A bound on one item's share of the nodes of a std B-tree of them: a node
/// holds up to eleven and, below the root, at least five; an internal node has
/// twelve edges beside them. A test holds it against the allocator.
const fn share(item: usize) -> u64 {
    let leaf = (16 + 11 * item).next_multiple_of(16);
    (leaf + 12 * size_of::<usize>()).div_ceil(5) as u64
}

/// What an entry's places in `entries` and `by_use` cost, whatever it holds.
const SLOT: u64 =
    share(size_of::<CacheKey>() + size_of::<Entry>()) + share(size_of::<(u128, CacheKey)>());

/// What a stream's view of a document costs in `texts` beside that.
const TEXT_SLOT: u64 = share(size_of::<(Key, u64)>());

impl Entry {
    /// What the entry holds, its places in the indexes included.
    fn charge(&self) -> Option<u64> {
        match &self.replica {
            Replica::Tree(view) => view.charge(),
            Replica::Cut(cut) => cut.charge(),
            Replica::Text(view, viewer) => view
                .charge()?
                .checked_add(viewer.as_ref().map_or(0, Viewer::charge)),
        }?
        .checked_add(self.beside())
    }

    /// What it costs beside its replica.
    fn beside(&self) -> u64 {
        SLOT + frontier_heap_bytes(&self.heads) as u64
    }

    fn set_interest(&mut self, interested: bool, budget: u64) -> bool {
        let beside = self.beside();
        if let Replica::Text(view, viewer) = &mut self.replica {
            if interested && viewer.is_none() {
                *viewer = view
                    .charge()
                    .and_then(|base| budget.checked_sub(base)?.checked_sub(beside))
                    .and_then(|available| Viewer::from_view(view, available));
                return viewer.is_some();
            } else if !interested {
                *viewer = None;
            }
        }
        true
    }
}

/// The text replica of a stream's entry.
fn text_of(entry: &Entry) -> Option<&TextView> {
    match &entry.replica {
        Replica::Cut(cut) => match &cut.view {
            Some(CutView::Text(view)) => Some(view),
            _ => None,
        },
        _ => None,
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

/// A view a command loaded and the cache will keep: decided when it loaded.
struct Slot {
    key: Key,
    entry: Entry,
    charge: u64,
    held: Held,
}

/// The current views one command loads for the cache: one tree and one
/// document at most, which fit the budget together.
#[derive(Default)]
pub(crate) struct Loads {
    tree: OnceCell<Slot>,
    text: OnceCell<Slot>,
    /// The resident text the command read in place.
    borrowed: Cell<Option<Key>>,
}

impl Loads {
    fn charged(&self) -> u64 {
        [&self.tree, &self.text]
            .into_iter()
            .filter_map(|slot| slot.get())
            .map(|slot| slot.charge)
            .sum()
    }

    /// The views to store once the command has settled.
    pub(crate) fn kept(self) -> Kept {
        Kept {
            loaded: [self.tree, self.text]
                .into_iter()
                .filter_map(OnceCell::into_inner)
                .map(|slot| (slot.key, slot.entry, slot.held))
                .collect(),
            borrowed: self.borrowed.get(),
        }
    }
}

/// What the cache does with a settled command's views.
pub(crate) struct Kept {
    /// The loaded views it will keep.
    loaded: Vec<(Key, Entry, Held)>,
    /// The resident text the command read, whose age it renews.
    borrowed: Option<Key>,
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
    /// Times a stream's heads were read from the delivery rows.
    pub scans: u64,
}

/// One resident view. Only the live MAIN tree is exempt from the LRU budget.
#[cfg(feature = "testkit")]
#[derive(Debug, Eq, PartialEq)]
pub struct CacheCharge {
    /// View branch.
    pub branch: BranchId,
    /// Tree or document.
    pub scope: Scope,
    /// The immutable key for a fixed view, or None otherwise.
    pub fixed: Option<Frontier>,
    /// The delivery position of a stream's entry, or None for a view.
    pub position: Option<u64>,
    /// Estimated bytes, including the viewer, the fixed key and the places in
    /// the indexes.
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
    use_id: u128,
    by_use: BTreeSet<(u128, CacheKey)>,
    entries: BTreeMap<CacheKey, Entry>,
    /// The entries at a delivery position that hold a text replica.
    texts: BTreeSet<(Key, u64)>,
    main: Option<Entry>,
    applied: DeliveryPosition,
    tip: DeliveryPosition,
    work: ViewWork,
    /// The views a stream follows, at most [`MOST_MARKS`]. A commit records the
    /// step of a followed view it updates.
    marks: BTreeMap<Key, Mark>,
    mark_commits: u16,
    pub(crate) interest: Interest,
    #[cfg(feature = "testkit")]
    visits: std::cell::Cell<u64>,
    #[cfg(feature = "testkit")]
    pub(crate) spoil_update: bool,
    // Last in drop order, after the maps whose storage this charges.
    share: Share,
}

impl Views {
    pub(crate) fn new(reader: &Reader, budget: u64) -> Result<Self> {
        let position = reader.live_tip(&[])?.position;
        let mut views = Self {
            share: Allowance::new(budget, || ()).share(),
            use_id: 0,
            by_use: BTreeSet::new(),
            entries: BTreeMap::new(),
            texts: BTreeSet::new(),
            main: None,
            applied: position,
            tip: position,
            work: ViewWork::default(),
            marks: BTreeMap::new(),
            mark_commits: MARK_COMMITS,
            interest: Interest::default(),
            #[cfg(feature = "testkit")]
            visits: std::cell::Cell::new(0),
            #[cfg(feature = "testkit")]
            spoil_update: false,
        };
        reader.at_cut(|cut| {
            let heads = cut.heads(MAIN_TREE.0.target(), MAIN_TREE.1)?;
            views.main = Some(views.load(&cut, MAIN_TREE, &heads, heads.clone())?);
            Ok(())
        })?;
        Ok(views)
    }

    /// What a slot holding `entry` charges, if the cache would keep it beside
    /// `others` bytes of views this command already keeps. It sets the
    /// entry's viewer as a read would.
    fn fits(&self, key: Key, entry: &mut Entry, others: u64) -> Option<u64> {
        if self.applied != self.tip
            || !entry.set_interest(self.interest.has(key), self.share.limit())
        {
            return None;
        }
        if key == MAIN_TREE {
            return Some(0);
        }
        self.charge(&Live(key), entry).filter(|&charge| {
            charge
                .checked_add(others)
                .is_some_and(|t| t <= self.share.limit())
        })
    }

    /// Puts a view just loaded at `heads` into an empty `slot` if the cache
    /// will keep it; otherwise hands it back, for the command to own.
    fn place<'v>(
        &self,
        loads: &Loads,
        slot: &'v OnceCell<Slot>,
        key: Key,
        heads: &Frontier,
        replica: Replica,
    ) -> std::result::Result<&'v Replica, Replica> {
        if slot.get().is_some() {
            return Err(replica);
        }
        let mut entry = Entry {
            replica,
            heads: heads.clone(),
            used: 0,
            charge: None,
        };
        match self.fits(key, &mut entry, loads.charged()) {
            Some(charge) => Ok(&slot
                .get_or_init(|| Slot {
                    key,
                    entry,
                    charge,
                    held: Held::new(),
                })
                .entry
                .replica),
            None => Err(entry.replica),
        }
    }

    /// The current tree of `branch` at its R `heads`: the cache's, this
    /// command's slot, or loaded now. A view loaded now stays in its slot
    /// only if the cache will keep it; otherwise the command owns it.
    pub(crate) fn command_tree<'v>(
        &'v self,
        loads: &'v Loads,
        branch: BranchId,
        heads: &Frontier,
        load: impl FnOnce() -> Result<TreeView>,
    ) -> Result<Cow<'v, TreeView>> {
        let key = (ViewTarget::Tree, branch);
        if let Some(view) = self.current_tree(branch, heads) {
            return Ok(Cow::Borrowed(view));
        }
        if let Some(slot) = loads.tree.get()
            && slot.key == key
            && slot.entry.heads == *heads
            && let Replica::Tree(view) = &slot.entry.replica
        {
            return Ok(Cow::Borrowed(view));
        }
        let replica = Replica::Tree(Box::new(load()?));
        Ok(match self.place(loads, &loads.tree, key, heads, replica) {
            Ok(Replica::Tree(view)) => Cow::Borrowed(view),
            Err(Replica::Tree(view)) => Cow::Owned(*view),
            _ => unreachable!("tree slot"),
        })
    }

    /// The current text of `doc`, as [`Self::command_tree`].
    pub(crate) fn command_text<'v>(
        &'v self,
        loads: &'v Loads,
        doc: DocId,
        branch: BranchId,
        heads: &Frontier,
        load: impl FnOnce() -> Result<TextView>,
    ) -> Result<Cow<'v, TextView>> {
        let key = (ViewTarget::Doc(doc), branch);
        if let Some(view) = self.current_text(doc, branch, heads) {
            loads.borrowed.set(Some(key));
            return Ok(Cow::Borrowed(view));
        }
        if let Some(slot) = loads.text.get()
            && slot.key == key
            && slot.entry.heads == *heads
            && let Replica::Text(view, _) = &slot.entry.replica
        {
            return Ok(Cow::Borrowed(view));
        }
        let replica = Replica::Text(Box::new(load()?), None);
        Ok(match self.place(loads, &loads.text, key, heads, replica) {
            Ok(Replica::Text(view, _)) => Cow::Borrowed(view),
            Err(Replica::Text(view, _)) => Cow::Owned(*view),
            _ => unreachable!("text slot"),
        })
    }

    /// Stores the views a settled command kept, as a read stores a load, and
    /// renews the age of the text it read in place: the commit that follows
    /// and the streams of the document need that view.
    pub(crate) fn keep(&mut self, kept: Kept) {
        if self.applied != self.tip {
            return;
        }
        if let Some(key) = kept.borrowed {
            self.renew(&Live(key));
        }
        for (key, mut entry, _held) in kept.loaded {
            self.use_id += 1;
            entry.used = self.use_id;
            self.remove(&Live(key));
            self.insert(Live(key), entry);
        }
    }

    /// A page of a stream of `key`: the commits after it record their steps,
    /// until the mark ends. A cache that keeps nothing marks nothing.
    pub(crate) fn follow(&mut self, key: Key) {
        if self.share.limit() == 0 {
            return;
        }
        if self.marks.len() >= MOST_MARKS && !self.marks.contains_key(&key) {
            let oldest = self.marks.iter().min_by_key(|(_, mark)| mark.followed);
            if let Some((&oldest, _)) = oldest {
                self.marks.remove(&oldest);
            }
        }
        self.use_id += 1;
        let followed = self.use_id;
        let mark = Mark {
            followed,
            commits: 0,
        };
        self.marks.insert(key, mark);
    }

    /// Counts a commit against the marks of what it admits to, resident or
    /// not, and ends those that are old. An admission to `MAIN` is one to
    /// every branch's view of the target.
    fn age_marks(&mut self, admitted: &BTreeSet<Key>) {
        let mut changed = BTreeSet::new();
        for &key @ (target, branch) in admitted {
            let last = if branch == BranchId::MAIN {
                (target, BranchId([u8::MAX; 16]))
            } else {
                key
            };
            changed.extend(self.marks.range(key..=last).map(|(&key, _)| key));
        }
        for key in changed {
            let mark = self.marks.get_mut(&key).expect("a mark");
            mark.commits = mark.commits.saturating_add(1);
            if mark.commits >= self.mark_commits {
                self.marks.remove(&key);
            }
        }
    }

    /// The live view of `key`, if it holds every op admitted up to `next`.
    fn live(&self, key: Key, next: DeliveryPosition) -> Option<&Entry> {
        let applied = self.applied;
        (applied.generation == next.generation && applied.number >= next.number)
            .then(|| self.get(key))
            .flatten()
    }

    /// Whether a stream need not hold a view of `key` to go on from `next`.
    pub(crate) fn live_holds(&self, key: Key, next: DeliveryPosition) -> bool {
        self.live(key, next).is_some()
    }

    /// The text of the live view of a document, as [`Self::live`].
    pub(crate) fn live_text(&self, key: Key, next: DeliveryPosition) -> Option<&TextView> {
        match &self.live(key, next)?.replica {
            Replica::Text(view, _) => Some(view),
            _ => None,
        }
    }

    /// Makes the live view of `key` the newest entry, if there is one.
    pub(crate) fn renew_live(&mut self, key: Key) {
        self.renew(&Live(key));
    }

    fn renew(&mut self, key: &CacheKey) {
        if let Some(entry) = self.entries.get_mut(key) {
            self.by_use.remove(&(entry.used, key.clone()));
            self.use_id += 1;
            entry.used = self.use_id;
            self.by_use.insert((entry.used, key.clone()));
        }
    }

    /// The position of the last commit the views are updated for.
    pub(crate) fn tip(&self) -> DeliveryPosition {
        self.tip
    }

    /// Takes the tip back to `position`, after a commit whose maintenance
    /// failed. The engine has stopped.
    pub(crate) fn restore_tip(&mut self, position: DeliveryPosition) {
        self.tip = position;
    }

    /// Takes what is kept of `key` at `position`.
    pub(crate) fn take_cut(&mut self, key: Key, position: DeliveryPosition) -> Option<Cut> {
        match self.remove(&At(key, position.number))?.replica {
            Replica::Cut(cut) if cut.position == position => Some(*cut),
            _ => None,
        }
    }

    /// Whether a stream's replica of the scope is kept at commit `number`.
    pub(crate) fn cut_holds_view(&self, key: Key, number: u64) -> bool {
        match self
            .entries
            .get(&At(key, number))
            .map(|entry| &entry.replica)
        {
            Some(Replica::Cut(cut)) => cut.view.is_some(),
            _ => false,
        }
    }

    /// The version of the step kept before `next`, if one is.
    pub(crate) fn step_version(&self, key: Key, next: DeliveryPosition) -> Option<&Frontier> {
        match &self
            .entries
            .get(&At(key, next.number.checked_sub(1)?))?
            .replica
        {
            Replica::Cut(cut) => cut.version_at(next),
            _ => None,
        }
    }

    /// Takes the replica of the entry at `position`, which stays with what
    /// else it has, and is charged for that alone. It does not trim.
    fn take_replica(&mut self, key: Key, position: DeliveryPosition) -> Option<CutView> {
        let cache_key = At(key, position.number);
        let mut entry = self.remove(&cache_key)?;
        let replica = match &mut entry.replica {
            Replica::Cut(cut) if cut.position == position => cut.view.take(),
            _ => None,
        };
        self.insert(cache_key, entry);
        replica
    }

    /// Keeps `cut`, with what is already kept of its position, if it fits.
    pub(crate) fn put_cut(&mut self, key: Key, mut cut: Cut) {
        if let Some(held) = self.take_cut(key, cut.position) {
            cut.fill(held);
        }
        self.use_id += 1;
        let cache_key = At(key, cut.position.number);
        let entry = Entry {
            replica: Replica::Cut(Box::new(cut)),
            heads: Frontier::root(),
            used: self.use_id,
            charge: None,
        };
        self.insert(cache_key, entry);
    }

    /// A stream's view of a document at commit `number` or later: it holds
    /// every op admitted up to there.
    pub(crate) fn stream_text(&self, key: Key, number: u64) -> Option<&TextView> {
        let mut held = self.texts.range((key, number)..=(key, u64::MAX));
        let found = held.next().and_then(|&(key, number)| {
            #[cfg(feature = "testkit")]
            self.visits.set(self.visits.get() + 1);
            text_of(self.entries.get(&At(key, number))?)
        });
        #[cfg(feature = "testkit")]
        {
            let mut all = self.entries.range(At(key, number)..=At(key, u64::MAX));
            let walked = all.find_map(|(_, entry)| text_of(entry));
            let same = |a: &TextView, b: &TextView| std::ptr::eq(a, b);
            assert_eq!(found.is_some(), walked.is_some(), "the index of text cuts");
            assert!(found.zip(walked).is_none_or(|(a, b)| same(a, b)));
        }
        found
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn take_visits(&self) -> u64 {
        self.visits.replace(0)
    }

    /// A stream's view of `key` at `heads`, counted as a load.
    pub(crate) fn load_cut(
        &mut self,
        cut: &ReadCut<'_>,
        key: Key,
        heads: &Frontier,
    ) -> Result<CutView> {
        Ok(
            match self.load(cut, key, heads, Frontier::root())?.replica {
                Replica::Text(view, _) => CutView::Text(view),
                Replica::Tree(view) => CutView::Tree(view),
                Replica::Cut(_) => unreachable!("loaded views are replicas"),
            },
        )
    }

    /// Views read from the log since the counters were last taken.
    pub(crate) fn loads(&self) -> u64 {
        self.work.loads
    }

    /// A stream's heads were read from the delivery rows.
    pub(crate) fn count_scan(&mut self) {
        self.work.scans = self.work.scans.saturating_add(1);
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn evict_cuts(&mut self) {
        let streams: Vec<_> = self
            .entries
            .keys()
            .filter(|key| matches!(key, At(..)))
            .cloned()
            .collect();
        for key in streams {
            self.remove(&key);
        }
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn evict_live(&mut self) {
        let live: Vec<_> = self
            .entries
            .keys()
            .filter(|key| matches!(key, Live(_)))
            .cloned()
            .collect();
        for key in live {
            self.remove(&key);
        }
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn marks(&self) -> usize {
        self.marks.len()
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn set_mark_commits(&mut self, commits: u16) {
        self.mark_commits = commits;
    }

    pub(crate) fn take_work(&mut self) -> ViewWork {
        std::mem::take(&mut self.work)
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn subscribe(&mut self, branch: BranchId, scope: Scope) -> crate::Subscription {
        let subscription = self.interest.subscribe(branch, scope);
        let key = (scope.target(), branch);
        if let Some(mut entry) = self.remove(&Live(key))
            && entry.set_interest(true, self.share.limit())
        {
            self.insert(Live(key), entry);
        }
        subscription
    }

    pub(crate) fn share(&mut self, share: Share) {
        self.trim(0);
        self.share = share;
    }

    pub(crate) fn clear(&mut self) {
        self.by_use.clear();
        self.entries.clear();
        self.texts.clear();
        self.share.give_back(self.share.held());
        self.main = None;
        self.marks.clear();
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
        let entry = self.unlink(key)?;
        // Ownership moved to this job. The next insertion must charge afresh.
        self.share
            .give_back(entry.charge.expect("resident entry charge"));
        Some(entry)
    }

    fn unlink(&mut self, key: &CacheKey) -> Option<Entry> {
        let entry = self.entries.remove(key)?;
        self.by_use.remove(&(entry.used, key.clone()));
        if let At(key, number) = key {
            self.texts.remove(&(*key, *number));
        }
        Some(entry)
    }

    /// What `insert` charges for `entry` under `key`, if it keeps it.
    fn charge(&self, key: &CacheKey, entry: &Entry) -> Option<u64> {
        if self.share.limit() == 0 {
            return None;
        }
        entry
            .charge()?
            .checked_add(match key {
                Live(_) => 0,
                At(..) if text_of(entry).is_some() => TEXT_SLOT,
                At(..) => 0,
                Fixed(_, f) => Self::fixed_charge(f),
            })
            .filter(|&charge| charge <= self.share.limit())
    }

    /// The key of a fixed view, which the two indexes share.
    fn fixed_charge(heads: &Frontier) -> u64 {
        let shared = 2 * size_of::<usize>() + size_of::<Frontier>() + frontier_heap_bytes(heads);
        shared as u64
    }

    fn insert(&mut self, key: CacheKey, mut entry: Entry) {
        if key == Live(MAIN_TREE) {
            self.main = Some(entry);
        } else if let Some(charge) = self.charge(&key, &entry) {
            entry.charge = Some(charge);
            while !self.share.take(charge) {
                let Some((age, oldest)) = self.by_use.first() else {
                    self.share.request_trim();
                    return;
                };
                // Updating a view preserves its age. It can be the victim.
                if (*age, oldest) > (entry.used, &key) {
                    return;
                }
                self.evict();
            }
            self.by_use.insert((entry.used, key.clone()));
            if let At(key, number) = &key
                && text_of(&entry).is_some()
            {
                self.texts.insert((*key, *number));
            }
            self.entries.insert(key, entry);
        }
    }

    fn evict(&mut self) {
        let (_, key) = self.by_use.first().expect("charged view").clone();
        let entry = self.unlink(&key).expect("resident view");
        self.share
            .discard(entry.charge.expect("resident entry charge"), (key, entry));
    }

    pub(crate) fn trim(&mut self, limit: u64) {
        while self.share.held() > limit {
            self.evict();
        }
    }

    fn read<T>(
        &mut self,
        cut: &ReadCut<'_>,
        version: &ViewVersion<'_>,
        key: Key,
        extract: impl FnOnce(&Replica) -> T,
    ) -> Result<T> {
        let frontier = version.frontier;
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
        } else if self.share.limit() == 0 {
            return Ok(extract(
                &self.load(cut, key, frontier, Frontier::root())?.replica,
            ));
        } else {
            let shared = version.fixed.get_or_init(|| Arc::new(frontier.clone()));
            Fixed(key, Arc::clone(shared))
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
        if !entry.set_interest(current && self.interest.has(key), self.share.limit()) {
            return Ok(extract(&entry.replica));
        }
        let result = extract(&entry.replica);
        entry.used = self.use_id;
        self.insert(cache_key, entry);
        Ok(result)
    }

    pub(crate) fn document(
        &mut self,
        cut: &ReadCut<'_>,
        version: &ViewVersion<'_>,
        branch: BranchId,
        doc: DocId,
        start: usize,
        limit: usize,
    ) -> std::result::Result<(DocumentPage, Option<usize>), ReadError> {
        self.read(cut, version, (ViewTarget::Doc(doc), branch), |replica| {
            let Replica::Text(view, viewer) = replica else {
                unreachable!("text entry")
            };
            match viewer {
                Some(viewer) => viewer.page(start, limit),
                None => document_page(view, start, limit),
            }
        })?
        .ok_or(ReadError::PageCursorInvalid)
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
        version: &ViewVersion<'_>,
        branch: BranchId,
        extract: impl FnOnce(&TreeView) -> T,
    ) -> Result<T> {
        self.read(cut, version, (ViewTarget::Tree, branch), |replica| {
            let Replica::Tree(view) = replica else {
                unreachable!("tree entry")
            };
            extract(view)
        })
    }

    /// Apply `commit` to the resident views. Only listeners need a full
    /// event. A stream gets its recorded step. The caller can stage the
    /// net MAIN tree IDs here but must publish nothing until all steps succeed.
    pub(crate) fn update(
        &mut self,
        reader: &Reader,
        commit: &CommitInfo,
        mut main_tree: impl FnMut(&TreeBefore),
    ) -> Result<Update> {
        let reset = || Update {
            reset: true,
            ..Update::default()
        };
        self.tip = commit.position();
        let previous = self.applied;
        self.applied = self.tip;
        self.interest.prune();
        if previous.generation != self.tip.generation
            || previous.number.checked_add(1) != Some(self.tip.number)
        {
            self.clear();
            return Ok(reset());
        }

        let watched = self.interest.keys();
        let publish = !watched.is_empty();
        let admitted: BTreeSet<_> = commit
            .admissions
            .iter()
            .filter_map(|entry| Some((ViewTarget::from_target(entry.target)?, entry.branch)))
            .collect();
        self.age_marks(&admitted);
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
        let prior = if missing.is_empty() {
            None
        } else {
            let groups: Vec<_> = missing
                .iter()
                .map(|&(target, branch)| (target.target(), branch))
                .collect();
            let Ok(prior) = reader.delivery_heads(previous, &groups)? else {
                self.clear();
                return Ok(reset());
            };
            Some(prior)
        };
        let mut before = BTreeMap::new();
        let mut after = BTreeMap::new();
        reader.at_cut(|cut| {
            if let Some(prior) = prior {
                for (&key, heads) in missing.iter().zip(prior.heads()) {
                    before.insert(key, self.load(&cut, key, heads, heads.clone())?);
                }
            }
            for &(target, branch) in &touched {
                after.insert((target, branch), cut.heads(target.target(), branch)?);
            }
            Ok(())
        })?;

        let mut deltas = BTreeMap::new();
        let mut followed = BTreeMap::new();
        // Replicas of streams whose followed view is updated and kept.
        let mut aside = Vec::new();
        touched.extend(missing);
        for key in touched {
            let mut entry = self
                .remove(&Live(key))
                .or_else(|| before.remove(&key))
                .expect("resident or loaded view");
            let live = watched.contains(&key);
            if let Some(heads) = after.remove(&key) {
                let marked = self.marks.contains_key(&key);
                let delta = match &mut entry.replica {
                    Replica::Text(view, viewer) => {
                        let initial_len = view.visible_len();
                        let mut sink = RunEdits::default();
                        if !reader.update_text(view, commit, &mut sink)? {
                            self.clear();
                            return Ok(reset());
                        }
                        #[cfg(feature = "testkit")]
                        if std::mem::take(&mut self.spoil_update) {
                            // Preserve the final length and valid positions.
                            // Only resolving the missing source can catch it.
                            deve_ledger::store::ChangeSink::insert(
                                &mut sink,
                                0,
                                OpId([0xff; 32]),
                                0,
                                1,
                            );
                            deve_ledger::store::ChangeSink::delete(&mut sink, 0, 1);
                        }
                        // Each listener gets all touched scopes, even ones
                        // it does not itself keep hot. A stream uses runs.
                        let edits = sink.finish(view, initial_len, publish)?;
                        if live {
                            *viewer = viewer.take().and_then(|v| v.updated(&edits));
                        }
                        if marked {
                            let runs = RecordedDelta::Text(sink.into_runs());
                            followed.insert(key, (heads.clone(), runs));
                        }
                        ViewDelta::Text(edits)
                    }
                    Replica::Tree(view) => {
                        let Some(old) = reader.update_tree_reporting(view, commit)? else {
                            self.clear();
                            return Ok(reset());
                        };
                        if key == MAIN_TREE {
                            main_tree(&old);
                        }
                        let mut list = reader
                            .at_cut(|cut| tree_changes(&cut, old, view, publish || marked))?;
                        if marked {
                            let step = RecordedDelta::Tree(for_step(&mut list, publish));
                            followed.insert(key, (heads.clone(), step));
                        }
                        ViewDelta::Tree(list)
                    }
                    Replica::Cut(_) => unreachable!("only replicas are live"),
                };
                self.work.updates = self.work.updates.saturating_add(1);
                entry.heads = heads;
                deltas.insert(key, delta);
            }
            if entry.set_interest(live, self.share.limit()) {
                // Keep the updated value job-local until every input has
                // been read. Reserving early could evict a later input.
                before.insert(key, entry);
            }
        }
        // A followed view replaces the stream's copy. Move that copy
        // aside before reserving for the (usually older) live view.
        for &key in followed.keys() {
            if let Some(entry) = before.get(&key)
                && self.charge(&Live(key), entry).is_some()
                && let Some(replica) = self.take_replica(key, previous)
            {
                aside.push((key, replica));
            }
        }
        for (key, entry) in before {
            self.insert(Live(key), entry);
        }
        // Where the view left all the same, the replica is what the stream has.
        for (key, replica) in aside {
            if self.get(key).is_none() {
                let mut cut = Cut::new(previous);
                cut.view = Some(replica);
                self.put_cut(key, cut);
            }
        }
        let mut recorded = Vec::with_capacity(followed.len());
        let next = self.tip;
        let views = reader.at_cut(|cut| {
            for key in watched {
                deltas.entry(key).or_insert_with(|| ViewDelta::empty(key.0));
            }
            let mut views = Vec::with_capacity(if publish { deltas.len() } else { 0 });
            // Every updated or watched scope still checks its version, in
            // key order, even when neither output needs the answer.
            for (key @ (target, branch), delta) in deltas {
                let (scope, doc) = match target {
                    ViewTarget::Tree => (Scope::Tree, None),
                    ViewTarget::Doc(doc) => (Scope::Document(doc), Some(doc)),
                };
                let mut version = version::branch_tip(&cut, branch, doc, false)?;
                if let Some((heads, delta)) = followed.remove(&key) {
                    recorded.push(Recorded {
                        at: previous,
                        next,
                        branch,
                        scope,
                        version: for_step(&mut version, publish),
                        heads,
                        delta,
                    });
                }
                if publish {
                    views.push(ViewChanges {
                        branch,
                        scope,
                        version,
                        delta,
                    });
                }
            }
            Ok(views)
        })?;
        Ok(Update {
            reset: false,
            views,
            recorded,
        })
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn charges(&self) -> CacheCharges {
        let mut entries = Vec::with_capacity(self.entries.len() + usize::from(self.main.is_some()));
        let mut resident = Some(u128::from(self.share.held()));
        if let Some(main) = &self.main {
            let bytes = main.charge();
            resident = bytes.map(|n| u128::from(self.share.held()) + u128::from(n));
            entries.push(CacheCharge {
                branch: BranchId::MAIN,
                scope: Scope::Tree,
                fixed: None,
                position: None,
                bytes,
            });
        }
        for (key, entry) in &self.entries {
            let (&(target, branch), fixed, position) = match key {
                Live(key) => (key, None, None),
                Fixed(key, frontier) => (key, Some(frontier.as_ref().clone()), None),
                At(key, number) => (key, None, Some(*number)),
            };
            entries.push(CacheCharge {
                branch,
                scope: match target {
                    ViewTarget::Tree => Scope::Tree,
                    ViewTarget::Doc(doc) => Scope::Document(doc),
                },
                fixed,
                position,
                bytes: entry.charge,
            });
        }
        CacheCharges {
            budget: self.share.limit(),
            charged: u128::from(self.share.held()),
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

#[cfg(all(test, feature = "testkit"))]
mod tests {
    use super::*;
    use crate::{
        allocations,
        support::{World, key, repo},
    };
    use deve_ledger::{Descriptor, encode_frame, store::Store};
    use deve_model::NodeId;

    /// The replica of a few characters, as a store gives it.
    fn text_view() -> TextView {
        let dir = tempfile::tempdir().unwrap();
        let w = World::build();
        let descriptor = Descriptor {
            root_key: key("R"),
            nonce: [0; 16],
        };
        let clock = || Some(0);
        let mut store = Store::create(
            dir.path(),
            &descriptor,
            repo("R1"),
            Default::default(),
            &clock,
        )
        .unwrap();
        for name in ["g1", "g4", "c0", "t0"] {
            let f = w.get(name);
            let frame = encode_frame(&f.body, &f.signature);
            store.deliver(&frame, &clock).unwrap();
        }
        let doc = NodeId(w.id("c0").0);
        let heads = Frontier::from([w.id("t0")]);
        let view = store
            .reader()
            .at_cut(|cut| cut.text_view(doc, &heads, BranchId::MAIN))
            .unwrap();
        view.expect("t0 is admitted").0
    }

    #[test]
    fn a_valid_range_can_still_leave_the_wrong_length() {
        let view = text_view();
        assert_eq!(view.visible_len(), 2);
        let mut edits = RunEdits::default();
        // A spurious deletion is in range and has no source to resolve.
        // Only the comparison against the final replica can reject it.
        deve_ledger::store::ChangeSink::delete(&mut edits, 0, 1);
        for publish in [false, true] {
            assert!(matches!(
                edits.finish(&view, 2, publish),
                Err(StoreError::StoreCorrupt("stream run"))
            ));
        }
    }

    fn empty(position: DeliveryPosition) -> Views {
        Views {
            share: Allowance::new(u64::MAX, || ()).share(),
            use_id: 0,
            by_use: BTreeSet::new(),
            entries: BTreeMap::new(),
            texts: BTreeSet::new(),
            main: None,
            applied: position,
            tip: position,
            work: ViewWork::default(),
            marks: BTreeMap::new(),
            mark_commits: MARK_COMMITS,
            interest: Interest::default(),
            visits: std::cell::Cell::new(0),
            spoil_update: false,
        }
    }

    #[test]
    fn an_older_update_cannot_displace_a_hotter_view_from_a_shared_cache() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let position = DeliveryPosition {
            generation: [0; 16],
            number: 0,
            fingerprint: [0; 32],
        };
        let key = |i| At(MAIN_TREE, i);
        let entry = |i| Entry {
            replica: Replica::Cut(Box::new(Cut::new(position))),
            heads: Frontier::root(),
            used: i,
            charge: None,
        };
        let mut a = empty(position);
        let mut b = empty(position);
        let bytes = a.charge(&key(0), &entry(0)).unwrap();
        let trims = Arc::new(AtomicUsize::new(0));
        let sent = trims.clone();
        let pool = Allowance::new(bytes * 2, move || {
            sent.fetch_add(1, Ordering::Relaxed);
        });
        a.share(pool.share());
        b.share(pool.share());
        a.insert(key(2), entry(2));
        a.insert(key(3), entry(3));
        a.insert(key(1), entry(1));
        assert!(!a.entries.contains_key(&key(1)));
        b.insert(key(1), entry(1));
        assert!(b.entries.is_empty());
        assert_eq!(trims.load(Ordering::Relaxed), 1);
        a.trim(bytes);
        b.insert(key(1), entry(1));
        assert!(a.entries.contains_key(&key(3)) && b.entries.contains_key(&key(1)));
        a.clear();
        b.insert(key(2), entry(2));
        assert_eq!(b.share.held(), bytes * 2);
    }

    /// What the entries charge covers what the cache frees with them: their
    /// replicas and heads, a fixed view's key, and in the three indexes, entry
    /// for entry, all but the roots. At most one node of each index lies beside
    /// the budget. The entries go in and out as the cache does it.
    #[test]
    fn entries_charge_their_places_in_the_indexes() {
        let position = DeliveryPosition {
            generation: [0; 16],
            number: 0,
            fingerprint: [0; 32],
        };
        let view = text_view();
        // A node of a std B-tree of `item`s, with the edges of an internal one.
        let node = |item: usize| (16 + 11 * item).next_multiple_of(16) + 12 * size_of::<usize>();
        let slots =
            node(size_of::<CacheKey>() + size_of::<Entry>()) + node(size_of::<(u128, CacheKey)>());
        let text_slots = node(size_of::<(Key, u64)>());
        #[cfg(target_pointer_width = "64")]
        assert_eq!(slots + text_slots, 3_680, "the bytes P6 names");
        let (slots, text_slots) = (slots as u128, text_slots as u128);
        let roots = slots + text_slots;
        let key: Key = (ViewTarget::Tree, BranchId::MAIN);
        let cache_key = |i: u64| match i % 3 {
            2 => {
                let mut name = [0; 32];
                name[..8].copy_from_slice(&i.to_be_bytes());
                Fixed(key, Arc::new(Frontier::from([OpId(name)])))
            }
            _ => At(key, i),
        };
        // Every third entry holds a text, which `texts` indexes too.
        let entry = |i: u64| {
            let mut cut = Cut::new(position);
            if i.is_multiple_of(3) {
                cut.view = Some(CutView::Text(Box::new(view.clone())));
            }
            Entry {
                replica: Replica::Cut(Box::new(cut)),
                heads: Frontier::from([OpId([1; 32])]),
                used: u128::from(i),
                charge: None,
            }
        };
        let live = || allocations::snapshot().live;
        for n in [1_u64, 2, 6, 11, 12, 100, 1000] {
            // None kept, which leaves empty roots; all; one in four.
            for keep in [0, 1, 4] {
                let made = n * keep.max(1);
                let mut views = empty(position);
                let before = live();
                for i in 0..made {
                    views.insert(cache_key(i), entry(i));
                }
                for i in (0..made).filter(|i| keep == 0 || i % keep != 0) {
                    views.remove(&cache_key(i));
                }
                let held = live().wrapping_sub(before) as u128;
                assert!(
                    held <= u128::from(views.share.held()) + roots,
                    "{n} of {keep}: {held} held, {} charged",
                    u128::from(views.share.held())
                );
                // Each kind of index alone: the entries move aside, so that only
                // nodes are freed.
                let kept = views.entries.len() as u128;
                let places: u128 = views
                    .entries
                    .iter()
                    .map(|(k, e)| {
                        let fixed = match k {
                            Fixed(_, f) => Views::fixed_charge(f),
                            _ => 0,
                        };
                        // What was charged, less the replica, the heads and the key.
                        u128::from(e.charge.unwrap() - fixed - (e.charge().unwrap() - SLOT))
                    })
                    .sum();
                let slot_places = kept * u128::from(SLOT);
                let mut aside = Vec::with_capacity(views.entries.len());
                let before = live();
                aside.extend(std::mem::take(&mut views.entries));
                drop(std::mem::take(&mut views.by_use));
                let nodes = before.wrapping_sub(live()) as u128;
                assert!(
                    nodes <= slot_places + slots,
                    "{n} of {keep}: {nodes} in nodes, {slot_places} charged for slots"
                );
                let before = live();
                drop(std::mem::take(&mut views.texts));
                let nodes = before.wrapping_sub(live()) as u128;
                let text_places = places - slot_places;
                assert!(
                    nodes <= text_places + text_slots,
                    "{n} of {keep}: {nodes} in text nodes, {text_places} charged for them"
                );
            }
        }
    }
}
