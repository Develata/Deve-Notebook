//! Indexed store probes, with P2a frame walks as the testkit oracle.

use super::bytes;
use super::disk::{Key, Rows, Tab, Value};
use super::lifecycle::Versions;
use super::reach::{Index, Query};
use super::settlement::AnchorTimer;
#[cfg(feature = "testkit")]
use super::testkit::{Observations, QueryKind, QueryObservation};
use super::{Result, StoreError};
use crate::rules::{OpHeader, OpKind, Probes};
use crate::{Decoded, Level, State, parse_frame};
use deve_model::{ActorId, Frontier, Grant, NodeKind, Op, OpId, Payload};
use redb::ReadableTable;
use std::borrow::{Borrow, Cow};
use std::cell::Cell;
use std::cell::OnceCell;
#[cfg(feature = "testkit")]
use std::collections::HashSet;

pub(super) fn dependencies(op: &Op) -> impl Iterator<Item = &OpId> {
    op.parents.iter().chain(op.auth_deps.iter())
}

pub(super) fn decode_kept(versions: &Versions, value: &[u8]) -> Result<Decoded> {
    versions.stored(kept_body(value)?)
}

pub(super) fn kept_body(value: &[u8]) -> Result<&[u8]> {
    let frame =
        parse_frame(bytes::payload(value)?).map_err(|_| StoreError::StoreCorrupt("kept frame"))?;
    Ok(frame.body)
}

// A product plan signs against one grant. Keep only that immutable payload,
// never a membership, revocation or authorization result.
pub(super) type GrantCache = OnceCell<(OpId, Grant)>;

pub(super) struct Context<'a, T> {
    grant: Option<&'a GrantCache>,
    rows: &'a Rows<T>,
    versions: &'a Versions,
    id: OpId,
    op: &'a Op,
    pub(super) anchor_timer: Option<&'a Cell<AnchorTimer>>,
    #[cfg(feature = "testkit")]
    observations: Option<&'a Observations>,
    #[cfg(feature = "testkit")]
    anchor_frontier_checked: Cell<bool>,
    #[cfg(feature = "testkit")]
    ledger: OnceCell<HashSet<OpId>>,
    #[cfg(feature = "testkit")]
    replay: OnceCell<HashSet<OpId>>,
}

impl<'a, T: ReadableTable<Key, Value>> Context<'a, T> {
    pub(super) fn new(rows: &'a Rows<T>, versions: &'a Versions, id: OpId, op: &'a Op) -> Self {
        Self {
            grant: None,
            rows,
            versions,
            id,
            op,
            anchor_timer: None,
            #[cfg(feature = "testkit")]
            observations: None,
            #[cfg(feature = "testkit")]
            anchor_frontier_checked: Cell::new(false),
            #[cfg(feature = "testkit")]
            ledger: OnceCell::new(),
            #[cfg(feature = "testkit")]
            replay: OnceCell::new(),
        }
    }

    pub(super) fn with_grant(mut self, grant: Option<&'a GrantCache>) -> Self {
        self.grant = grant;
        self
    }

    #[cfg(feature = "testkit")]
    pub(super) fn observed(mut self, observations: &'a Observations) -> Self {
        self.observations = Some(observations);
        self
    }

