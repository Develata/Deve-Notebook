//! The delivery log and prefix chain (S1 §4, S2 §5.1).

use super::bytes::{self, Reader};
use super::disk::{self, ReadRows, Tab, WriteRows};
use super::{Clock, DeliveryBudget, Result, StoreError};
use deve_model::{Op, OpId};
use redb::ReadableTable;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, btree_map::Entry};
use std::io;

const TAG: &[u8] = b"deve-notebook.delivery\0";
const NEXT: &[u8] = b"next_commit";
pub(super) const GENERATION: &[u8] = b"generation";
const THROUGH: &[u8] = b"evicted_through";
const PREDECESSOR: &[u8] = b"fp_evicted";

#[cfg(feature = "store-metrics")]
pub(super) const DELIVERY_COUNTERS: [&[u8]; 4] = [GENERATION, NEXT, THROUGH, PREDECESSOR];

type Heads = BTreeMap<[u8; 49], Vec<OpId>>;

pub(super) struct Commit {
    ids: Vec<OpId>,
    heads: Option<Heads>,
    size: usize,
    budget: DeliveryBudget,
}

impl Commit {
    pub(super) fn new(budget: DeliveryBudget) -> Self {
        // Version, form, fingerprint, time flag and the two list lengths.
        Self {
            ids: Vec::new(),
            heads: Some(Heads::new()),
            size: 1 + 1 + 32 + 1 + 4 + 4,
            budget,
        }
    }

    pub(super) fn admission(&mut self, rows: &WriteRows<'_>, op: &Op, id: OpId) -> Result<()> {
        self.ids.push(id);
        self.size = self.size.saturating_add(32);
        if self.size > self.budget.row_bytes {
            self.heads = None;
        }
        if let Some(heads) = &mut self.heads
            && crate::views::has_view(op.target)
        {
            let prefix = disk::heads_prefix(op.target, op.branch);
            if let Entry::Vacant(group) = heads.entry(prefix) {
                let mut before = Vec::new();
                self.size = self.size.saturating_add(49 + 4);
                for row in rows[Tab::Heads].range(prefix.as_slice()..)? {
                    let (key, _) = row?;
                    let Some(head) = key.value().strip_prefix(prefix.as_slice()) else {
                        break;
                    };
                    self.size = self.size.saturating_add(32);
                    if self.size > self.budget.row_bytes {
                        break;
                    }
                    before.push(OpId(bytes::fixed(head)?));
                }
                if self.size <= self.budget.row_bytes {
                    group.insert(before);
                } else {
                    self.heads = None;
                }
            }
        }
        Ok(())
    }

    pub(super) fn write(
        self,
        rows: &mut WriteRows<'_>,
        clock: Clock<'_>,
        mut total: u64,
    ) -> Result<u64> {
        if self.ids.is_empty() {
            return Ok(total);
        }
        let n = counter(rows, NEXT)?;
        let previous_number = n
            .checked_sub(1)
            .ok_or(StoreError::StoreCorrupt("next_commit"))?;
        let next = n.checked_add(1).ok_or(StoreError::CounterOverflow)?;
        let mut through = counter(rows, THROUGH)?;
        let mut predecessor = read_counter::<32>(rows, PREDECESSOR)?;
        let prev = match rows[Tab::Delivery].last()? {
            Some((key, value)) if key.value() == previous_number.to_be_bytes() => {
                row_prefix(value.value())?.0
            }
            None if previous_number == through => predecessor,
            _ => return Err(StoreError::StoreCorrupt("delivery sequence")),
        };
        let mut hash = Sha256::new();
        hash.update(TAG);
        hash.update(prev);
        hash.update(n.to_be_bytes());
        hash.update((self.ids.len() as u64).to_be_bytes());
        for id in &self.ids {
            hash.update(id.0);
        }
        let fp: [u8; 32] = hash.finalize().into();

        let committed = clock();
        let size = self
            .size
            .saturating_add(if committed.is_some() { 8 } else { 0 });
        let heads = self.heads.filter(|_| size <= self.budget.row_bytes);
        let mut writer = bytes::writer(if heads.is_some() { size } else { 43 });
        writer.u8(if heads.is_some() { 1 } else { 2 });
        writer.bytes(&fp);
        bytes::put_time(&mut writer, committed);
        if let Some(heads) = heads {
            writer.ids(self.ids.iter().map(|id| &id.0));
            writer.count(heads.len());
            for (prefix, ids) in heads {
                writer.bytes(&prefix);
                writer.ids(ids.iter().map(|id| &id.0));
            }
        } else {
            rows.clear(Tab::Delivery)?;
            total = 0;
            through = n;
            predecessor = fp;
        }
        let value = writer.finish();
        rows.put(Tab::Delivery, &n.to_be_bytes(), &value)?;
        #[cfg(feature = "testkit")]
        super::crash::barrier("delivery_row", "after");
        rows.put(Tab::Counters, NEXT, &bytes::value(&next.to_be_bytes()))?;
        total = total
            .checked_add(value.len() as u64)
            .ok_or(StoreError::CounterOverflow)?;
        let mut age_stopped = false;
        while let Some(row) = oldest(rows)? {
            age_stopped |= row.time.is_none();
            let old = !age_stopped
                && committed
                    .zip(row.time)
                    .zip(self.budget.max_age_ms)
                    .is_some_and(|((now, then), age)| now.saturating_sub(then) > age);
            if total <= self.budget.total_bytes && !old {
                break;
            }
            rows.remove(Tab::Delivery, &row.number.to_be_bytes())?;
            total = total
                .checked_sub(row.len as u64)
                .ok_or(StoreError::StoreCorrupt("delivery byte total"))?;
            through = row.number;
            predecessor = row.prefix;
        }
        rows.put(
            Tab::Counters,
            THROUGH,
            &bytes::value(&through.to_be_bytes()),
        )?;
        rows.put(Tab::Counters, PREDECESSOR, &bytes::value(&predecessor))?;
        Ok(total)
    }
}

