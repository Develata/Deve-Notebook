//! What can be undone and redone.

use crate::host::StepId;
use std::collections::BTreeMap;

/// The user's steps with text, in their order. An undo takes the last one that
/// is not undone, and a redo the first one that is.
#[derive(Debug, Default)]
pub(super) struct Steps(BTreeMap<StepId, Step>);

#[derive(Debug, Default)]
struct Step {
    /// Something of it is in the document, or may be.
    there: bool,
    /// The step of the undo that took it back.
    undone: Option<StepId>,
}

impl Steps {
    /// A new text. The undone steps cannot be redone any more.
    pub fn begin(&mut self, step: StepId) {
        self.0.retain(|_, step| step.undone.is_none());
        self.0.insert(step, Step::default());
    }

    pub fn to_undo(&self) -> Option<StepId> {
        let mut steps = self.0.iter().rev();
        steps.find_map(|(id, step)| step.undone.is_none().then_some(*id))
    }

    /// The step, and the undo that took it back.
    pub fn to_redo(&self) -> Option<(StepId, StepId)> {
        let mut steps = self.0.iter();
        steps.find_map(|(id, step)| Some((*id, step.undone?)))
    }

    /// Which undo has taken a step back.
    pub fn set(&mut self, step: StepId, undone: Option<StepId>) {
        if let Some(step) = self.0.get_mut(&step) {
            step.undone = undone;
        }
    }

    pub fn is_there(&mut self, step: StepId) {
        if let Some(step) = self.0.get_mut(&step) {
            step.there = true;
        }
    }

    pub fn has(&self, step: StepId) -> bool {
        self.0.contains_key(&step)
    }

    pub fn forget(&mut self, step: StepId) {
        self.0.remove(&step);
    }

    /// Forgets the steps of which nothing is in the document and nothing waits.
    pub fn keep(&mut self, waits: impl Fn(StepId) -> bool) {
        self.0.retain(|id, step| step.there || waits(*id));
    }
}
