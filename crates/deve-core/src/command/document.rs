//! Document state at the decision cut (S2 §2.3), shared by edits and controls.
use super::{
    Decision, base, refuse,
    tree::{self, Placements},
};
use deve_ledger::store::{
    CommandCut, Result, StoreError,
    codec::{BaseConflict, Conflict, Detail, Run},
};
use deve_model::{DocId, Frontier, NodeId, OpId, code::Code, request::CommandBase};

pub(super) struct Heads<'a> {
    pub(super) doc: DocId,
    pub(super) base: &'a CommandBase,
    /// B, its maxima or its tree heads: each reads B's tree.
    pub(super) known: Frontier,
    pub(super) text: Frontier,
    pub(super) tree: Frontier,
}

impl Heads<'_> {
    pub(super) fn conflict(
        &self,
        cut: &CommandCut<'_>,
        conflict: Conflict,
    ) -> Result<BaseConflict> {
        let both = self.text.iter().chain(self.tree.iter()).copied().collect();
        let current = cut
            .maximal_l(&both)?
            .ok_or(StoreError::StoreCorrupt("missing current head"))?;
        Ok(BaseConflict {
            doc: self.doc,
            base: self.base.base.iter().copied().collect(),
            current: current.iter().copied().collect(),
            text_heads: self.text.iter().copied().collect(),
            tree_heads: self.tree.iter().copied().collect(),
            conflict,
        })
    }

    pub(super) fn dead(
        &self,
        cut: &CommandCut<'_>,
        current: &dyn Placements,
        broken: NodeId,
    ) -> Result<Decision<'static>> {
        let reason = if current
            .node(broken)
            .is_some_and(|e| e.parent == NodeId::TRASH)
        {
            Code::TargetTrashed
        } else {
            Code::TargetUnplaced
        };
        self.refusal(cut, current, reason, broken)
    }

    pub(super) fn refusal(
        &self,
        cut: &CommandCut<'_>,
        current: &dyn Placements,
        reason: Code,
        broken: NodeId,
    ) -> Result<Decision<'static>> {
        let stale;
        let before: &dyn Placements = if base::covers(&mut cut.frontier_l(&self.known), &self.tree)?
        {
            current
        } else {
            stale = tree::tree(cut, &self.known, self.base.branch)?;
            &stale
        };
        if reason == Code::TargetTrashed && tree::broken_path(before, self.doc).is_none() {
            let conflict = self.conflict(cut, Conflict::MovedToTrash(broken))?;
            return Ok(refuse(
                Code::BaseConflictMovedToTrash,
                Detail::BaseConflict(conflict),
            ));
        }
        Ok(refuse(
            reason,
            tree::positions(before, current, vec![self.doc, broken]),
        ))
    }
}

/// An insertion fixes the scalar and author of each offset permanently.
/// Maximal identity runs thus compare all three fields without copying text.
pub(super) fn maximal_runs(
    runs: impl Iterator<Item = (OpId, u32, u32)>,
) -> impl Iterator<Item = Run> {
    let mut runs = runs.peekable();
    std::iter::from_fn(move || {
        let (op, offset, mut len) = runs.next()?;
        while let Some((_, _, n)) =
            runs.next_if(|&(id, start, _)| id == op && start == offset + len)
        {
            len += n;
        }
        Some(Run { op, offset, len })
    })
}
