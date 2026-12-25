//! Undo and redo share one decision cut and one grant. Nothing in a
//! preview observes the trial or becomes a cache entry.
use super::{
    Context, Decision, Plan, Recipe, auth::Selection, base, document, graph::Graph, refuse, tree,
};
use crate::version::{ViewTarget, visible_header};
use deve_ledger::{
    Level,
    store::{AdmittedKind, CommandCut, Prepared, ReplayError, Result, StoreError, codec::Detail},
};
use deve_model::{
    ActorId, Frontier, IntentKey, Op, OpId, Payload, Target, code::Code, request::CommandBase,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(crate) enum Action<'a> {
    Undo(IntentKey),
    Redo(&'a BTreeSet<OpId>),
}

// ViewTarget order is both build order and S1's raw DAG order.
type Targets = BTreeMap<ViewTarget, Payload>;

impl Action<'_> {
    fn targets(
        self,
        cut: &CommandCut<'_>,
        base: &CommandBase,
        author: ActorId,
        included: &mut impl FnMut(OpId) -> Result<bool>,
    ) -> Result<std::result::Result<(Targets, Level), Code>> {
        let mut dags = Targets::new();
        let mut level = Level::UndoOwn;
        match self {
            Self::Undo(target) => {
                cut.intents(target.author, target.intent, |dag, id| {
                    let Some(dag) = ViewTarget::from_target(dag) else {
                        return Ok(true);
                    };
                    let header = cut
                        .header(id)?
                        .ok_or(StoreError::StoreCorrupt("missing intent member"))?;
                    if matches!(
                        header.kind,
                        AdmittedKind::Insert | AdmittedKind::Delete | AdmittedKind::Move
                    ) && visible_header(&header, base.branch)
                        && included(id)?
                    {
                        dags.insert(dag, Payload::Undo { target });
                        return Ok(true);
                    }
                    Ok(false)
                })?;
                if dags.is_empty() {
                    return Ok(Err(Code::EmptyUndo));
                }
                if target.author != author {
                    level = Level::UndoAny;
                }
            }
            Self::Redo(ids) => {
                if ids.is_empty() {
                    return Ok(Err(Code::InvalidRevert));
                }
                for &id in ids {
                    let Some(header) = cut.header(id)? else {
                        return Ok(Err(Code::InvalidRevert));
                    };
                    if header.kind != AdmittedKind::Undo
                        || !visible_header(&header, base.branch)
                        || !included(id)?
                    {
                        return Ok(Err(Code::InvalidRevert));
                    }
                    let dag = ViewTarget::from_target(header.target)
                        .ok_or(StoreError::StoreCorrupt("undo scope"))?;
                    let (required, writer) = cut
                        .control_level(id)?
                        .ok_or(StoreError::StoreCorrupt("missing undo level"))?;
                    let edge = if writer == author {
                        required
                    } else {
                        Level::UndoAny
                    };
                    level = level.max(edge);
                    let Payload::Revert { targets } =
                        dags.entry(dag).or_insert_with(|| Payload::Revert {
                            targets: Vec::new(),
                        })
                    else {
                        unreachable!("redo builds only reverts")
                    };
                    targets.push(id);
                }
            }
        }
        Ok(Ok((dags, level)))
    }
}

fn witnesses(dag: ViewTarget, grant: OpId) -> Frontier {
    match dag {
        ViewTarget::Tree => [grant].into(),
        ViewTarget::Doc(doc) => [grant, OpId(doc.0)].into(),
    }
}

struct Preview {
    id: OpId,
    current: Frontier,
}

