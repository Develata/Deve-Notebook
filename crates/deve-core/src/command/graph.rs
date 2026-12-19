//! L reachability during the unsigned pass. Only the dependency edges of
//! earlier bodies survive until the end of preparation.

use deve_ledger::store::{CommandCut, Result, StoreError, codec::Detail};
use deve_ledger::{MAX_BODY_LEN, encode, op_id};
use deve_model::{Frontier, Op, OpId};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct Graph {
    built: HashMap<OpId, Box<[OpId]>>,
}

impl Graph {
    pub(crate) fn covers_l(&self, cut: &CommandCut<'_>, head: OpId, id: OpId) -> Result<bool> {
        let Some(edges) = self.built.get(&head) else {
            return Ok(cut.covers_l(head, id)? == Some(true));
        };
        if edges.contains(&id) {
            return Ok(true);
        }
        let mut stack = vec![head];
        let mut seen = HashSet::new();
        while let Some(next) = stack.pop() {
            if next == id {
                return Ok(true);
            }
            if let Some(edges) = self.built.get(&next) {
                if seen.insert(next) {
                    stack.extend_from_slice(edges);
                }
            } else if cut.covers_l(next, id)? == Some(true) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn auth_deps(
        &self,
        cut: &CommandCut<'_>,
        parents: &Frontier,
        witnesses: &Frontier,
    ) -> Result<Frontier> {
        // A witness covered by a discarded witness is transitively covered too.
        let mut remaining = Vec::new();
        'witness: for &id in witnesses.iter() {
            for &head in parents.iter().chain(witnesses.iter().filter(|&&w| w != id)) {
                if self.covers_l(cut, head, id)? {
                    continue 'witness;
                }
            }
            remaining.push(id);
        }
        Ok(remaining.into_iter().collect())
    }

    /// Check the actual bytes before signing. Retain only dependencies that
    /// a later occurrence could traverse, never payloads or signatures.
    pub(crate) fn build(
        &mut self,
        cut: &CommandCut<'_>,
        op: &Op,
        has_next: bool,
    ) -> Result<std::result::Result<OpId, Detail>> {
        self.build_bounded(cut, op, has_next, MAX_BODY_LEN)
    }

    pub(crate) fn build_bounded(
        &mut self,
        cut: &CommandCut<'_>,
        op: &Op,
        has_next: bool,
        limit: usize,
    ) -> Result<std::result::Result<OpId, Detail>> {
        let body = encode(op);
        if body.len() > limit {
            return Ok(Err(Detail::BaseNotRepresentable {
                dag: op.target,
                exact_parent_count: op.parents.len() as u64,
                required_bytes: body.len() as u64,
                limit: limit as u64,
            }));
        }
        let deps = || op.parents.iter().chain(op.auth_deps.iter()).copied();
        for dep in deps() {
            if !self.built.contains_key(&dep) && cut.header(dep)?.is_none() {
                return Err(StoreError::StoreCorrupt("command builder dependency"));
            }
        }
        let id = op_id(&body);
        if has_next {
            self.built.insert(id, deps().collect());
        }
        Ok(Ok(id))
    }

    /// A text chain asks only about its fixed witnesses. Each built op
    /// covers both by construction. Contract its past to these two edges,
    /// retaining only IDs that can still be named as parents.
    pub(crate) fn advance_text(
        &mut self,
        heads: &Frontier,
        delete: Option<OpId>,
        witnesses: &Frontier,
    ) {
        self.built
            .retain(|id, _| heads.contains(id) || Some(*id) == delete);
        for deps in self.built.values_mut() {
            *deps = witnesses.iter().copied().collect();
        }
    }
}
