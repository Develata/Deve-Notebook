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
use super::{Admission, CommitInfo, Limits, Reader, Result, StoreError};
use crate::{State, key_is_valid};
use deve_crdt::ReplayError;
use deve_crdt::text::{ChangeSink, DiffRun, EgWalkerText};
use deve_crdt::tree::{MoveTree, TreeEntry, TreeLoad, TreeReplica};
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
    totals: Option<Limits>,
}

impl TextView {
    /// Estimated byte charge, using the judging cache's formula.
    pub fn charge(&self) -> Option<u64> {
        self.totals.and_then(engine::replica_charge)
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
        let judgment = past.judgment(result, "text preview")?;
        if judgment.is_ok() {
            self.totals = self
                .totals
                .and_then(|totals| engine::add_text_event(totals, &event).ok());
        }
        Ok(judgment)
    }
}

/// Private tree replica for one branch.
#[derive(Clone)]
pub struct TreeView {
    branch: BranchId,
    replica: MoveTree,
    charge: TreeCharge,
}

/// The estimated bytes of a [`MoveTree`].
///
/// The formula and its calibration are in `docs/work/2-p5.md` ("The tree's
/// own charge"): never below what dropping the tree frees, and at most twice
/// it but for the shapes named there. `tests/tree_charge.rs` holds both
/// bounds.
#[derive(Clone, Copy)]
struct TreeCharge {
    /// The sum so far, or `None` after an overflow.
    bytes: Option<u64>,
    /// Applied moves, undone ones included.
    moves: u64,
    /// Whether an `Undo` was applied. A `Revert` lists control ops, so the
    /// first control op is an `Undo`.
    controls: bool,
}

impl TreeCharge {
    /// The charge of the empty tree.
    const EMPTY: Self = Self {
        bytes: Some(3000),
        moves: 0,
        controls: false,
    };

    /// Adds an applied event. `inside` is [`IndexedReplayPast::inside`] after
    /// it.
    fn add(&mut self, event: &TreeEvent, inside: u64) {
        // The parents are a B-tree set: a leaf of 368 bytes for each 11 IDs,
        // and inner nodes of 464 from the second leaf on.
        let parents = 600 * event.parents.len().div_ceil(11) as u64;
        // What this op adds, and what each op it covers or lists adds.
        let (own, each) = match &event.op {
            TreeOp::Move(change) => {
                // The log is a deque of 184-byte entries that doubles when
                // it is full, from 4 on.
                let grown = match self.moves {
                    0 => 4,
                    full if full >= 4 && full.is_power_of_two() => full,
                    _ => 0,
                };
                self.moves += 1;
                // The log keeps the name, and so does the tree or the record
                // of the next move of the same node.
                (600 + 184 * grown + 2 * change.name.len() as u64, 0)
            }
            TreeOp::Undo { .. } => (640, 140),
            TreeOp::Revert { .. } => (640, 96),
        };
        // The first `Undo` allocates the maps that only control ops use.
        let first = match &event.op {
            TreeOp::Undo { .. } if !self.controls => 1800,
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
        self.charge.bytes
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

    pub(super) fn preview<T: ReadableTable<Key, Value>>(
        &mut self,
        rows: &Rows<T>,
        id: OpId,
        op: &Op,
    ) -> Result<std::result::Result<(), ReplayError>> {
        if op.target != Target::Tree || !crate::visible(op, self.branch) {
            return Err(StoreError::StoreCorrupt("tree preview scope"));
        }
        let mut past = IndexedReplayPast::new(rows, op);
        let event = tree_event(id, op)?;
        let result = self.replica.apply_checked(&event, &mut past);
        let inside = past.inside();
        let judgment = past.judgment(result, "tree preview")?;
        if judgment.is_ok() {
            self.charge.add(&event, inside);
        }
        Ok(judgment)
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
        self.update(
            commit,
            Target::Doc(view.doc),
            view.branch,
            |rows, entry, op| {
                let mut past = IndexedReplayPast::new(rows, op);
                let event = text_event(entry.id, op)?;
                let applied = view
                    .replica
                    .apply_admitted_reporting(&event, &mut past, sink);
                past.finish(applied, "text view update")?;
                view.totals = view
                    .totals
                    .and_then(|totals| engine::add_text_event(totals, &event).ok());
                Ok(())
            },
        )
    }

    /// Apply the first admissions visible in a current tree view. The
    /// caller supplies the preceding prefix and discards the view on error.
    pub fn update_tree(&self, view: &mut TreeView, commit: &CommitInfo) -> Result<bool> {
        self.update(commit, Target::Tree, view.branch, |rows, entry, op| {
            let mut past = IndexedReplayPast::new(rows, op);
            let event = tree_event(entry.id, op)?;
            let applied = view.replica.apply_admitted(&event, &mut past);
            let inside = past.inside();
            past.finish(applied, "tree view update")?;
            view.charge.add(&event, inside);
            Ok(())
        })
    }

    fn update(
        &self,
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
                let decoded = self
                    .versions
                    .stored_admitted(kept_body(wire.value())?, key_is_valid)?;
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
    rows: &Rows<T>,
    versions: &Versions,
    doc: DocId,
    query: &mut FrontierQuery<'_, T>,
    branch: BranchId,
) -> Result<Option<(TextView, ViewReplayWork)>> {
    #[cfg(feature = "testkit")]
    let _load = super::Point::ViewLoadBegin.enter();
    let mut replica = EgWalkerText::new();
    let mut totals = Some(Limits::uniform(0));
    let work = load(
        rows,
        versions,
        Target::Doc(doc),
        query,
        branch,
        |id, op, past| {
            let event = text_event(id, op)?;
            totals = totals.and_then(|totals| engine::add_text_event(totals, &event).ok());
            Ok(replica.apply_admitted(&event, past))
        },
    )?;
    Ok(work.map(|work| {
        (
            TextView {
                doc,
                branch,
                replica,
                totals,
            },
            work,
        )
    }))
}

pub(super) fn load_tree<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    versions: &Versions,
    query: &mut FrontierQuery<'_, T>,
    branch: BranchId,
) -> Result<Option<(TreeView, ViewReplayWork)>> {
    #[cfg(feature = "testkit")]
    let _load = super::Point::ViewLoadBegin.enter();
    let mut replay = TreeLoad::default();
    let mut charge = TreeCharge::EMPTY;
    let work = load(
        rows,
        versions,
        Target::Tree,
        query,
        branch,
        |id, op, past| {
            let event = tree_event(id, op)?;
            let applied = replay.apply_admitted(&event, past);
            charge.add(&event, past.inside());
            Ok(applied)
        },
    )?;
    let Some(work) = work else {
        return Ok(None);
    };
    let replica = replay
        .finish()
        .map_err(|_| StoreError::StoreCorrupt("view replay"))?;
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
