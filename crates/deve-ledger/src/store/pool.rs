//! Transaction-local accounting for S1 pending_frames. Only a successful
//! commit publishes the trial. A restored request discards all its wakes.
use super::{
    Result, Store, StoreError, bytes,
    disk::{Key, Rows, Tab, Value},
};
use super::{lifecycle::Versions, probes::decode_kept};
use crate::{State, rules::OpKind};
use deve_model::{Op, OpId, Payload, SignerKey};
use redb::ReadableTable;
use std::{collections::BTreeSet, sync::Arc};

// Independent of caller-selected intake limits, including pre-existing excess.
const MAX_WAITING: u64 = 1024;
type Waiting = BTreeSet<(OpId, OpId)>;

/// All parked, held and terminally rejected originals, or a bound on them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Pending {
    /// Number of frames.
    pub rows: u64,
    /// Framed bytes without S1's value version.
    pub bytes: u64,
}

#[derive(Clone, Default)]
pub(super) struct Pool {
    pub usage: Pending,
    // A trial shares the committed index until its first revocation change.
    waiting: Arc<Waiting>,
    count: u64,
    rights_changed: bool,
}

impl Pool {
    pub fn scan<T: ReadableTable<Key, Value>>(
        rows: &Rows<T>,
        versions: &Versions,
        root: SignerKey,
    ) -> Result<Self> {
        let mut pool = Self::default();
        for entry in rows[Tab::Pending].iter()? {
            let (key, value) = entry?;
            pool.add(bytes::payload(value.value())?.len())?;
            let id = OpId(bytes::fixed(key.value())?);
            let record = rows
                .record(&id)?
                .ok_or(StoreError::StoreCorrupt("pending record"))?;
            if record.state.is_pending() && record.header.kind == OpKind::Revocation {
                let decoded = decode_kept(versions, value.value())?;
                if decoded.id != id || !matches!(decoded.op.payload, Payload::Revocation(_)) {
                    return Err(StoreError::StoreCorrupt("waiting revocation"));
                }
                pool.transition(id, &decoded.op, root, false, record.state)?;
            }
        }
        pool.rights_changed = false;
        Ok(pool)
    }
    pub fn transition(
        &mut self,
        id: OpId,
        op: &Op,
        root: SignerKey,
        was_waiting: bool,
        state: State,
    ) -> Result<()> {
        if op.signer != root {
            return Ok(());
        }
        // Pre-Open also offers parked grants. A later rejection must
        // remove a shown grant from trust even without a new admission.
        if matches!(op.payload, Payload::Grant(_) | Payload::Revocation(_)) {
            self.rights_changed = true;
        }
        let Payload::Revocation(r) = &op.payload else {
            return Ok(());
        };
        if was_waiting == state.is_pending() {
            return Ok(());
        }
        if was_waiting {
            self.count = self
                .count
                .checked_sub(1)
                .ok_or(StoreError::StoreCorrupt("waiting revocations"))?;
            Arc::make_mut(&mut self.waiting).remove(&(r.grant, id));
        } else {
            self.count = self
                .count
                .checked_add(1)
                .ok_or(StoreError::CounterOverflow)?;
            if self.count <= MAX_WAITING {
                Arc::make_mut(&mut self.waiting).insert((r.grant, id));
            }
        }
        Ok(())
    }

    // On crossing back below the bound some survivors may have been omitted.
    // Recover once from the final rows, never publish a partial answer.
    pub fn complete<T: ReadableTable<Key, Value>>(
        &mut self,
        rows: &Rows<T>,
        versions: &Versions,
        root: SignerKey,
    ) -> Result<()> {
        if self.count <= MAX_WAITING && self.count != self.waiting.len() as u64 {
            let scan = Self::scan(rows, versions, root)?;
            if self.count != scan.count || self.usage != scan.usage {
                return Err(StoreError::StoreCorrupt("pending counts"));
            }
            self.waiting = scan.waiting;
        }
        Ok(())
    }

    pub fn add(&mut self, len: usize) -> Result<()> {
        self.usage.rows = self
            .usage
            .rows
            .checked_add(1)
            .ok_or(StoreError::CounterOverflow)?;
        self.usage.bytes = self
            .usage
            .bytes
            .checked_add(len as u64)
            .ok_or(StoreError::CounterOverflow)?;
        Ok(())
    }
    pub fn remove(&mut self, len: usize) -> Result<()> {
        let missing = || StoreError::StoreCorrupt("pending count");
        self.usage.rows = self.usage.rows.checked_sub(1).ok_or_else(missing)?;
        self.usage.bytes = self
            .usage
            .bytes
            .checked_sub(len as u64)
            .ok_or_else(missing)?;
        Ok(())
    }
}
impl Store {
    /// Occupancy at the last committed writer boundary.
    pub fn pending_usage(&self) -> Result<Pending> {
        self.active()?;
        Ok(self.pool.usage)
    }
    /// Waiting root-signed revocations by grant, in ID order. None means
    /// unknown above 1024 waiting revocations. Refuse sync in that case.
    pub fn waiting_revocations(&self, grant: OpId) -> Result<Option<Vec<OpId>>> {
        self.active()?;
        Ok((self.pool.count <= MAX_WAITING).then(|| {
            self.pool
                .waiting
                .range((grant, OpId([0; 32]))..=(grant, OpId([255; 32])))
                .map(|&(_, id)| id)
                .collect()
        }))
    }

    /// Replace the single writer's rights notifier. The callback must only
    /// signal a recheck and must not block. It runs before any stream wake.
    pub fn watch_rights(&mut self, notify: impl Fn() + Send + Sync + 'static) {
        self.rights = Some(Box::new(notify));
    }

    pub(super) fn publish_pool(&mut self, mut pool: Pool) {
        let notify = std::mem::take(&mut pool.rights_changed)
            || pool.count != self.pool.count
            || (!Arc::ptr_eq(&pool.waiting, &self.pool.waiting)
                && pool.waiting != self.pool.waiting);
        self.pool = pool;
        if notify && let Some(wake) = &self.rights {
            wake();
        }
    }
}
