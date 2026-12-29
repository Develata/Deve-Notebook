//! Branch-scoped replicas. Both writer preparation and readers load views
//! from admitted rows without borrowing the judging cache.

#[cfg(feature = "testkit")]
use super::Point;
use super::disk::{Key, Rows, Value};
use super::engine::{self, text_event, tree_event};
use super::lifecycle::Versions;
use super::probes::kept_body;
use super::reach::{FrontierQuery, Index};
use super::replay::IndexedReplayPast;
use super::{Admission, CommitInfo, Reader, Result, StoreError};
use crate::State;
use crate::crypto::AcceptedKeys;
use deve_crdt::ReplayError;
use deve_crdt::text::{ChangeSink, DiffRun, EgWalkerText};
use deve_crdt::tree::{MoveTree, TreeEntry, TreeLoad, TreeReplica, TreeUpdate};
use deve_model::{ActorId, BranchId, DocId, Frontier, NodeId, Op, OpId, Target, TreeEvent, TreeOp};
use redb::ReadableTable;
use std::collections::BTreeMap;

/// Logical work for one cold view materialization.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ViewReplayWork {
    /// Physical log rows visited.
    pub scanned: u64,
    /// Log rows belonging to this closure and branch that reached the kernel.
    pub fed: u64,
    /// Inclusive L-membership probes for selecting the closure.
    pub membership: u64,
}

/// Private text replica for one document and branch.
#[derive(Clone)]
pub struct TextView {
    doc: DocId,
    branch: BranchId,
    replica: EgWalkerText,
}

impl TextView {
    /// The bytes this view holds, itself included, counted as the judging
    /// cache counts its replicas. Always `Some`; only a tree's sum can
    /// overflow.
    pub fn charge(&self) -> Option<u64> {
        Some(engine::text_charge::<Self>(&self.replica))
    }

    /// Streams run-form character identities in current visible order.
    pub fn visible_runs(&self) -> impl Iterator<Item = (OpId, u32, u32)> + '_ {
        self.replica.visible_runs()
    }

    /// Author and characters in a particular insert run, including hidden characters.
    pub fn text_of(
        &self,
        id: OpId,
        offset: u32,
        len: u32,
    ) -> Option<(ActorId, impl Iterator<Item = char> + '_)> {
        self.replica.text_of(id, offset, len)
    }

    /// Number of visible characters, in constant time.
    pub fn visible_len(&self) -> u32 {
        self.replica.visible_len()
    }

    /// The visible runs of the positions in `range`, as
    /// [`Self::visible_runs`] splits them; cut at the end.
    pub fn visible_runs_in(
        &self,
        range: std::ops::Range<u32>,
    ) -> impl Iterator<Item = (OpId, u32, u32)> + '_ {
        self.replica.visible_runs_in(range)
    }

    /// The runs, in document order, between the version whose text heads
    /// are `heads` and this one (`EgWalkerText::diff_since`). A head this
    /// view does not hold, or a broken replica, is `StoreCorrupt`.
    pub fn diff_since(&self, heads: &Frontier) -> Result<Vec<DiffRun>> {
        #[cfg(feature = "testkit")]
        let _phase = Point::SinceBegin.enter();
        self.replica
            .diff_since(heads)
            .map_err(|_| StoreError::StoreCorrupt("text since"))
    }

    /// As [`Self::diff_since`], with every `Lost` run named
    /// (`EgWalkerText::diff_since_named`).
    pub fn diff_since_named(&self, heads: &Frontier) -> Result<Vec<DiffRun>> {
        #[cfg(feature = "testkit")]
        let _phase = Point::SinceNamedBegin.enter();
        self.replica
            .diff_since_named(heads)
            .map_err(|_| StoreError::StoreCorrupt("text since"))
    }

    /// Current text in Unicode scalar order.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for (id, offset, len) in self.visible_runs() {
            let (_, chars) = self.text_of(id, offset, len).expect("visible run");
            text.extend(chars);
        }
        text
    }

    pub(super) fn preview<T: ReadableTable<Key, Value>>(
        &mut self,
        rows: &Rows<T>,
        id: OpId,
        op: &Op,
    ) -> Result<std::result::Result<(), ReplayError>> {
        if op.target != Target::Doc(self.doc) || !crate::visible(op, self.branch) {
            return Err(StoreError::StoreCorrupt("text preview scope"));
        }
        let mut past = IndexedReplayPast::new(rows, op);
        let event = text_event(id, op)?;
        let result = self.replica.apply_checked(&event, &mut past);
        past.judgment(result, "text preview")
    }
}

