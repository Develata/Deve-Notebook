//! Resolve both views and decide the entire edit at the writer cut.
mod build;
mod compare;
mod detail;
#[cfg(test)]
mod tests;

use super::{Context, Decision, auth::Selection, refuse, tree};
use crate::{
    diff::{self, BaseText},
    version::visible_header,
};
pub(in crate::command) use build::Build;
use compare::Changes;
use deve_ledger::store::{
    CommandCut, Prepared, Result, StoreError, TextView,
    codec::{BaseConflict, Conflict, Detail, TreePositions},
};
use deve_model::{
    Caps, DocId, Frontier, NodeId, NodeKind, Target,
    code::Code,
    request::{CommandBase, EditInput},
};
use std::collections::HashSet;

struct Base<'a> {
    text: &'a TextView,
    len: u32,
}

impl BaseText for Base<'_> {
    fn len(&self) -> u32 {
        self.len
    }
    fn scalars_from(&self, start: u32) -> impl Iterator<Item = char> + '_ {
        self.text
            .visible_runs()
            .flat_map(|(id, offset, len)| {
                self.text
                    .text_of(id, offset, len)
                    .into_iter()
                    .flat_map(|(_, chars)| chars)
            })
            .skip(start as usize)
    }
}

// The insertion borrows the request, including after a whole-draft slide.
#[derive(Clone, Copy)]
struct Change<'a> {
    index: u32,
    pos: u32,
    end: u32,
    last: u32,
    text: &'a str,
}

impl Change<'_> {
    fn width(self) -> u32 {
        self.end - self.pos
    }
    fn slide_end(self) -> u32 {
        self.last + self.width()
    }
}

fn normalize<'a>(
    base: &Base<'_>,
    input: &'a EditInput<'a>,
    limits: Option<diff::DiffLimits>,
) -> std::result::Result<Vec<Change<'a>>, diff::DiffDefect> {
    match input {
        EditInput::Splices(list) => Ok(list
            .iter()
            .enumerate()
            .filter(|(_, s)| s.len != 0 || !s.text.is_empty())
            .map(|(i, s)| Change {
                index: i as u32,
                pos: s.pos,
                end: s.pos + s.len,
                last: s.pos,
                text: s.text,
            })
            .collect()),
        EditInput::Whole(draft) => {
            let result = diff::diff_v1(base, draft, limits.expect("field check enabled whole"))?;
            let mut chars = draft.chars();
            let mut at = 0;
            let mut changes = Vec::with_capacity(result.hunks.len());
            for (i, (h, range)) in result.hunks.into_iter().zip(result.ranges).enumerate() {
                // Replay has already proved ordered, in-bounds draft offsets.
                chars
                    .by_ref()
                    .take((h.ins.start - at) as usize)
                    .for_each(drop);
                let tail = chars.as_str();
                chars.by_ref().take(h.ins.len()).for_each(drop);
                let text = &tail[..tail.len() - chars.as_str().len()];
                at = h.ins.end;
                changes.push(Change {
                    index: i as u32,
                    pos: h.pos,
                    end: h.pos + h.del,
                    last: range.map_or(h.pos, |r| r.1),
                    text,
                });
            }
            Ok(changes)
        }
    }
}

struct Heads<'a> {
    doc: DocId,
    base: &'a CommandBase,
    text: Frontier,
    tree: Frontier,
}

impl Heads<'_> {
    fn conflict(&self, cut: &CommandCut<'_>, conflict: Conflict) -> Result<BaseConflict> {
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

    // Every visible parent stays on this DAG and branch. Walk *both* kinds
    // of edges, even across invisible ops, but remove only direct R parents
    // of visible ops. No commit history or unrelated descendants are read.
    fn parents(&self, cut: &CommandCut<'_>) -> Result<Frontier> {
        let mut seen = HashSet::new();
        let mut below = HashSet::new();
        let mut candidates = Vec::new();
        let mut stack: Vec<_> = self.base.base.iter().copied().collect();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let op = cut
                .op(id)?
                .ok_or(StoreError::StoreCorrupt("missing edit dependency"))?;
            if op.target == Target::Doc(self.doc)
                && (op.branch == deve_model::BranchId::MAIN || op.branch == self.base.branch)
            {
                candidates.push(id);
                below.extend(op.parents.iter().copied());
            }
            stack.extend(op.parents.iter().chain(op.auth_deps.iter()).copied());
        }
        Ok(candidates
            .into_iter()
            .filter(|id| !below.contains(id))
            .collect())
    }

    fn current_in_base(&self, cut: &CommandCut<'_>) -> Result<bool> {
        'head: for &id in self.text.iter() {
            if self.base.base.contains(&id) {
                continue;
            }
            for &head in self.base.base.iter() {
                if cut.covers_l(head, id)? == Some(true) {
                    continue 'head;
                }
            }
            return Ok(false);
        }
        Ok(true)
    }
}

