//! In-process commit boundaries and run-form changes.

use crate::read::{Node, Scope};
use crate::version::{self, ViewTarget};
use deve_ledger::store::{
    Admission, ChangeSink, CommitInfo, DeliveryPosition, ReadCut, StoreError, TextView, TreeEntry,
};
use deve_model::{BranchId, Frontier, NodeId, OpId};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak, mpsc};

/// A change at a sequential Unicode scalar position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TextChange {
    /// Insert a run and its UTF-8 payload.
    Insert {
        /// Position in the text after all preceding changes.
        pos: u32,
        /// Source identities.
        run: crate::TextRun,
        /// The inserted text.
        text: String,
    },
    /// Delete a run of scalars.
    Delete {
        /// Position in the text after all preceding changes.
        pos: u32,
        /// Number of scalars to remove.
        len: u32,
    },
}

/// A change of placement in one branch's tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeChange {
    /// Node whose placement changed.
    pub id: NodeId,
    /// Placement before the commit.
    pub before: Option<Node>,
    /// Placement after the commit.
    pub after: Option<Node>,
}

/// Net tree changes or ordered text edits at a commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ViewDelta {
    /// Edits in application order.
    Text(Vec<TextChange>),
    /// Placement changes in ID order.
    Tree(Vec<TreeChange>),
}

impl ViewDelta {
    pub(crate) fn empty(target: ViewTarget) -> Self {
        match target {
            ViewTarget::Tree => Self::Tree(Vec::new()),
            ViewTarget::Doc(_) => Self::Text(Vec::new()),
        }
    }
}

/// The change and resulting version of one view.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ViewChanges {
    /// Branch of the view.
    pub branch: BranchId,
    /// Its scope.
    pub scope: Scope,
    /// The scope's base at the new cut.
    pub version: Frontier,
    /// Changes, possibly empty.
    pub delta: ViewDelta,
}

/// One atomic first-admission commit notification.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitEvent {
    /// Delivery prefix through this commit.
    pub position: DeliveryPosition,
    /// First admissions in the ledger's admission order.
    pub admissions: Vec<Admission>,
    /// True when an incremental event could not be applied across a gap.
    pub reset: bool,
    /// Resulting view versions and changes.
    pub views: Vec<ViewChanges>,
}

impl CommitEvent {
    pub(crate) fn from_commit(commit: &CommitInfo, views: Vec<ViewChanges>) -> Self {
        Self {
            position: commit.position(),
            // Interest attaches admissions only if the event will be sent.
            admissions: Vec::new(),
            reset: false,
            views,
        }
    }

    pub(crate) fn reset(commit: &CommitInfo) -> Self {
        Self {
            reset: true,
            ..Self::from_commit(commit, Vec::new())
        }
    }
}

/// Interest in a branch and scope and the corresponding commit channel.
/// Dropping it releases the interest. Each message contains the full local
/// batch so callers can install changes across scopes together.
#[cfg(feature = "testkit")]
pub struct Subscription {
    receiver: mpsc::Receiver<Arc<CommitEvent>>,
    _interest: Arc<()>,
}

#[cfg(feature = "testkit")]
impl Subscription {
    /// Reads the next available atomic commit notification.
    pub fn try_recv(&self) -> Result<Arc<CommitEvent>, mpsc::TryRecvError> {
        self.receiver.try_recv()
    }
}

type Key = (ViewTarget, BranchId);

// Only a subscription makes one, so without `testkit` the list stays empty.
#[cfg_attr(not(feature = "testkit"), allow(dead_code))]
struct Listener {
    key: Key,
    sender: mpsc::Sender<Arc<CommitEvent>>,
    interest: Weak<()>,
}

#[derive(Default)]
pub(crate) struct Interest(Vec<Listener>);

impl Interest {
    #[cfg(feature = "testkit")]
    pub(crate) fn subscribe(&mut self, branch: BranchId, scope: Scope) -> Subscription {
        let (sender, receiver) = mpsc::channel();
        let interest = Arc::new(());
        self.0.push(Listener {
            key: (scope.target(), branch),
            sender,
            interest: Arc::downgrade(&interest),
        });
        Subscription {
            receiver,
            _interest: interest,
        }
    }

    pub(crate) fn prune(&mut self) {
        self.0
            .retain(|listener| listener.interest.strong_count() != 0);
    }

    pub(crate) fn has(&self, key: Key) -> bool {
        self.0
            .iter()
            .any(|listener| listener.key == key && listener.interest.strong_count() != 0)
    }

    pub(crate) fn keys(&self) -> BTreeSet<Key> {
        self.0.iter().map(|listener| listener.key).collect()
    }

    pub(crate) fn publish(&mut self, mut event: CommitEvent, commit: &CommitInfo) {
        if self.0.is_empty() {
            return;
        }
        // The command answer retains its Vec. All listeners share one copy.
        #[cfg(feature = "testkit")]
        crate::HookCounts::record_admission_copy();
        event.admissions = commit.admissions.clone();
        let event = Arc::new(event);
        self.0
            .retain(|listener| listener.sender.send(event.clone()).is_ok());
    }
}

