//! Exact past walks over first-kept dependency frames (P2a, S1 §7).

use super::bytes;
use super::disk::{Key, Rows, Tab, Value};
use super::lifecycle::Versions;
use super::{Result, StoreError};
use crate::rules::{OpHeader, OpKind, Probes};
use crate::{Decoded, Level, State, parse_frame};
use deve_model::{ActorId, Frontier, Grant, NodeKind, Op, OpId, Payload};
use redb::ReadableTable;
use std::borrow::Borrow;
use std::cell::OnceCell;
use std::collections::HashSet;

pub(super) fn dependencies(op: &Op) -> impl Iterator<Item = &OpId> {
    op.parents.iter().chain(op.auth_deps.iter())
}

pub(super) fn decode_kept(versions: &Versions, value: &[u8]) -> Result<Decoded> {
    let frame =
        parse_frame(bytes::payload(value)?).map_err(|_| StoreError::StoreCorrupt("kept frame"))?;
    versions.stored(frame.body)
}

pub(super) struct Context<'a, T> {
    pub(super) rows: &'a Rows<T>,
    versions: &'a Versions,
    id: OpId,
    op: &'a Op,
    ledger: OnceCell<HashSet<OpId>>,
    replay: OnceCell<HashSet<OpId>>,
}

impl<'a, T: ReadableTable<Key, Value>> Context<'a, T> {
    pub(super) fn new(rows: &'a Rows<T>, versions: &'a Versions, id: OpId, op: &'a Op) -> Self {
        Self {
            rows,
            versions,
            id,
            op,
            ledger: OnceCell::new(),
            replay: OnceCell::new(),
        }
    }

    fn admitted(&self, id: &OpId) -> Result<Op> {
        let record = self
            .rows
            .record(id)?
            .filter(|r| r.state == State::Admitted)
            .ok_or(StoreError::StoreCorrupt("admitted dependency"))?;
        let value = self.rows.frame(id, &record)?;
        let decoded = decode_kept(self.versions, value.value())?;
        if decoded.id != *id {
            return Err(StoreError::StoreCorrupt("kept OpId"));
        }
        Ok(decoded.op)
    }

    fn walk(&self, mut work: Vec<OpId>, own_dag: bool) -> Result<HashSet<OpId>> {
        let mut seen = HashSet::new();
        while let Some(id) = work.pop() {
            if seen.insert(id) {
                let op = self.admitted(&id)?;
                work.extend(op.parents.iter().copied());
                if !own_dag {
                    work.extend(op.auth_deps.iter().copied());
                }
            }
        }
        Ok(seen)
    }

    fn past(&self, own_dag: bool) -> Result<&HashSet<OpId>> {
        let cell = if own_dag { &self.replay } else { &self.ledger };
        if let Some(found) = cell.get() {
            return Ok(found);
        }
        let roots = if own_dag {
            self.op.parents.iter().copied().collect()
        } else {
            dependencies(self.op).copied().collect()
        };
        let found = self.walk(roots, own_dag)?;
        Ok(cell.get_or_init(|| found))
    }
}

impl<T: ReadableTable<Key, Value>> Probes for Context<'_, T> {
    type Error = StoreError;

    fn op_state(&self, id: &OpId) -> Result<Option<State>> {
        Ok(self.rows.record(id)?.map(|r| r.state))
    }

    fn header(&self, id: &OpId) -> Result<Option<OpHeader>> {
        Ok(self.rows.record(id)?.map(|r| r.header))
    }

    fn grant(&self, id: &OpId) -> Result<Option<impl Borrow<Grant>>> {
        if !self.header(id)?.is_some_and(|h| h.kind == OpKind::Grant) {
            return Ok(None);
        }
        match self.admitted(id)?.payload {
            Payload::Grant(grant) => Ok(Some(grant)),
            _ => Err(StoreError::StoreCorrupt("grant header")),
        }
    }

    fn in_ledger_past(&self, op: &OpId, id: &OpId) -> Result<bool> {
        debug_assert_eq!(*op, self.id);
        Ok(self.past(false)?.contains(id))
    }

    fn in_replay_past(&self, op: &OpId, id: &OpId) -> Result<bool> {
        debug_assert_eq!(*op, self.id);
        Ok(self.past(true)?.contains(id))
    }

    fn revoked_in_ledger_past(&self, op: &OpId, grant: &OpId) -> Result<bool> {
        debug_assert_eq!(*op, self.id);
        let past = self.past(false)?;
        for row in self.rows[Tab::Revocations].range(grant.0.as_slice()..)? {
            let (key, _) = row?;
            let Some(id) = key.value().strip_prefix(grant.0.as_slice()) else {
                break;
            };
            if past.contains(&OpId(bytes::fixed(id)?)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn retained_control_level(&self, id: &OpId) -> Result<Option<(Level, ActorId)>> {
        self.rows
            .level(id)?
            .map(Some)
            .ok_or(StoreError::StoreCorrupt("missing control level"))
    }

    fn is_antichain(&self, frontier: &Frontier) -> Result<bool> {
        let mut roots = Vec::new();
        for id in frontier.iter() {
            roots.extend(dependencies(&self.admitted(id)?).copied());
        }
        let below = self.walk(roots, false)?;
        Ok(frontier.iter().all(|id| !below.contains(id)))
    }

    fn created_in_replay(&self, op: &OpId, id: &OpId) -> Result<Option<NodeKind>> {
        if self.in_replay_past(op, id)? {
            let header = self
                .header(id)?
                .ok_or(StoreError::StoreCorrupt("replay member"))?;
            Ok(header.creates)
        } else {
            Ok(None)
        }
    }
}
