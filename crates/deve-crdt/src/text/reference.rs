//! FugueMax reference interpreter (work item W1, `docs/work/1a.md`).
//!
//! Written for obviousness, not speed: it is the oracle the optimized
//! replay is compared against.

use super::{TextReplica, VisibleChar};
use crate::ReplayError;
use deve_model::TextEvent;

/// The reference text replica. Not implemented yet (W1).
#[derive(Default, Debug)]
pub struct ReferenceText;

impl TextReplica for ReferenceText {
    fn apply(&mut self, _event: &TextEvent) -> Result<(), ReplayError> {
        todo!("W1: FugueMax reference interpreter")
    }

    fn visible(&self) -> Vec<VisibleChar> {
        todo!("W1: FugueMax reference interpreter")
    }
}
