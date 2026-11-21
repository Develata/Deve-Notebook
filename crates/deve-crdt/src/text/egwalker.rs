//! Eg-walker replay with FugueMax ordering (work item W2, `docs/work/1a.md`).

use super::{TextReplica, VisibleChar};
use crate::ReplayError;
use deve_model::TextEvent;

/// The optimized text replica. Not implemented yet (W2).
#[derive(Default, Debug)]
pub struct EgWalkerText;

impl TextReplica for EgWalkerText {
    fn apply(&mut self, _event: &TextEvent) -> Result<(), ReplayError> {
        todo!("W2: Eg-walker replay")
    }

    fn visible(&self) -> Vec<VisibleChar> {
        todo!("W2: Eg-walker replay")
    }
}