/// Pre-update placements of exactly the nodes whose placement changed.
/// A key with value `None` was unplaced. An absent key did not change.
/// Read the new placements from the same [`TreeView`] before its next update.
pub type TreeBefore = BTreeMap<NodeId, Option<TreeEntry>>;

/// Private tree replica for one branch.
pub struct TreeView {
    branch: BranchId,
    replica: MoveTree,
    charge: TreeCharge,
}

/// By hand, because a clone's log has another capacity than its source's.
impl Clone for TreeView {
    fn clone(&self) -> Self {
        Self {
            branch: self.branch,
            replica: self.replica.clone(),
            charge: self.charge.of_clone(),
        }
    }
}

/// The estimated bytes of a [`MoveTree`].
///
/// On the pinned 64-bit build, a tree that frees `h` bytes on drop is
/// charged between `h` and `2,340 + 3h`. The proof in `docs/work/2-p5.md`
/// ("The tree's own charge") assumes a cover list limit of 1 to 8 moves.
/// Production uses 8. See `tests/tree_charge.rs` for both bounds and the
/// counterexamples with the test limit set to 0 or 64.
struct TreeCharge {
    /// The sum so far but for the log's entries, or `None` after an overflow.
    bytes: Option<u64>,
    /// Applied moves, undone ones included: the length of the log.
    moves: u64,
    /// The capacity of the log, a deque that doubles when it is full, from 4
    /// on.
    log: u64,
    /// Whether an `Undo` was applied. A `Revert` lists control ops, so the
    /// first control op is an `Undo`.
    controls: bool,
}

impl TreeCharge {
    /// The charge of the empty tree. It owns no heap yet: this is set aside
    /// for the first nodes of its maps.
    const EMPTY: Self = Self {
        bytes: Some(2340),
        moves: 0,
        log: 0,
        controls: false,
    };

    /// The sum.
    fn total(&self) -> Option<u64> {
        self.bytes?.checked_add(self.log.checked_mul(184)?)
    }

    /// Nonempty maps keep their shape. An empty map loses any retained leaf.
    /// The clone's lists, names and log have no spare room. The log grows
    /// from its length, with a minimum capacity of four on growth.
    fn of_clone(&self) -> Self {
        Self {
            log: self.moves,
            ..*self
        }
    }

    /// Adds an applied event. `inside` is [`IndexedReplayPast::inside`] after
    /// it.
    fn add(&mut self, event: &TreeEvent, inside: u64) {
        // The parents are a B-tree set: a leaf of 368 bytes for each 11 IDs,
        // and above more than one node an inner one of 464 for each 12.
        let mut nodes = event.parents.len().div_ceil(11) as u64;
        let mut parents = 368 * nodes;
        while nodes > 1 {
            nodes = nodes.div_ceil(12);
            parents += 464 * nodes;
        }
        // What this op adds, and what each target of a `Revert` adds. What
        // an `Undo` keeps does not grow with its cover (D114): at most the
        // 256 bytes of 8 IDs.
        let (own, each) = match &event.op {
            TreeOp::Move(change) => {
                if self.moves == self.log {
                    self.log = self.log.saturating_mul(2).max(4);
                }
                self.moves += 1;
                // The log keeps the name, and so does the tree or the record
                // of the next move of the same node.
                (680 + 2 * change.name.len() as u64, 0)
            }
            TreeOp::Undo { .. } => (800, 0),
            TreeOp::Revert { .. } => (540, 96),
        };
        // The first `Undo` allocates the maps that only control ops use.
        let first = match &event.op {
            TreeOp::Undo { .. } if !self.controls => 1980,
            _ => 0,
        };
        self.controls |= first > 0;
        self.bytes = self.bytes.and_then(|bytes| {
            bytes
                .checked_add(parents + own + first)?
                .checked_add(inside.checked_mul(each)?)
        });
    }
}

impl TreeView {
    /// Estimated byte charge, by the tree's own formula.
    pub fn charge(&self) -> Option<u64> {
        self.charge.total()
    }