impl<'a> Context<'a, '_, '_> {
    pub(super) fn control(self, base: &CommandBase, action: Action<'_>) -> Result<Decision<'a>> {
        let cut = self.cut;
        let mut included = cut.control_membership_l(&base.base, self.call.limits.probes);
        let (targets, level) = match action.targets(cut, base, self.call.author, &mut included)? {
            Ok(found) => found,
            Err(code) => return Ok(refuse(code, Detail::None)),
        };
        let grant = match self.signing(base.branch, level.cap())? {
            Selection::Continue(id) => id,
            Selection::Break(answer) => return Ok(answer),
        };
        let mut ops = Vec::with_capacity(targets.len());
        let mut previews = Vec::with_capacity(targets.len());
        // Distinct DAGs: no control depends on another body of this request.
        let mut graph = Graph::default();
        for (dag, payload) in targets {
            let current = cut.heads(dag.target(), base.branch)?;
            let parents = base::parents(cut, &current, &mut included)?;
            let auth_deps = graph.auth_deps(cut, &parents, &witnesses(dag, grant))?;
            let op = self.op(base, dag.target(), grant, parents, auth_deps, payload);
            let id = match graph.build_bounded(cut, &op, false, self.call.limits.body)? {
                Ok(id) => id,
                Err(detail) => return Ok(refuse(Code::BaseNotRepresentable, detail)),
            };
            previews.push(Preview { id, current });
            ops.push(op);
        }
        let mut flags = Vec::with_capacity(ops.len());
        let start = usize::from(ops[0].target == Target::Tree);
        match self.tree_preview(base, &ops, &previews, start, &mut included)? {
            Ok(changed) if start == 1 => flags.push((Target::Tree, changed)),
            Ok(_) => {}
            Err(answer) => return Ok(answer),
        }
        drop(included);
        for (op, preview) in ops[start..].iter().zip(&previews[start..]) {
            flags.push((op.target, self.text_preview(op, preview)?));
        }
        Ok(Prepared::Plan {
            plan: Plan {
                signer: self.call.signer,
                recipe: Recipe::Ops(ops.into_boxed_slice()),
            },
            detail: Detail::VisibleChanged(flags).into(),
        })
    }

    fn tree_preview(
        &self,
        base: &CommandBase,
        ops: &[Op],
        previews: &[Preview],
        start: usize,
        included: &mut impl FnMut(OpId) -> Result<bool>,
    ) -> Result<std::result::Result<bool, Decision<'static>>> {
        let cut = self.cut;
        let heads = if start == 1 {
            &previews[0].current
        } else {
            &cut.heads(Target::Tree, base.branch)?
        };
        let warm = self.views.current_tree(base.branch, heads);
        let mut private;
        let read_only;
        let previous;
        let before: &dyn tree::Placements;
        let mut after = None;
        let mut changed = false;
        if start == 1 && cut.header(previews[0].id)?.is_none() {
            private = match warm {
                Some(t) => t.clone(),
                None => tree::tree(cut, heads, base.branch)?,
            };
            let preview = cut.preview_tree_reporting(&mut private, previews[0].id, &ops[0])?;
            if let Some(old) = previewed(preview)? {
                changed = !old.is_empty();
                previous = tree::BeforePreview {
                    old,
                    current: &private,
                };
                before = &previous;
                after = Some(&private);
            } else {
                before = &private;
            }
        } else {
            // Read only, so the cache may keep it.
            read_only = self.current_tree(base.branch, heads)?;
            before = &*read_only;
        }

        let mut old_paths = HashMap::new();
        let mut new_paths = HashMap::new();
        for (op, preview) in ops[start..].iter().zip(&previews[start..]) {
            let Target::Doc(doc) = op.target else {
                unreachable!()
            };
            if let Some(broken) = tree::path(before, doc, Some(&mut old_paths))
                && after.is_none_or(|t| tree::path(t, doc, Some(&mut new_paths)).is_some())
            {
                // Either frontier reads B's tree. Prefer the narrower input
                // for both the member pass and the fallback.
                let mut known = match start {
                    1 => ops[0].parents.clone(),
                    _ => base::parents(cut, heads, included)?,
                };
                if base.base.len() < known.len() {
                    known = base.base.clone();
                }
                let state = document::Heads {
                    doc,
                    base,
                    known,
                    text: preview.current.clone(),
                    tree: heads.clone(),
                };
                return Ok(Err(state.dead(cut, before, broken)?));
            }
        }
        Ok(Ok(changed))
    }

    fn text_preview(&self, op: &Op, preview: &Preview) -> Result<bool> {
        let Target::Doc(doc) = op.target else {
            unreachable!()
        };
        if self.cut.header(preview.id)?.is_some() {
            return Ok(false);
        }
        let heads = &preview.current;
        let warm = self.views.current_text(doc, op.branch, heads);
        let mut after = match warm {
            Some(t) => t.clone(),
            None => self
                .cut
                .text_view(doc, heads, op.branch)?
                .ok_or(StoreError::StoreCorrupt("missing control view"))?,
        };
        let old = warm
            .is_none()
            .then(|| document::maximal_runs(after.visible_runs()).collect::<Vec<_>>());
        if previewed(self.cut.preview_text(&mut after, preview.id, op)?)?.is_none() {
            return Ok(false);
        }
        let now = document::maximal_runs(after.visible_runs());
        Ok(match warm {
            Some(t) => document::maximal_runs(t.visible_runs()).ne(now),
            None => old.expect("cold runs").into_iter().ne(now),
        })
    }
}

// A capacity hold is decided by the signed trial, not the preview.
fn previewed<T>(result: std::result::Result<T, ReplayError>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(ReplayError::CapacityExceeded(_)) => Ok(None),
        Err(_) => Err(StoreError::StoreCorrupt("invalid control preview")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::NodeId;

    #[test]
    fn document_witnesses_before_minimization() {
        // B5 rule 3 makes omission unobservable after minimization: a
        // document control always has a parent that covers its creation.
        let grant = OpId::from_u64(1);
        let create = OpId::from_u64(2);
        assert_eq!(witnesses(ViewTarget::Tree, grant), [grant].into());
        assert_eq!(
            witnesses(ViewTarget::Doc(NodeId(create.0)), grant),
            [create, grant].into()
        );
    }

    #[test]
    fn capacity_defers_other_errors_stop() {
        let id = OpId::from_u64(1);
        assert!(
            previewed::<()>(Err(ReplayError::CapacityExceeded(id)))
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            previewed::<()>(Err(ReplayError::DuplicateEvent(id))),
            Err(StoreError::StoreCorrupt(_))
        ));
    }

    #[test]
    fn fragmentation_alone_is_invisible() {
        let a = OpId::from_u64(1);
        let b = OpId::from_u64(2);
        let visible = |pieces: &[(OpId, u32, u32)]| {
            document::maximal_runs(pieces.iter().copied()).collect::<Vec<_>>()
        };
        let before = visible(&[(a, 0, 3), (b, 0, 1)]);
        assert_eq!(
            before,
            visible(&[(a, 0, 1), (a, 1, 1), (a, 2, 1), (b, 0, 1)])
        );
        assert_ne!(before, visible(&[(a, 0, 1), (a, 2, 2), (b, 0, 1)]));
        assert_ne!(before, visible(&[(b, 0, 3), (a, 0, 1)]));
    }
}
