//! The move operation (work item W3, `docs/work/1a.md`).

use super::{TreeEntry, TreeReplica};
use crate::ReplayError;
use deve_model::{NodeId, TreeEvent};
use std::collections::BTreeMap;

/// The move-op tree replica. Not implemented yet (W3).
#[derive(Default, Debug)]
pub struct MoveTree;

impl TreeReplica for MoveTree {
    fn apply(&mut self, _event: &TreeEvent) -> Result<(), ReplayError> {
        todo!("W3: move operation")
    }

    fn nodes(&self) -> BTreeMap<NodeId, TreeEntry> {
        todo!("W3: move operation")
    }
}