    /// A view of `events`, loaded as from a store, with `past` in place of
    /// its index.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn test_loaded(events: &[TreeEvent], past: &mut impl deve_crdt::ReplayPast) -> Self {
        let mut replay = TreeLoad::default();
        let mut charge = TreeCharge::EMPTY;
        for event in events {
            let mut past = TestPast { past, inside: 0 };
            replay.apply_admitted(event, &mut past).unwrap();
            charge.add(event, past.inside);
        }
        Self {
            branch: BranchId::MAIN,
            replica: replay.finish().unwrap(),
            charge,
        }
    }

    /// Applies `event` as [`Reader::update_tree`] does, with `past` in place
    /// of the store's index.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn test_apply(&mut self, event: &TreeEvent, past: &mut impl deve_crdt::ReplayPast) {
        let mut past = TestPast { past, inside: 0 };
        self.replica.apply_admitted(event, &mut past).unwrap();
        self.charge.add(event, past.inside);
    }

    /// Diagnostics: [`MoveTree::replayed_entries`].
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn test_replayed_entries(&self) -> u64 {
        self.replica.replayed_entries()
    }

    /// Placed nodes and their positions in this view.
    pub fn nodes(&self) -> BTreeMap<NodeId, TreeEntry> {
        self.replica.nodes()
    }

    /// Borrows the placement of `id` if it is placed in this view.
    pub fn node(&self, id: NodeId) -> Option<&TreeEntry> {
        self.replica.node(id)
    }

    /// Borrows all placements in this view in ascending [`NodeId`] order.
    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &TreeEntry)> + '_ {
        self.replica.iter()
    }

    /// Borrows the placements from `lower` on, in the same order.
    pub fn from(
        &self,
        lower: std::ops::Bound<NodeId>,
    ) -> impl Iterator<Item = (NodeId, &TreeEntry)> + '_ {
        self.replica.range((lower, std::ops::Bound::Unbounded))
    }

    pub(super) fn preview<T: ReadableTable<Key, Value>>(
        &mut self,
        rows: &Rows<T>,
        id: OpId,
        op: &Op,
    ) -> Result<std::result::Result<TreeBefore, ReplayError>> {
        if op.target != Target::Tree || !crate::visible(op, self.branch) {
            return Err(StoreError::StoreCorrupt("tree preview scope"));
        }
        let mut past = IndexedReplayPast::new(rows, op);
        let event = tree_event(id, op)?;
        let mut update = TreeUpdate::new(&mut self.replica);
        let result = update.apply_checked(&event, &mut past);
        let inside = past.inside();
        let judgment = past.judgment(result, "tree preview")?;
        Ok(judgment.map(|()| {
            self.charge.add(&event, inside);
            update.finish()
        }))
    }
}

/// Counts the answers "yes", as [`IndexedReplayPast::inside`] does.
#[cfg(feature = "testkit")]
struct TestPast<'a, P> {
    past: &'a mut P,
    inside: u64,
}

#[cfg(feature = "testkit")]
impl<P: deve_crdt::ReplayPast> deve_crdt::ReplayPast for TestPast<'_, P> {
    fn contains(
        &mut self,
        event: OpId,
        candidate: OpId,
    ) -> std::result::Result<bool, deve_crdt::LogCorrupt> {
        let answer = self.past.contains(event, candidate)?;
        self.inside += u64::from(answer);
        Ok(answer)
    }
}

impl Reader {
    /// A document view at an explicit Frontier. An unknown or pending
    /// Frontier ID returns `None`.
    pub fn text_view(
        &self,
        doc: DocId,
        frontier: &Frontier,
        branch: BranchId,
    ) -> Result<Option<(TextView, ViewReplayWork)>> {
        self.read(|rows| {
            load_text(
                #[cfg(feature = "testkit")]
                self.observer.read_load(),
                rows,
                &self.versions,
                doc,
                &mut FrontierQuery::new(rows, Index::L, frontier),
                branch,
            )
        })
    }

    /// A tree view at an explicit Frontier. An unknown or pending Frontier
    /// ID returns `None`.
    pub fn tree_view(
        &self,
        frontier: &Frontier,
        branch: BranchId,
    ) -> Result<Option<(TreeView, ViewReplayWork)>> {
        self.read(|rows| {
            load_tree(
                #[cfg(feature = "testkit")]
                self.observer.read_load(),
                rows,
                &self.versions,
                &mut FrontierQuery::new(rows, Index::L, frontier),
                branch,
            )
        })
    }

