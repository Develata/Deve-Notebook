//! One deterministic cursor for unsigned preparation and both writer passes.
//! Retain borrowed insertions, one gap choice per splice and the initial
//! envelope. Neither intermediate bodies nor chunk IDs accumulate.
use super::{Change, compare::Changes};
use crate::command::{Decision, Plan, Recipe, Signing, graph::Graph, refuse};
use deve_ledger::store::{CommandCut, Prepared, Result, StoreError, codec::Detail};
use deve_model::{DocId, Frontier, Op, OpId, Payload, Target, code::Code};
use std::{cell::RefCell, rc::Rc};

/// Whether a splice's `pos` plus the characters that it inserts is at or past
/// `u32::MAX`. Below that every position of its chain fits `u32`, at a gap one
/// past `pos` too. It guards positions only: what a replica holds is B5's to
/// judge.
fn past_the_position_guard(pos: u32, text: &str) -> bool {
    u64::from(pos) + text.chars().count() as u64 >= u64::from(u32::MAX)
}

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
        cut: &CommandCut<'_>,
        by: Signing<'a>,
        doc: DocId,
        parents: Frontier,
        changes: Changes<'a>,
        body: usize,
        max_ops: usize,
    ) -> Result<Decision<'a>> {
        // A plain refusal, whatever the splices' order: a position that leaves
        // `u32` would stop the writer.
        if changes
            .edits
            .iter()
            .any(|e| past_the_position_guard(e.pos, e.text))
        {
            return Ok(refuse(Code::CapacityExceeded, Detail::None));
        }
        let mut graph = Graph::default();
        let witnesses = [by.grant, OpId(doc.0)].into();
        let auth_deps = graph.auth_deps(cut, &parents, &witnesses)?;
        let initial = by.op(
            Target::Doc(doc),
            parents,
            auth_deps,
            Payload::Insert {
                pos: 0,
                text: String::new(),
            },
        );
        let right = changes
            .edits
            .iter()
            .map(|&e| changes.delta.gap(e) != e.pos)
            .collect();
        let mut plan = Self {
            edits: changes.edits.clone(),
            right,
            initial,
            limit: body,
            count: 0,
            cursor: RefCell::default(),
        };
        let detail = changes.success();
        let mut cursor = Cursor::start(&plan);
        while cursor.remaining > 0 {
            // Refused whole, before the first signature. At the host's 1 MiB a
            // body only the first two ops can be too wide (G9): a later one has
            // at most two parents and no `auth_deps`. So stopping here hides no
            // earlier refusal.
            if cursor.index == max_ops {
                return Ok(refuse(Code::TooManyChanges, Detail::None));
            }
            let op = cursor.next(&plan)?;
            let id = match graph.build_bounded(cut, &op, true, plan.limit)? {
                Ok(id) => id,
                Err(too_wide) => return Ok(refuse(Code::BaseNotRepresentable, too_wide)),
            };
            cursor.advance(&plan, id);
            graph.advance_text(&cursor.parents, cursor.delete, &witnesses);
        }
        plan.count = cursor.index;
        *plan.cursor.get_mut() = cursor;
        Ok(Prepared::Plan {
            plan: Plan {
                signer: by.signer,
                recipe: Recipe::Edit(Box::new(plan)),
            },
            detail,
        })
    }

    /// Before the signing passes, the dry run has just ended. A
    /// replacement can finish with two concurrent heads.
    pub(super) fn planned_heads(&self) -> Frontier {
        self.cursor.borrow().parents.clone()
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
        cursor.next(self)
    }

    pub(in crate::command) fn advance(&self, id: OpId) {
        self.cursor.borrow_mut().advance(self, id);
    }
}

#[cfg(test)]
mod tests {
    use super::past_the_position_guard as past;

    /// No test can build a base of four billion characters.
    #[test]
    fn the_position_guard_is_on_pos_plus_the_characters_inserted() {
        assert!(!past(u32::MAX - 2, "a"));
        assert!(past(u32::MAX - 1, "a"));
        assert!(past(u32::MAX - 2, "🙂b"));
        // One character of four bytes.
        assert!(!past(u32::MAX - 2, "🙂"));
        assert!(!past(0, ""));
    }
}