pub(super) fn retained_bytes(rows: &ReadRows) -> Result<u64> {
    rows[Tab::Delivery].iter()?.try_fold(0u64, |total, row| {
        let (_, value) = row?;
        total
            .checked_add(value.value().len() as u64)
            .ok_or(StoreError::CounterOverflow)
    })
}

struct Oldest {
    number: u64,
    len: usize,
    prefix: [u8; 32],
    time: Option<u64>,
}

fn oldest(rows: &WriteRows<'_>) -> Result<Option<Oldest>> {
    rows[Tab::Delivery]
        .first()?
        .map(|(key, value)| {
            let number = u64::from_be_bytes(bytes::fixed(key.value())?);
            let (prefix, time) = row_prefix(value.value())?;
            Ok(Oldest {
                number,
                len: value.value().len(),
                prefix,
                time,
            })
        })
        .transpose()
}

fn row_prefix(value: &[u8]) -> Result<([u8; 32], Option<u64>)> {
    let mut reader = Reader::versioned(value)?;
    let form = reader.u8()?;
    if !matches!(form, 1 | 2) {
        return Err(StoreError::StoreCorrupt("delivery form"));
    }
    let prefix = reader.array()?;
    let time = reader.option(Reader::u64)?;
    if form == 2 {
        reader.finish()?;
    }
    Ok((prefix, time))
}

fn counter(rows: &WriteRows<'_>, key: &[u8]) -> Result<u64> {
    Ok(u64::from_be_bytes(read_counter(rows, key)?))
}

pub(super) fn read_counter<const N: usize>(rows: &WriteRows<'_>, key: &[u8]) -> Result<[u8; N]> {
    bytes::fixed(bytes::payload(rows.required(Tab::Counters, key)?.value())?)
}

pub(super) fn reset(
    rows: &mut WriteRows<'_>,
    old: Option<[u8; 16]>,
    entropy: fn(&mut [u8]) -> io::Result<()>,
) -> Result<()> {
    let mut generation = [0; 16];
    // The entropy provider is host-supplied, so even a broken provider
    // returning a constant must not make a rebuild loop forever.
    for _ in 0..4 {
        entropy(&mut generation)?;
        if old != Some(generation) {
            let mut hash = Sha256::new();
            hash.update(TAG);
            hash.update(generation);
            rows.put(Tab::Counters, GENERATION, &bytes::value(&generation))?;
            rows.put(Tab::Counters, NEXT, &bytes::value(&1u64.to_be_bytes()))?;
            rows.put(Tab::Counters, THROUGH, &bytes::value(&0u64.to_be_bytes()))?;
            return rows.put(Tab::Counters, PREDECESSOR, &bytes::value(&hash.finalize()));
        }
    }
    Err(io::Error::other("entropy provider repeated the old delivery generation").into())
}