    /// Apply the first admissions visible in a current text view. The caller
    /// supplies a replica of the prefix immediately before this commit and
    /// buffers the sink's output until every view has updated successfully.
    /// Discard the view on error. An invalidated commit proof returns false
    /// before changing the view.
    pub fn update_text(
        &self,
        view: &mut TextView,
        commit: &CommitInfo,
        sink: &mut (impl ChangeSink + ?Sized),
    ) -> Result<bool> {
        #[cfg(feature = "testkit")]
        let batch = self.observer.update();
        #[cfg(feature = "testkit")]
        let before = view.replica.replay_counters();
        let result = self.update(
            #[cfg(feature = "testkit")]
            &batch,
            commit,
            Target::Doc(view.doc),
            view.branch,
            |rows, entry, op| {
                let mut past = IndexedReplayPast::new(rows, op);
                let event = text_event(entry.id, op)?;
                #[cfg(feature = "testkit")]
                batch.feed();
                let applied = view
                    .replica
                    .apply_admitted_reporting(&event, &mut past, sink);
                past.finish(applied, "text view update")
            },
        );
        #[cfg(feature = "testkit")]
        batch.finish(
            before,
            view.replica.replay_counters(),
            matches!(result, Ok(true)),
        );
        result
    }

    /// Apply the first admissions visible in a current tree view. The
    /// caller supplies the preceding prefix and discards the view on error.
    pub fn update_tree(&self, view: &mut TreeView, commit: &CommitInfo) -> Result<bool> {
        Ok(self.update_tree_reporting(view, commit)?.is_some())
    }

    /// Like [`Self::update_tree`], reporting the net changes across all
    /// visible admissions together. An invalidated commit returns `None`
    /// before changing the view. On error discard the view. Hold the result
    /// until all other views of the commit have also succeeded.
    pub fn update_tree_reporting(
        &self,
        view: &mut TreeView,
        commit: &CommitInfo,
    ) -> Result<Option<TreeBefore>> {
        #[cfg(feature = "testkit")]
        let batch = self.observer.update();
        #[cfg(feature = "testkit")]
        let before = view.replica.replay_counters();
        let mut update = TreeUpdate::new(&mut view.replica);
        let result = self
            .update(
                #[cfg(feature = "testkit")]
                &batch,
                commit,
                Target::Tree,
                view.branch,
                |rows, entry, op| {
                    let mut past = IndexedReplayPast::new(rows, op);
                    let event = tree_event(entry.id, op)?;
                    #[cfg(feature = "testkit")]
                    batch.feed();
                    let applied = update.apply_admitted(&event, &mut past);
                    let inside = past.inside();
                    past.finish(applied, "tree view update")?;
                    view.charge.add(&event, inside);
                    Ok(())
                },
            )
            .map(|valid| valid.then(|| update.finish()));
        #[cfg(feature = "testkit")]
        batch.finish(
            before,
            view.replica.replay_counters(),
            matches!(result, Ok(Some(_))),
        );
        result
    }

    fn update(
        &self,
        #[cfg(feature = "testkit")] batch: &super::testkit::view::Batch,
        commit: &CommitInfo,
        target: Target,
        branch: BranchId,
        mut feed: impl FnMut(&super::disk::ReadRows, Admission, &Op) -> Result<()>,
    ) -> Result<bool> {
        // A read like any other: after a durable commit, the caller stops
        // the store on a failure (`stop_after_commit_error`).
        self.read(|rows| {
            if !super::commits::position_available(rows, commit.position())? {
                return Ok(false);
            }
            #[cfg(feature = "testkit")]
            super::testkit::check_view_update_fault()?;
            // As on a cold load, only this replay shares accepted keys.
            let mut signers = AcceptedKeys::default();
            for &entry in &commit.admissions {
                if entry.target != target || !crate::views::branch_visible(entry.branch, branch) {
                    continue;
                }
                let record = rows
                    .record(&entry.id)?
                    .ok_or(StoreError::StoreCorrupt("view update op"))?;
                if record.state != State::Admitted
                    || record.header.target != target
                    || record.header.branch != entry.branch
                {
                    return Err(StoreError::StoreCorrupt("view update header"));
                }
                let wire = rows.frame(&entry.id, &record)?;
                #[cfg(feature = "testkit")]
                let mark = batch.mark();
                let decoded = self
                    .versions
                    .stored_admitted(kept_body(wire.value())?, |key| signers.accept(key));
                #[cfg(feature = "testkit")]
                batch.decoded(mark);
                let decoded = decoded?;
                if decoded.id != entry.id
                    || decoded.op.target != target
                    || decoded.op.branch != entry.branch
                {
                    return Err(StoreError::StoreCorrupt("view update frame"));
                }
                feed(rows, entry, &decoded.op)?;
            }
            Ok(true)
        })
    }
}