    fn query(
        &self,
        index: Index,
        #[cfg(feature = "testkit")] kind: QueryKind,
        #[cfg(feature = "testkit")] target: Option<OpId>,
        run: impl FnOnce(&Query<'_, T>) -> Result<bool>,
    ) -> Result<bool> {
        let query = Query::new(self.rows, index);
        #[cfg(feature = "testkit")]
        if let Some(o) = self.observations.filter(|o| o.enabled()) {
            let query = query.measured();
            let result = run(&query);
            let dependencies = self.op.parents.len() as u64
                + if index == Index::L {
                    self.op.auth_deps.len() as u64
                } else {
                    0
                };
            o.update(|c| {
                c.queries.push(QueryObservation {
                    op: self.id,
                    target,
                    kind,
                    dependencies,
                    work: query.work(),
                })
            });
            return result;
        }
        run(&query)
    }

    fn member(
        &self,
        index: Index,
        target: OpId,
        #[cfg(feature = "testkit")] kind: QueryKind,
    ) -> Result<bool> {
        let found = self.query(
            index,
            #[cfg(feature = "testkit")]
            kind,
            #[cfg(feature = "testkit")]
            Some(target),
            |query| query.member(self.op, target),
        )?;
        #[cfg(feature = "testkit")]
        self.compare(
            match index {
                Index::L => "in_ledger_past",
                Index::R => "in_replay_past",
            },
            target,
            found,
            || Ok(self.past(index == Index::R)?.contains(&target)),
        );
        Ok(found)
    }

    #[cfg(feature = "testkit")]
    fn compare<V: std::fmt::Debug + PartialEq>(
        &self,
        probe: &str,
        target: impl std::fmt::Debug,
        found: V,
        oracle: impl FnOnce() -> Result<V>,
    ) {
        if let Some(o) = self.observations.filter(|o| o.shadow) {
            let expected = o.without_counts(oracle).unwrap_or_else(|err| {
                panic!("{probe} for {:?}, {target:?}: shadow error {err}", self.id)
            });
            assert_eq!(
                found, expected,
                "{probe} for {:?}, {target:?}: index vs walk",
                self.id
            );
        }
    }

    #[cfg(feature = "testkit")]
    pub(super) fn shadow_head(&self, target: OpId, found: bool) {
        self.compare("heads (replay past)", target, found, || {
            Ok(self.past(true)?.contains(&target))
        });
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

    #[cfg(feature = "testkit")]
    fn walk(&self, mut work: Vec<OpId>, own_dag: bool) -> Result<HashSet<OpId>> {
        let mut seen = HashSet::new();
        while let Some(id) = work.pop() {
            if seen.insert(id) {
                if let Some(o) = self.observations {
                    o.update(|c| c.walk_visits += 1);
                }
                let op = self.admitted(&id)?;
                work.extend(op.parents.iter().copied());
                if !own_dag {
                    work.extend(op.auth_deps.iter().copied());
                }
            }
        }
        Ok(seen)
    }

    #[cfg(feature = "testkit")]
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

    fn with_anchor_check<R>(&self, check: impl FnOnce() -> R) -> R {
        match self.anchor_timer {
            Some(timer) => AnchorTimer::run(timer, check),
            None => check(),
        }
    }

    fn op_state(&self, id: &OpId) -> Result<Option<State>> {
        let record = self.rows.record(id)?;
        if record.is_none()
            && (self.rows[Tab::ReachLOp].get(id.0.as_slice())?.is_some()
                || self.rows[Tab::ReachROp].get(id.0.as_slice())?.is_some())
        {
            return Err(StoreError::StoreCorrupt("ops record"));
        }
        Ok(record.map(|r| r.state))
    }

    fn header(&self, id: &OpId) -> Result<Option<OpHeader>> {
        Ok(self.rows.record(id)?.map(|r| r.header))
    }

    fn grant(&self, id: &OpId) -> Result<Option<impl Borrow<Grant>>> {
        if let Some((key, grant)) = self.grant.and_then(OnceCell::get)
            && key == id
        {
            return Ok(Some(Cow::Borrowed(grant)));
        }
        if !self.header(id)?.is_some_and(|h| h.kind == OpKind::Grant) {
            return Ok(None);
        }
        let Payload::Grant(grant) = self.admitted(id)?.payload else {
            return Err(StoreError::StoreCorrupt("grant header"));
        };
        if let Some(cache) = self.grant.filter(|cache| cache.get().is_none()) {
            return Ok(Some(Cow::Borrowed(&cache.get_or_init(|| (*id, grant)).1)));
        }
        Ok(Some(Cow::Owned(grant)))
    }

    fn in_ledger_past(&self, op: &OpId, id: &OpId) -> Result<bool> {
        debug_assert_eq!(*op, self.id);
        #[cfg(feature = "testkit")]
        let kind = if !self.anchor_frontier_checked.get()
            && matches!(&self.op.payload, Payload::Anchor(anchor) if anchor.frontier.contains(id))
        {
            QueryKind::AnchorPast
        } else if matches!(self.op.target, deve_model::Target::Doc(doc) if doc.0 == id.0) {
            QueryKind::CreatingMove
        } else if self.op.grant == Some(*id) {
            QueryKind::Grant
        } else {
            QueryKind::LedgerPast
        };
        self.member(
            Index::L,
            *id,
            #[cfg(feature = "testkit")]
            kind,
        )
    }

    fn in_replay_past(&self, op: &OpId, id: &OpId) -> Result<bool> {
        debug_assert_eq!(*op, self.id);
        self.member(
            Index::R,
            *id,
            #[cfg(feature = "testkit")]
            QueryKind::ReplayPast,
        )
    }

    fn revoked_in_ledger_past(&self, op: &OpId, grant: &OpId) -> Result<bool> {
        debug_assert_eq!(*op, self.id);
        let found = self.query(
            Index::L,
            #[cfg(feature = "testkit")]
            QueryKind::Revocation,
            #[cfg(feature = "testkit")]
            Some(*grant),
            |query| query.revoked(self.op, *grant),
        )?;
        #[cfg(feature = "testkit")]
        self.compare("revoked_in_ledger_past", grant, found, || {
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
        });
        Ok(found)
    }

    fn retained_control_level(&self, id: &OpId) -> Result<Option<(Level, ActorId)>> {
        self.rows
            .level(id)?
            .map(Some)
            .ok_or(StoreError::StoreCorrupt("missing control level"))
    }

    fn is_antichain(&self, frontier: &Frontier) -> Result<bool> {
        #[cfg(feature = "testkit")]
        self.anchor_frontier_checked.set(true);
        let found = self.query(
            Index::L,
            #[cfg(feature = "testkit")]
            QueryKind::Antichain,
            #[cfg(feature = "testkit")]
            None,
            |query| query.antichain(frontier, None),
        )?;
        #[cfg(feature = "testkit")]
        self.compare("is_antichain", frontier, found, || {
            let mut roots = Vec::new();
            for id in frontier.iter() {
                roots.extend(dependencies(&self.admitted(id)?).copied());
            }
            let below = self.walk(roots, false)?;
            Ok(frontier.iter().all(|id| !below.contains(id)))
        });
        Ok(found)
    }

    fn created_in_replay(&self, op: &OpId, id: &OpId) -> Result<Option<NodeKind>> {
        debug_assert_eq!(*op, self.id);
        let member = self.query(
            Index::R,
            #[cfg(feature = "testkit")]
            QueryKind::TreeMove,
            #[cfg(feature = "testkit")]
            Some(*id),
            |query| query.member(self.op, *id),
        )?;
        let found = if member {
            let header = self
                .header(id)?
                .ok_or(StoreError::StoreCorrupt("replay member"))?;
            header.creates
        } else {
            None
        };
        #[cfg(feature = "testkit")]
        self.compare("created_in_replay", id, found, || {
            if self.past(true)?.contains(id) {
                Ok(super::disk::header(&self.admitted(id)?).creates)
            } else {
                Ok(None)
            }
        });
        Ok(found)
    }
}
