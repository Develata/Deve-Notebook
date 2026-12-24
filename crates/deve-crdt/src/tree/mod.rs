//! The file tree: the Kleppmann et al. (2021) move operation over
//! [`TreeEvent`]s.

mod moveop;

#[cfg(feature = "testkit")]
pub(crate) use moveop::with_listed;
pub use moveop::{MoveTree, TreeLoad};

use crate::{ReplayError, causal_order};
use deve_model::{NodeId, TreeEvent};
use std::collections::BTreeMap;

/// Where one node currently sits.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TreeEntry {
    /// The node's parent ([`NodeId::ROOT`], [`NodeId::TRASH`] or a node).
    pub parent: NodeId,
    /// The node's name under that parent.
    pub name: String,
}

/// A tree replica that accepts events in any causal order.
pub trait TreeReplica: Default {
    /// Applies one event.
    ///
    /// Precondition: every op in `event.parents` has been applied.
    /// On `Err` the replica is unchanged.
    fn apply(&mut self, event: &TreeEvent) -> Result<(), ReplayError>;

    /// Every node that is currently placed, with its position. A node can
    /// leave this map when an undo filters out the moves that place it
    /// (`docs/work/1b-undo.md` §4), or, once undo is in play, when a late
    /// move makes a later-timestamped move skip as a cycle. Reserved nodes
    /// are not listed.
    fn nodes(&self) -> BTreeMap<NodeId, TreeEntry>;

    /// Every undone move, ascending by op ID (undo spec U9).
    fn undone(&self) -> Vec<crate::UndoneOp>;

    /// Every applied tree control op, ascending by op ID (undo spec U9).
    fn control(&self) -> Vec<crate::ControlState>;
}

/// Builds a replica from an unordered event set by applying the events in
/// [`causal_order`].
pub fn replay<R: TreeReplica>(events: &[TreeEvent]) -> Result<R, ReplayError> {
    let mut replica = R::default();
    for event in causal_order(events)? {
        replica.apply(event)?;
    }
    Ok(replica)
}
