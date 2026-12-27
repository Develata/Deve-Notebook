//! The user's edits that are not in the host's text, each made on the text of
//! the one before it.

use crate::host::{Action, EditId, StepId, Swap, Words};
use crate::{Changes, First, Pos, Text, rebase};

/// Why joining, carrying and applying the chain cannot fail: each edit is for
/// the text that the one before it leaves, and the editor takes in nothing that
/// would make one of these texts too long.
pub(crate) const FITS: &str = "each edit fits the text before it";

/// One request to change the document.
#[derive(Clone, Debug)]
pub(crate) struct Edit {
    pub id: EditId,
    pub step: StepId,
    pub work: Work,
    /// It does not grow any more. A draft can be on it.
    pub closed: bool,
    /// The host has it or had it, and has not said what became of it.
    pub sent: bool,
    /// Its text came out of an edit without an answer.
    pub perhaps: bool,
    /// It was typed behind a text that is not below it any more, and that can be
    /// in what the host has said and does not show yet. Until that shows, it goes
    /// behind everything that comes into its gap.
    pub behind: bool,
    /// What it does, for a draft.
    pub words: Words,
}

#[derive(Clone, Debug)]
pub(crate) enum Work {
    Text(Changes),
    /// Takes back this step.
    Undo(StepId),
    /// Takes back the undo of `step` that was the step `undo`.
    Redo {
        step: StepId,
        undo: StepId,
    },
}

impl Edit {
    /// What it does on screen. Undos and redos show nothing before the host
    /// has done them.
    pub fn changes(&self) -> Option<&Changes> {
        match &self.work {
            Work::Text(changes) => Some(changes),
            Work::Undo(_) | Work::Redo { .. } => None,
        }
    }

    /// Others have done all of it already.
    pub fn is_done(&self) -> bool {
        self.changes().is_some_and(Changes::is_identity)
    }

    pub fn may_be_there(&self) -> bool {
        self.sent || self.perhaps
    }

    pub fn action(&self) -> Action {
        match &self.work {
            Work::Text(changes) => Action::Splices(changes.splices()),
            Work::Undo(step) => Action::Undo(*step),
            Work::Redo { undo, .. } => Action::Redo(*undo),
        }
    }
}

/// All the edits as one change of a text of `len` scalars.
pub(crate) fn joined<'a>(len: u32, edits: impl IntoIterator<Item = &'a Edit>) -> Changes {
    let changes = edits.into_iter().filter_map(Edit::changes);
    let mut all: Vec<_> = changes.cloned().collect();
    // Always two neighbours, so that no text is copied once for each edit.
    while all.len() > 1 {
        let pairs = all.chunks(2).map(|pair| match pair {
            [one, two] => one.then(two).expect(FITS),
            _ => pair[0].clone(),
        });
        all = pairs.collect();
    }
    all.pop().unwrap_or_else(|| Changes::identity(len))
}

/// Carries edits over a step of the text under the first one. Returns the step
/// of the text behind the last one. `first` is for those that may be in the
/// document.
pub(crate) fn carry<'a>(
    edits: impl IntoIterator<Item = &'a mut Edit>,
    mut step: Changes,
    first: First,
) -> Changes {
    for edit in edits {
        let first = match (edit.behind, edit.may_be_there()) {
            (true, _) => First::Step,
            (false, true) => first,
            (false, false) => First::Queued,
        };
        if let Work::Text(changes) = &mut edit.work {
            let rebased = rebase(changes, &step, first).expect(FITS);
            (*changes, step) = (rebased.queued, rebased.step);
        }
    }
    step
}

/// What a change does, in the letters of the text it was made on.
pub(crate) fn words(changes: &Changes, before: &Text) -> Words {
    let swaps = changes.hunks().map(|hunk| {
        let gone = before.chunks(hunk.at..Pos(hunk.at.0 + hunk.deleted));
        Swap {
            gone: gone.expect(FITS).collect(),
            come: hunk.inserted.to_owned(),
        }
    });
    swaps.collect()
}