pub(super) fn load_text<T: ReadableTable<Key, Value>>(
    #[cfg(feature = "testkit")] batch: super::testkit::view::Batch,
    rows: &Rows<T>,
    versions: &Versions,
    doc: DocId,
    query: &mut FrontierQuery<'_, T>,
    branch: BranchId,
) -> Result<Option<(TextView, ViewReplayWork)>> {
    #[cfg(feature = "testkit")]
    let _load = super::Point::ViewLoadBegin.enter();
    let mut replica = EgWalkerText::new();
    #[cfg(feature = "testkit")]
    let mark = batch.mark();
    let work = load(
        rows,
        versions,
        Target::Doc(doc),
        query,
        branch,
        |id, op, past| {
            let event = text_event(id, op)?;
            #[cfg(feature = "testkit")]
            batch.feed();
            Ok(replica.apply_admitted(&event, past))
        },
    );
    #[cfg(feature = "testkit")]
    {
        batch.decoded(mark);
        batch.finish(
            Default::default(),
            replica.replay_counters(),
            matches!(work, Ok(Some(_))),
        );
    }
    Ok(work?.map(|work| {
        (
            TextView {
                doc,
                branch,
                replica,
            },
            work,
        )
    }))
}

pub(super) fn load_tree<T: ReadableTable<Key, Value>>(
    #[cfg(feature = "testkit")] batch: super::testkit::view::Batch,
    rows: &Rows<T>,
    versions: &Versions,
    query: &mut FrontierQuery<'_, T>,
    branch: BranchId,
) -> Result<Option<(TreeView, ViewReplayWork)>> {
    #[cfg(feature = "testkit")]
    let _load = super::Point::ViewLoadBegin.enter();
    let mut replay = TreeLoad::default();
    let mut charge = TreeCharge::EMPTY;
    #[cfg(feature = "testkit")]
    let mark = batch.mark();
    let work = load(
        rows,
        versions,
        Target::Tree,
        query,
        branch,
        |id, op, past| {
            let event = tree_event(id, op)?;
            #[cfg(feature = "testkit")]
            batch.feed();
            let applied = replay.apply_admitted(&event, past);
            charge.add(&event, past.inside());
            Ok(applied)
        },
    );
    #[cfg(feature = "testkit")]
    batch.decoded(mark);
    let work = match work {
        Ok(Some(work)) => work,
        other => {
            #[cfg(feature = "testkit")]
            batch.finish(Default::default(), replay.replay_counters(), false);
            return other.map(|_| None);
        }
    };
    #[cfg(feature = "testkit")]
    let replica = {
        let (result, counters) = replay.finish_counted();
        batch.finish(Default::default(), counters, result.is_ok());
        result
    };
    #[cfg(not(feature = "testkit"))]
    let replica = replay.finish();
    let replica = replica.map_err(|_| StoreError::StoreCorrupt("view replay"))?;
    Ok(Some((
        TreeView {
            branch,
            replica,
            charge,
        },
        work,
    )))
}

fn load<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    versions: &Versions,
    target: Target,
    query: &mut FrontierQuery<'_, T>,
    branch: BranchId,
    mut feed: impl FnMut(
        OpId,
        &Op,
        &mut IndexedReplayPast<'_, T>,
    ) -> Result<std::result::Result<(), deve_crdt::LogCorrupt>>,
) -> Result<Option<ViewReplayWork>> {
    let Some(frontier) = query.validate_view()? else {
        return Ok(None);
    };
    let mut work = ViewReplayWork::default();
    if frontier.is_empty() {
        return Ok(Some(work));
    }
    #[cfg(feature = "testkit")]
    let _replay = super::Point::ViewReplayBegin.enter();
    engine::log(rows, versions, target, |decoded| {
        work.scanned += 1;
        if query.view(decoded.id, &mut work.membership)? && crate::visible(&decoded.op, branch) {
            work.fed += 1;
            let mut past = IndexedReplayPast::new(rows, &decoded.op);
            let applied = feed(decoded.id, &decoded.op, &mut past)?;
            past.finish(applied, "view replay")?;
        }
        Ok(())
    })?;
    if let Target::Doc(doc) = target
        && work.scanned != rows.docs(doc)?.next_seq
    {
        return Err(StoreError::StoreCorrupt("view docs sequence"));
    }
    Ok(Some(work))
}
