//! Originals and all-branch reads within the caller's committed snapshot.

use super::{ReadCut, Reader, Result, StoreError, Tab};
use crate::State;
use crate::store::{DeliveryPosition, bytes, command_cut, commits};
use deve_model::{BranchId, OpId, Target};
use redb::ReadableTable;
use std::sync::Arc;

#[cfg(feature = "testkit")]
thread_local! {
    static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn charge_rows(_rows: usize) {
    #[cfg(feature = "testkit")]
    READS.set(READS.get() + _rows);
}

impl Reader {
    /// Logical point lookups and visited rows in the sync-specific reads
    /// on this thread. Existing L probes report their own QueryWork.
    #[cfg(feature = "testkit")]
    pub fn take_sync_row_reads() -> usize {
        READS.replace(0)
    }

    /// A position is local to one open store, even across an ordinary reopen
    /// that happens to preserve every byte of the delivery log.
    pub fn same_instance(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.gate, &other.gate)
    }

    /// Versions understood by this open instance.
    pub fn supported_versions(&self) -> &[u16] {
        &self.versions.supported
    }
}

impl ReadCut<'_> {
    /// Upper bound for history pages at this snapshot, across all targets.
    pub fn history_rows(&self) -> Result<u64> {
        use redb::ReadableTableMetadata;
        Ok(self.rows[Tab::HistoryOrder].len()?)
    }
}

impl<'a> ReadCut<'a> {
    pub(in crate::store) fn delivery_rows(&self) -> &'a crate::store::disk::ReadRows {
        self.rows
    }
}

impl ReadCut<'_> {
    /// Tip in this snapshot, including a rebuilt generation at number zero.
    pub fn delivery_position(&self) -> Result<DeliveryPosition> {
        #[cfg(feature = "testkit")]
        use crate::store::disk::REQUIRED_READS;

        #[cfg(feature = "testkit")]
        let before = REQUIRED_READS.get();
        let result = commits::tip(self.rows);
        #[cfg(feature = "testkit")]
        charge_rows(REQUIRED_READS.get().wrapping_sub(before));
        result
    }

    /// All raw heads in target, branch, ID order. No alias or visibility filter.
    /// Stop immediately on false.
    pub fn visit_raw_heads(
        &self,
        mut visit: impl FnMut(Target, BranchId, OpId) -> Result<bool>,
    ) -> Result<()> {
        for row in self.rows[Tab::Heads].iter()? {
            charge_rows(1);
            let (key, value) = row?;
            let raw = bytes::fixed::<81>(key.value())?;
            let target = bytes::target(bytes::fixed(&raw[..33])?)?;
            if target == Target::Repository || !value.value().is_empty() {
                return Err(StoreError::StoreCorrupt("raw head"));
            }
            if !visit(
                target,
                BranchId(bytes::fixed(&raw[33..49])?),
                OpId(bytes::fixed(&raw[49..])?),
            )? {
                break;
            }
        }
        Ok(())
    }

    /// At most limit plus one unadmitted IDs, including terminal rejections.
    /// The visitor can stop earlier without copying any pending frame.
    pub fn visit_pending_ids(
        &self,
        limit: usize,
        mut visit: impl FnMut(OpId) -> bool,
    ) -> Result<()> {
        for row in self.rows[Tab::Pending]
            .iter()?
            .take(limit.saturating_add(1))
        {
            charge_rows(1);
            if !visit(OpId(bytes::fixed(row?.0.value())?)) {
                break;
            }
        }
        Ok(())
    }

    /// One primary lookup. None only for an unrecorded original.
    pub fn record_state(&self, id: OpId) -> Result<Option<State>> {
        charge_rows(1);
        Ok(self.rows.record(&id)?.map(|r| r.state))
    }

    /// One primary lookup and one frame lookup on a hit. Borrow only
    /// inside the callback so sizing offers does not copy the payload.
    pub fn original<T>(&self, id: OpId, read: impl FnOnce(&[u8]) -> T) -> Result<Option<T>> {
        charge_rows(1);
        let Some(record) = self.rows.record(&id)? else {
            return Ok(None);
        };
        charge_rows(1);
        let frame = self.rows.frame(&id, &record)?;
        let raw = bytes::payload(frame.value())?;
        let parsed =
            crate::parse_frame(raw).map_err(|_| StoreError::StoreCorrupt("original frame"))?;
        if crate::op_id(parsed.body) != id {
            return Err(StoreError::StoreCorrupt("original id"));
        }
        Ok(Some(read(raw)))
    }

    /// Full L height, including authorization edges.
    pub fn admitted_height(&self, id: OpId) -> Result<Option<u64>> {
        charge_rows(1);
        if self.rows.is_admitted(&id)? {
            charge_rows(1);
            Ok(Some(command_cut::height(self.rows, id)?))
        } else {
            Ok(None)
        }
    }
}
