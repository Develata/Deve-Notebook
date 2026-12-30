//! The entire retained ledger at one cut. S1 keeps the admission order
//! within each DAG forever, but only the delivery suffix across DAGs.

use super::disk::{self, OpRecord, ReadRows, Tab};
use super::{Reader, Result, StoreError, bytes, commits, probes};
use crate::{Decoded, State};
use deve_model::{OpId, RepoId};
use redb::{ReadableTable, ReadableTableMetadata};
use std::collections::BTreeMap;
use std::io;
use std::ops::Bound::{Excluded, Included, Unbounded};

/// A borrowed line. The counts distinguish a missing delivery prefix from
/// a complete order, even after recovery starts a new generation at zero.
pub enum ExportLine<'a> {
    /// Older admissions per DAG, globally ordered admissions, then the rest.
    Header {
        /// Repository pin.
        repo: RepoId,
        /// Admissions known only in per-DAG order.
        per_dag: u64,
        /// Admissions in exact local order.
        ordered: u64,
        /// Retained frames which have no admission position.
        unadmitted: u64,
    },
    /// One original as first kept, including its signature.
    Op {
        /// The decoded body and its ID.
        decoded: &'a Decoded,
        /// The exact length-prefixed, signed frame.
        frame: &'a [u8],
        /// Current local judgment.
        state: State,
        /// Zero-based admission position in the target, when admitted.
        seq: Option<u64>,
        /// Optional display time, possibly inherited.
        received_ms: Option<u64>,
    },
}

impl Reader {
    /// Borrow one frame at a time, under one read transaction. As for
    /// [Self::at_cut], do not close the store from the callback. Discard
    /// all output on any error, including a failed final disk check.
    pub fn visit_export(
        &self,
        mut emit: impl FnMut(ExportLine<'_>) -> io::Result<()>,
    ) -> Result<()> {
        self.read(|rows| {
            disk::check_frame_count(rows)?;
            let mut ordered = 0u64;
            commits::retained(rows, |ids| {
                ordered = ordered
                    .checked_add(ids.len() as u64)
                    .ok_or(StoreError::CounterOverflow)?;
                Ok(())
            })?;
            let per_dag = rows[Tab::DagLog]
                .len()?
                .checked_sub(ordered)
                .ok_or(StoreError::StoreCorrupt("delivery count"))?;
            emit(ExportLine::Header {
                repo: self.repo,
                per_dag,
                ordered,
                unadmitted: rows[Tab::Pending].len()?,
            })?;
            let mut send = |decoded: &Decoded, record: OpRecord, value: &[u8]| -> Result<()> {
                if record.header != disk::header(&decoded.op) {
                    return Err(StoreError::StoreCorrupt("export header"));
                }
                emit(ExportLine::Op {
                    decoded,
                    frame: bytes::payload(value)?,
                    state: record.state,
                    seq: record.seq,
                    received_ms: record.received,
                })?;
                Ok(())
            };
            if per_dag != 0 {
                self.older(rows, ordered, per_dag, &mut send)?;
            }
            commits::retained(rows, |ids| {
                for &id in ids {
                    let id = OpId(id);
                    let record = record(rows, id)?;
                    let value = rows.frame(&id, &record)?;
                    let decoded = probes::decode_kept(&self.versions, value.value())?;
                    if decoded.id != id || record.seq.is_none() {
                        return Err(StoreError::StoreCorrupt("export admission"));
                    }
                    send(&decoded, record, value.value())?;
                }
                Ok(())
            })?;
            for row in rows[Tab::Pending].iter()? {
                let (id, value) = row?;
                let decoded = probes::decode_kept(&self.versions, value.value())?;
                let record = record(rows, decoded.id)?;
                if decoded.id.0 != id.value() || record.seq.is_some() {
                    return Err(StoreError::StoreCorrupt("export pending"));
                }
                send(&decoded, record, value.value())?;
            }
            Ok(())
        })
    }

    fn older(
        &self,
        rows: &ReadRows,
        ordered: u64,
        expected: u64,
        send: &mut impl FnMut(&Decoded, OpRecord, &[u8]) -> Result<()>,
    ) -> Result<()> {
        // The suffix starts at a single sequence in each affected DAG.
        // Page those boundaries, not the whole history or even every
        // retained ID. Most stores need just one scan of the cache here.
        const DAGS: usize = 16_384;
        let mut after: Option<[u8; 41]> = None;
        let mut count = 0;
        for _ in 0..=ordered / DAGS as u64 {
            let mut first = BTreeMap::new();
            let mut more = false;
            commits::retained(rows, |ids| {
                for &id in ids {
                    let op = record(rows, OpId(id))?;
                    let seq = op.seq.ok_or(StoreError::StoreCorrupt("export sequence"))?;
                    let dag = bytes::dag(op.header.target);
                    if after.is_some_and(|last| dag[..] <= last[..33]) {
                        continue;
                    }
                    // Keep the first sequence for the smallest DAGS keys.
                    first.entry(dag).or_insert(seq);
                    if first.len() > DAGS {
                        first.pop_last();
                        more = true;
                    }
                }
                Ok(())
            })?;
            let mut high = [0xff; 41];
            if more {
                high[..33].copy_from_slice(first.last_key_value().expect("full page").0);
            }
            let low = after.as_ref().map_or(Unbounded, |k| Excluded(k.as_slice()));
            for row in rows[Tab::DagLog].range((low, Included(high.as_slice())))? {
                let (key, value) = row?;
                let key = bytes::fixed::<41>(key.value())?;
                let seq = u64::from_be_bytes(bytes::fixed(&key[33..])?);
                if first.get(&key[..33]).is_some_and(|&start| seq >= start) {
                    continue;
                }
                let decoded = probes::decode_kept(&self.versions, value.value())?;
                let record = record(rows, decoded.id)?;
                if record.seq != Some(seq) || key != disk::log_key(decoded.op.target, seq) {
                    return Err(StoreError::StoreCorrupt("export log"));
                }
                send(&decoded, record, value.value())?;
                count += 1;
            }
            if !more {
                break;
            }
            after = Some(high);
        }
        if count != expected {
            return Err(StoreError::StoreCorrupt("export count"));
        }
        Ok(())
    }
}

fn record(rows: &ReadRows, id: OpId) -> Result<OpRecord> {
    rows.record(&id)?
        .ok_or(StoreError::StoreCorrupt("export op"))
}
