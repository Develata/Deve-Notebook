//! One deterministic cursor for unsigned preparation and both writer passes.
//! Retain borrowed insertions, one gap choice per splice and the initial
//! envelope. Neither intermediate bodies nor chunk IDs accumulate.
use super::{Change, compare::Changes};
use crate::command::{Context, Decision, Plan, Recipe, graph::Graph, refuse};
use deve_ledger::{
    RULES_V1, encode, op_id,
    store::{Prepared, Result, StoreError},
};
use deve_model::{DocId, Frontier, Op, OpId, Payload, Target, code::Code, request::CommandBase};
use std::{cell::RefCell, rc::Rc};

pub(in crate::command) struct Build<'a> {
    edits: Rc<Vec<Change<'a>>>,
    right: Vec<bool>,
    initial: Op,
    limit: usize,
    pub(in crate::command) count: usize,
    cursor: RefCell<Cursor>,
}

#[derive(Default)]
struct Cursor {
    index: usize,
    remaining: usize,
    parents: Frontier,
    delete: Option<OpId>,
    bytes: usize,
    scalars: u32,
    inherited: bool,
}

impl Cursor {
    fn start(plan: &Build<'_>) -> Self {
        Self {
            remaining: plan.edits.len(),
            parents: plan.initial.parents.clone(),
            ..Self::default()
        }
    }

    fn next(&mut self, plan: &Build<'_>) -> Result<Op> {
        let i = self
            .remaining
            .checked_sub(1)
            .ok_or(StoreError::StoreCorrupt("edit plan exhausted"))?;
        let e = plan.edits[i];
        // Every later frontier contains a built parent that already
        // covers both witnesses. A replace's siblings share the same H.
        let auth_deps = if self.inherited {
            Frontier::root()
        } else {
            plan.initial.auth_deps.clone()
        };
        let payload = if e.width() > 0 && self.delete.is_none() {
            Payload::Delete {
                pos: e.pos,
                len: e.width(),
            }
        } else {
            let pos = e.pos + u32::from(plan.right[i]);
            let tail = &e.text[self.bytes..];
            let envelope = 213 + 32 * (self.parents.len() + auth_deps.len());
            let fits = tail.floor_char_boundary(plan.limit.saturating_sub(envelope));
            // Feed the actual first scalar to the encoded G9 check if
            // even that one cannot fit. This fixes required_bytes.
            let n = if fits == 0 {
                tail.ceil_char_boundary(1)
            } else {
                fits
            };
            let text = &tail[..n];
            let pos = pos
                .checked_add(self.scalars)
                .ok_or(StoreError::CounterOverflow)?;
            self.bytes += n;
            self.scalars += text.chars().count() as u32;
            Payload::Insert {
                pos,
                text: text.to_owned(),
            }
        };
        Ok(Op {
            parents: self.parents.clone(),
            auth_deps,
            payload,
            ..plan.initial
        })
    }

    fn advance(&mut self, plan: &Build<'_>, id: OpId) {
        self.index += 1;
        let e = plan.edits[self.remaining - 1];
        if self.bytes == 0 && !e.text.is_empty() {
            self.delete = Some(id);
            return;
        }
        self.inherited = true;
        if self.bytes < e.text.len() {
            self.parents = [id].into();
        } else {
            self.parents = match self.delete.take() {
                Some(delete) => [delete, id].into(),
                None => [id].into(),
            };
            self.remaining -= 1;
            self.bytes = 0;
            self.scalars = 0;
        }
    }
}

impl<'a> Build<'a> {
    pub(super) fn prepare(
        ctx: &Context<'a, '_, '_>,
        doc: DocId,
        base: &CommandBase,
        grant: OpId,
        parents: Frontier,
        changes: Changes<'a>,
    ) -> Result<Decision<'a>> {
        let mut graph = Graph::default();
        let witnesses = [grant, OpId(doc.0)].into();
        let auth_deps = graph.auth_deps(ctx.cut, &parents, &witnesses)?;
        let initial = Op {
            rules: RULES_V1,
            repo: ctx.call.repo,
            target: Target::Doc(doc),
            branch: base.branch,
            signer: ctx.call.session.key,
            author: ctx.call.author,
            grant: Some(grant),
            intent: base.intent,
            parents,
            auth_deps,
            payload: Payload::Insert {
                pos: 0,
                text: String::new(),
            },
        };
        let right = changes
            .edits
            .iter()
            .map(|&e| changes.delta.gap(e) != e.pos)
            .collect();
        let mut plan = Self {
            edits: changes.edits.clone(),
            right,
            initial,
            limit: ctx.call.limits.body,
            count: 0,
            cursor: RefCell::default(),
        };
        let detail = changes.success();
        let mut cursor = Cursor::start(&plan);
        while cursor.remaining > 0 {
            let op = cursor.next(&plan)?;
            if cursor.inherited
                && !graph
                    .auth_deps(ctx.cut, &op.parents, &witnesses)?
                    .is_empty()
            {
                return Err(StoreError::StoreCorrupt("text witness inheritance"));
            }
            let id = match graph.build_bounded(ctx.cut, &op, true, plan.limit)? {
                Ok(id) => id,
                Err(too_wide) => return Ok(refuse(Code::BaseNotRepresentable, too_wide)),
            };
            cursor.advance(&plan, id);
            graph.advance_text(&cursor.parents, cursor.delete, &witnesses);
        }
        plan.count = cursor.index;
        Ok(Prepared::Plan {
            plan: Plan {
                signer: ctx.call.signer,
                recipe: Recipe::Edit(Box::new(plan)),
            },
            detail,
        })
    }

    pub(in crate::command) fn body(&self, index: usize) -> Result<Op> {
        // FramePlan visits indices in order, restarting at zero on each
        // pass. Interior mutability holds only that pass's cursor.
        let mut cursor = self.cursor.borrow_mut();
        if index == 0 {
            *cursor = Cursor::start(self)
        }
        if cursor.index != index {
            return Err(StoreError::StoreCorrupt("edit plan index"));
        }
        let op = cursor.next(self)?;
        cursor.advance(self, op_id(&encode(&op)));
        Ok(op)
    }
}
