//! The reference's probe implementation and per-judgment past caches.

use crate::reject::State;
use crate::rules::{OpHeader, Probes};
use crate::state::{Level, Past, Record, Store, created_kind};
use deve_model::{ActorId, Frontier, Grant, NodeKind, OpId};
use std::borrow::Borrow;
use std::cell::OnceCell;
use std::convert::Infallible;

/// The reference's read-only view for judging one stored op. Each past
/// is computed on first use and then kept. Past probes are used only after
/// stage 7 confirms that every direct dependency is admitted.
///
/// A grant never walks a past: stage 9 reads its direct parents' headers,
/// and stage 10 checks its signer. A revocation walks the ledger past
/// for its named grant. Other kinds use it for authorization and, for a
/// text op, for its document. Revert targets and tree nodes use the
/// replay past.
pub(crate) struct Context<'a> {
    store: &'a Store,
    record: &'a Record,
    ledger: OnceCell<Past>,
    replay: OnceCell<Past>,
}

impl<'a> Context<'a> {
    pub(crate) fn new(store: &'a Store, record: &'a Record) -> Self {
        Self {
            store,
            record,
            ledger: OnceCell::new(),
            replay: OnceCell::new(),
        }
    }

    fn ledger(&self, op: &OpId) -> &Past {
        debug_assert_eq!(*op, self.record.id);
        self.ledger
            .get_or_init(|| self.store.ledger_past(&self.record.op))
    }

    fn replay(&self, op: &OpId) -> &Past {
        debug_assert_eq!(*op, self.record.id);
        self.replay
            .get_or_init(|| self.store.replay_past(&self.record.op))
    }
}

impl Probes for Context<'_> {
    type Error = Infallible;

    fn op_state(&self, id: &OpId) -> Result<Option<State>, Self::Error> {
        Ok(self.store.op_state(id))
    }

    fn header(&self, id: &OpId) -> Result<Option<OpHeader>, Self::Error> {
        Ok(self.store.header(id))
    }

    fn grant(&self, id: &OpId) -> Result<Option<impl Borrow<Grant>>, Self::Error> {
        Ok(self.store.grant(id))
    }

    fn in_ledger_past(&self, op: &OpId, id: &OpId) -> Result<bool, Self::Error> {
        // An unknown ID does not trigger a walk.
        Ok(self
            .store
            .lookup(id)
            .is_some_and(|i| self.ledger(op).contains(i)))
    }

    fn in_replay_past(&self, op: &OpId, id: &OpId) -> Result<bool, Self::Error> {
        // Revert checks walk on the first target, even if it is unknown.
        let past = self.replay(op);
        Ok(self.store.lookup(id).is_some_and(|i| past.contains(i)))
    }

    fn revoked_in_ledger_past(&self, op: &OpId, grant: &OpId) -> Result<bool, Self::Error> {
        let past = self.ledger(op);
        Ok(self
            .store
            .revocations_of(grant)
            .iter()
            .any(|&r| past.contains(r)))
    }

    fn retained_control_level(&self, id: &OpId) -> Result<Option<(Level, ActorId)>, Self::Error> {
        Ok(self.store.level(id))
    }

    fn is_antichain(&self, frontier: &Frontier) -> Result<bool, Self::Error> {
        Ok(self.store.is_antichain(frontier))
    }

    fn created_in_replay(&self, op: &OpId, id: &OpId) -> Result<Option<NodeKind>, Self::Error> {
        let Some(i) = self.store.lookup(id) else {
            return Ok(None);
        };
        if !self.replay(op).contains(i) {
            return Ok(None);
        }
        Ok(created_kind(&self.store.records[i].op.payload))
    }
}