impl<'a> Context<'a, '_, '_> {
    pub(super) fn edit(
        self,
        doc: DocId,
        base: &'a CommandBase,
        merge: bool,
        input: &'a EditInput<'a>,
        defect: &mut Option<diff::DiffDefect>,
    ) -> Result<Decision<'a>> {
        let branch = base.branch;
        let cut = self.cut;
        for &id in base.base.iter() {
            if !cut.header(id)?.is_some_and(|h| visible_header(&h, branch)) {
                return Ok(refuse(Code::UnknownBase, Detail::None));
            }
        }
        let heads = Heads {
            doc,
            base,
            text: cut.heads(Target::Doc(doc), branch)?,
            tree: cut.heads(Target::Tree, branch)?,
        };
        let cold_tree;
        let current = if let Some(t) = self.views.current_tree(branch, &heads.tree) {
            t
        } else {
            cold_tree = tree::tree(cut, &heads.tree, branch)?;
            &cold_tree
        };
        let tree_error = |reason, broken| {
            let before = tree::tree(cut, &base.base, branch)?;
            if reason == Code::TargetTrashed && tree::broken_path(&before, doc).is_none() {
                let conflict = heads.conflict(cut, Conflict::MovedToTrash(broken))?;
                return Ok(refuse(
                    Code::BaseConflictMovedToTrash,
                    Detail::BaseConflict(conflict),
                ));
            }
            let mut nodes = vec![doc, broken];
            nodes.sort_unstable();
            nodes.dedup();
            Ok(refuse(
                reason,
                Detail::TreePositions(
                    nodes
                        .into_iter()
                        .map(|node| TreePositions {
                            node,
                            base: tree::position(&before, node),
                            current: tree::position(current, node),
                        })
                        .collect(),
                ),
            ))
        };
        if tree::in_base(cut, base, doc)? != Some(NodeKind::Doc) {
            return tree_error(Code::NodeNotInBase, doc);
        }
        // B is contained in C. Covering all current R heads proves
        // equality on this target alone, even for a multi-DAG base.
        let same = heads.current_in_base(cut)?;
        let live = self.views.current_text(doc, branch, &heads.text);
        let load = |frontier| {
            cut.text_view(doc, frontier, branch)?
                .ok_or(StoreError::StoreCorrupt("missing edit view"))
        };
        let cold;
        let text = if let Some(view) = live.filter(|_| same) {
            view
        } else {
            cold = load(&base.base)?;
            &cold
        };
        let before = Base {
            text,
            len: text.visible_runs().map(|(_, _, len)| len).sum(),
        };
        #[cfg(test)]
        let before = Base {
            len: before.len + u32::from(tests::BAD_LENGTH.get()),
            ..before
        };
        if let EditInput::Splices(list) = input
            && list
                .iter()
                .any(|s| s.pos.checked_add(s.len).is_none_or(|end| end > before.len))
        {
            return Ok(refuse(Code::OutOfRange, Detail::None));
        }
        if let Some(node) = tree::broken_path(current, doc) {
            return tree_error(
                if current
                    .node(node)
                    .is_some_and(|e| e.parent == NodeId::TRASH)
                {
                    Code::TargetTrashed
                } else {
                    Code::TargetUnplaced
                },
                node,
            );
        }
        let edits = match normalize(&before, input, self.call.limits.diff) {
            Ok(edits) => edits,
            Err(error) => {
                // A store Err would stop the writer. Use the store's abort-only
                // branch and replace its private result before leaving Engine.
                *defect = Some(error);
                return Ok(Prepared::Unrecorded(Code::ClockUnavailable));
            }
        };
        let changes = if same || edits.is_empty() {
            Changes::clean(edits)
        } else {
            let tip;
            let now = if let Some(view) = live {
                view
            } else {
                tip = load(&heads.text)?;
                &tip
            };
            Changes::compare(edits, text, now, merge)?
        };
        if let Some(code) = changes.refusal() {
            let fields = heads.conflict(
                cut,
                Conflict::Ranges {
                    splices: vec![],
                    hunks: vec![],
                },
            )?;
            return Ok(Prepared::Refused {
                code,
                detail: changes.conflict(fields),
            });
        }
        let grant = match self.select(branch, Caps::TEXT)? {
            Selection::Grant(id) => id,
            Selection::ClockUnavailable => return Ok(Prepared::Unrecorded(Code::ClockUnavailable)),
            Selection::Refused(code, reason, candidates) => {
                return Ok(refuse(code, Detail::SigningRefused { reason, candidates }));
            }
        };
        if changes.edits.is_empty() {
            return Ok(Prepared::AlreadyAchieved);
        }
        let parents = if same {
            heads.text
        } else {
            heads.parents(cut)?
        };
        Build::prepare(&self, doc, base, grant, parents, changes)
    }
}
