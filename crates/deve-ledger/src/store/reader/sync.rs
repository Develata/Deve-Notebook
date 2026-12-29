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
    /// The immutable local log position of a frozen admitted head.
    pub fn sync_sequence(&self, target: Target, id: OpId) -> Result<u64> {
        charge_rows(1);
        self.rows
            .record(&id)?
            .filter(|r| r.header.target == target && r.state == State::Admitted)
            .and_then(|r| r.seq)
            .ok_or(StoreError::StoreCorrupt("sync log position"))
    }

    /// Read exactly one required admission. A missing row cannot end a scan.
    pub fn sync_entry(&self, target: Target, seq: u64) -> Result<(u64, OpId)> {
        use crate::store::{disk::log_key, probes::decode_kept};
        charge_rows(2);
        let row = self.rows.required(Tab::DagLog, &log_key(target, seq))?;
        let id = decode_kept(self.versions, row.value())?.id;
        if self.sync_sequence(target, id)? != seq {
            return Err(StoreError::StoreCorrupt("sync log entry"));
        }
        Ok((command_cut::height(self.rows, id)?, id))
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

    /// State and display time of a retained grant or revocation, if either.
    /// The pending index also contains ordinary edits. Inspect just their
    /// primary header when rebuilding the projection of rights.
    pub fn authority_record(&self, id: OpId) -> Result<Option<(State, Option<u64>)>> {
        use crate::rules::OpKind;
        charge_rows(1);
        let record = self
            .rows
            .record(&id)?
            .ok_or(StoreError::StoreCorrupt("missing authority record"))?;
        Ok(
            matches!(record.header.kind, OpKind::Grant | OpKind::Revocation)
                .then_some((record.state, record.received)),
        )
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

    /// Display time on a retained original, including one waiting for its past.
    pub fn original_received(&self, id: OpId) -> Result<Option<u64>> {
        Ok(self.rows.record(&id)?.and_then(|row| row.received))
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

impl ReadCut<'_> {
    // S1 §4. A member contributes its own position even when the trie
    // contains a stale entry for that chain. Never use a dangling reach row.
    fn sync_row(&self, id: OpId) -> Result<(u64, u64, Option<u64>)> {
        charge_rows(2);
        if !self.rows.is_admitted(&id)? {
            return Err(StoreError::StoreCorrupt("missing admitted sync member"));
        }
        let value = self.rows.required(Tab::ReachLOp, &id.0)?;
        let mut r = bytes::Reader::versioned(value.value())?;
        let row = (r.u64()?, r.u64()?, r.option(bytes::Reader::u64)?);
        r.option(bytes::Reader::u64)?;
        r.finish()?;
        Ok(row)
    }

    /// Local inclusive L coordinate, valid only on this open instance.
    pub fn sync_coordinate(&self, id: OpId) -> Result<(u64, u64)> {
        let (chain, pos, _) = self.sync_row(id)?;
        Ok((chain, pos))
    }

    /// Stream one full L prefix map into disposable scratch. The first
    /// callback deduplicates shared subtries within this union only.
    /// A callback returning None interrupts the visit (returns false).
    pub fn visit_sync_prefixes(
        &self,
        id: OpId,
        mut fresh: impl FnMut(u64) -> Option<bool>,
        mut emit: impl FnMut(u64, u64) -> Option<()>,
    ) -> Result<bool> {
        let (chain, pos, root) = self.sync_row(id)?;
        if emit(chain, pos).is_none() {
            return Ok(false);
        }
        let Some(root) = root else { return Ok(true) };
        let bad = || StoreError::StoreCorrupt("sync L prefix");
        // The branch bit strictly decreases. At most 64 siblings wait.
        let mut stack = Vec::with_capacity(65);
        stack.push((root, 64));
        while let Some((node, above)) = stack.pop() {
            match fresh(node) {
                None => return Ok(false),
                Some(false) => continue,
                Some(true) => {}
            }
            charge_rows(1);
            let value = self.rows.required(Tab::ReachLNode, &node.to_be_bytes())?;
            let mut r = bytes::Reader::versioned(value.value())?;
            match r.u8()? {
                1 => {
                    let pair = (r.u64()?, r.u64()?);
                    r.finish()?;
                    if emit(pair.0, pair.1).is_none() {
                        return Ok(false);
                    }
                }
                2 => {
                    let prefix = r.u64()?;
                    let bit = r.u8()?;
                    let left = r.u64()?;
                    let right = r.u64()?;
                    let size = r.u64()?;
                    r.finish()?;
                    if bit >= above
                        || prefix & (u64::MAX >> (63 - bit)) != 0
                        || left >= node
                        || right >= node
                        || left == right
                        || size < 2
                    {
                        return Err(bad());
                    }
                    stack.push((right, bit));
                    stack.push((left, bit));
                }
                _ => return Err(bad()),
            }
        }
        Ok(true)
    }
}
