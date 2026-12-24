//! What can be undone and redone.

use crate::edit::Work;
use crate::host::StepId;
use std::collections::BTreeMap;

/// The user's steps with text, in their order. An undo takes the last one that
/// is not undone, and a redo the first one that is.
#[derive(Debug, Default)]
pub(super) struct Steps {
    steps: BTreeMap<StepId, Step>,
    /// The last step with text. What was undone before it stays undone.
    last: Option<StepId>,
}

#[derive(Debug, Default)]
struct Step {
    /// Something of it is in the document, or may be.
    there: bool,
    /// The undo that took it back, by the answers.
    undone: Option<StepId>,
    /// The same with what the user has asked for since.
    asked: Option<StepId>,
    /// A redo of it had no answer. So it may be in the document after all.
    perhaps: bool,
}

impl Steps {
    /// A new text. The undone steps cannot be redone any more.
    pub fn begin(&mut self, step: StepId) {
        self.last = Some(step);
        self.end_redos();
        self.steps.insert(step, Step::default());
    }

    pub fn to_undo(&self) -> Option<StepId> {
        let mut steps = self.steps.iter().rev();
        steps.find_map(|(id, step)| step.asked.is_none().then_some(*id))
    }

    /// The step, and the undo that took it back.
    pub fn to_redo(&self) -> Option<(StepId, StepId)> {
        let undo = |step: &Step| step.asked.filter(|undo| Some(*undo) > self.last);
        let mut steps = self.steps.iter();
        steps.find_map(|(id, step)| Some((*id, undo(step)?)))
    }

    /// The user asks for an undo or a redo, under the number `own`.
    pub fn ask(&mut self, own: StepId, work: &Work) {
        if let Some((step, undone)) = self.meant(own, work) {
            step.asked = undone;
        }
    }

    /// The host has done an undo or a redo.
    pub fn done(&mut self, own: StepId, work: &Work) {
        if let Some((step, undone)) = self.meant(own, work) {
            (step.undone, step.perhaps) = (undone, false);
        }
    }

    /// Nobody can say whether the host has done an undo or a redo.
    pub fn lost(&mut self, own: StepId, work: &Work) {
        if let Some((step, undone)) = self.meant(own, work) {
            step.perhaps |= undone.is_none();
        }
    }

    /// The step that an undo or a redo is for, and what undoes it then.
    fn meant(&mut self, own: StepId, work: &Work) -> Option<(&mut Step, Option<StepId>)> {
        let (step, undone) = match work {
            Work::Text(_) => return None,
            Work::Undo(step) => (step, Some(own)),
            Work::Redo { step, .. } => (step, None),
        };
        Some((self.steps.get_mut(step)?, undone))
    }

    pub fn is_there(&mut self, step: StepId) {
        if let Some(step) = self.steps.get_mut(&step) {
            step.there = true;
        }
    }

    pub fn has(&self, step: StepId) -> bool {
        self.steps.contains_key(&step)
    }

    pub fn forget(&mut self, step: StepId) {
        self.steps.remove(&step);
    }

    /// Something pending has gone. Forgets the steps of which nothing is in the
    /// document and nothing waits.
    pub fn review<'a>(
        &mut self,
        waits: &[StepId],
        pending: impl Iterator<Item = (StepId, &'a Work)>,
    ) {
        let steps = &mut self.steps;
        steps.retain(|id, step| step.there || waits.contains(id));
        for step in steps.values_mut() {
            step.asked = step.undone;
        }
        for (own, work) in pending {
            self.ask(own, work);
        }
        self.end_redos();
    }

    /// Forgets the steps that were undone before the last text, unless an undo
    /// or a redo of them still has no answer.
    fn end_redos(&mut self) {
        let last = self.last;
        self.steps.retain(|_, step| {
            let over = step.undone.is_some() && step.undone < last && step.asked == step.undone;
            if over && step.perhaps {
                (step.undone, step.asked, step.perhaps) = (None, None, false);
                return true;
            }
            !over
        });
    }
}