/// What one commit did to a view a stream follows, as whatever applied the
/// commit to that view reports it (P6 part 9, option C). Plain data: the
/// stream makes its step from this and does not ask who applied the commit.
pub(crate) struct Recorded {
    /// The delivery position before the commit.
    pub(crate) at: DeliveryPosition,
    /// The position after it.
    pub(crate) next: DeliveryPosition,
    pub(crate) branch: BranchId,
    pub(crate) scope: Scope,
    /// The scope's tip after the commit, as the commit's event gives it.
    pub(crate) version: Frontier,
    /// The heads of the scope's own target after it: what a view is loaded at.
    pub(crate) heads: Frontier,
    pub(crate) delta: RecordedDelta,
}

pub(crate) enum RecordedDelta {
    /// The runs as the view reported them, not yet joined.
    Text(Vec<RunEdit>),
    Tree(Vec<TreeChange>),
}

#[derive(Clone, Copy)]
pub(crate) enum RunEdit {
    Insert {
        pos: u32,
        op: OpId,
        offset: u32,
        len: u32,
    },
    Delete {
        pos: u32,
        len: u32,
    },
}

impl RunEdit {
    // Positions are measured after all preceding edits, including edits
    // that a viewer may never apply if it rebuilds from the last image.
    fn new_len(self, before: u32) -> Option<u32> {
        match self {
            Self::Insert { len: 0, .. } | Self::Delete { len: 0, .. } => None,
            Self::Insert { pos, len, .. } if pos <= before => before.checked_add(len),
            Self::Delete { pos, len } => before.checked_sub(len).filter(|&after| pos <= after),
            _ => None,
        }
    }
}

#[test]
fn positions_use_the_current_length_even_without_a_viewer() {
    let insert = |pos, len| RunEdit::Insert {
        pos,
        op: OpId([0; 32]),
        offset: 0,
        len,
    };
    let remove = |pos, len| RunEdit::Delete { pos, len };
    let length = insert(3, 2).new_len(3).unwrap();
    assert_eq!(remove(3, 2).new_len(length), Some(3));
    assert_eq!(remove(3, 2).new_len(3), None);
    assert_eq!(remove(u32::MAX, 1).new_len(2), None);
    assert_eq!(remove(0, 3).new_len(2), None);
    assert_eq!(remove(1, 0).new_len(2), None);
    assert_eq!(insert(1, 0).new_len(2), None);
    assert_eq!(insert(4, 1).new_len(3), None);
    assert_eq!(insert(0, u32::MAX).new_len(1), None);
}

#[derive(Default)]
pub(crate) struct RunEdits(Vec<RunEdit>);

impl ChangeSink for RunEdits {
    fn insert(&mut self, pos: u32, op: OpId, offset: u32, len: u32) {
        self.0.push(RunEdit::Insert {
            pos,
            op,
            offset,
            len,
        });
    }

    fn delete(&mut self, pos: u32, len: u32) {
        self.0.push(RunEdit::Delete { pos, len });
    }
}

impl RunEdits {
    pub(crate) fn into_runs(self) -> Vec<RunEdit> {
        self.0
    }

    /// Validate every reported run. Only in-process listeners consume a
    /// copy of its characters. A stream keeps the original run identities.
    pub(crate) fn finish(
        &self,
        view: &TextView,
        mut visible: u32,
        publish: bool,
    ) -> deve_ledger::store::Result<Vec<TextChange>> {
        let mut changes = Vec::with_capacity(if publish { self.0.len() } else { 0 });
        for &edit in &self.0 {
            visible = edit
                .new_len(visible)
                .ok_or(StoreError::StoreCorrupt("stream run"))?;
            match edit {
                RunEdit::Insert {
                    pos,
                    op,
                    offset,
                    len,
                } => {
                    let (author, chars) = view
                        .text_of(op, offset, len)
                        .ok_or(StoreError::StoreCorrupt("stream run"))?;
                    if publish {
                        let run = crate::TextRun {
                            op,
                            offset,
                            len,
                            author,
                        };
                        changes.push(TextChange::Insert {
                            pos,
                            run,
                            text: chars.collect(),
                        });
                    }
                }
                RunEdit::Delete { pos, len } => {
                    if publish {
                        changes.push(TextChange::Delete { pos, len });
                    }
                }
            }
        }
        if visible != view.visible_len() {
            return Err(StoreError::StoreCorrupt("stream run"));
        }
        Ok(changes)
    }
}

pub(crate) fn tree_changes(
    cut: &ReadCut<'_>,
    mut old: BTreeMap<NodeId, TreeEntry>,
    new: BTreeMap<NodeId, TreeEntry>,
) -> deve_ledger::store::Result<Vec<TreeChange>> {
    let mut changes = BTreeMap::new();
    for (id, after) in new {
        let before = old.remove(&id);
        if before.as_ref() != Some(&after) {
            changes.insert(id, (before, Some(after)));
        }
    }
    changes.extend(
        old.into_iter()
            .map(|(id, before)| (id, (Some(before), None))),
    );
    changes
        .into_iter()
        .map(|(id, (before, after))| {
            let kind = version::header(cut, OpId(id.0))?.creates.ok_or(
                deve_ledger::store::StoreError::StoreCorrupt("tree change node kind"),
            )?;
            let node = |entry: TreeEntry| Node {
                id,
                parent: entry.parent,
                name: entry.name,
                kind,
            };
            Ok(TreeChange {
                id,
                before: before.map(node),
                after: after.map(node),
            })
        })
        .collect()
}
