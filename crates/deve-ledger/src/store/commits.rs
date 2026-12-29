//! The delivery log and prefix chain (S1 §4, S2 §5.1).

mod delivery;
mod position;
pub use delivery::{DeliveryHeads, DeliveryStep, frontier_heap_bytes};
pub(super) use position::tip;

#[cfg(feature = "testkit")]
use super::Point;
use super::bytes::{self, Reader};
use super::disk::{self, ReadRows, Tab, WriteRows};
use super::{Clock, DeliveryBudget, Result, StoreError};
use deve_model::{BranchId, Frontier, Op, OpId, Target};
use redb::ReadableTable;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::io;

const TAG: &[u8] = b"deve-notebook.delivery\0";
const NEXT: &[u8] = b"next_commit";
pub(super) const GENERATION: &[u8] = b"generation";
const THROUGH: &[u8] = b"evicted_through";
const PREDECESSOR: &[u8] = b"fp_evicted";

#[cfg(feature = "store-metrics")]
pub(super) const DELIVERY_COUNTERS: [&[u8]; 4] = [GENERATION, NEXT, THROUGH, PREDECESSOR];

type Heads = BTreeMap<[u8; 49], Vec<OpId>>;

/// One first admission, in the order it entered the commit's log.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Admission {
    /// Admitted operation.
    pub id: OpId,
    /// Operation's DAG.
    pub target: Target,
    /// Operation's own branch.
    pub branch: BranchId,
}

/// Admission commit and its prefix proof. Opaque to callers until the
/// transaction has committed successfully.
#[derive(Debug, Eq, PartialEq)]
pub struct CommitInfo {
    /// Delivery generation in which the commit was made.
    pub generation: [u8; 16],
    /// Commit number within that generation.
    pub number: u64,
    /// Prefix fingerprint through this commit.
    pub fingerprint: [u8; 32],
    /// First admissions, including woken operations.
    pub admissions: Vec<Admission>,
}

impl CommitInfo {
    /// Cursor for the committed admission prefix.
    pub fn position(&self) -> DeliveryPosition {
        DeliveryPosition {
            generation: self.generation,
            number: self.number,
            fingerprint: self.fingerprint,
        }
    }
}

/// Proof of a delivery prefix in one generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeliveryPosition {
    /// Delivery generation.
    pub generation: [u8; 16],
    /// Last applied commit, or zero at the beginning of a generation.
    pub number: u64,
    /// Fingerprint of that prefix.
    pub fingerprint: [u8; 32],
}

/// Why the requested delivery position cannot be served.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveCutInvalid {
    /// The cursor is from another generation.
    NewGeneration,
    /// The position is beyond the current delivery tip.
    AheadOfHead,
    /// An intervening row has been evicted or abbreviated.
    Evicted,
    /// The position's stored fingerprint differs from the cursor.
    PrefixMismatch,
}

/// The raw head groups at a validated delivery position.
#[derive(Debug, Eq, PartialEq)]
pub struct LiveCut {
    /// The checked position.
    pub position: DeliveryPosition,
    /// Current high-water mark, read in the same transaction.
    pub high_water: u64,
    /// One raw R-head group per input group, in input order.
    pub heads: Vec<Frontier>,
}

impl super::Reader {
    /// Read raw (DAG, own branch) head groups at the current live position.
    pub fn live_tip(&self, groups: &[(Target, BranchId)]) -> Result<LiveCut> {
        self.read(|rows| {
            let state = DeliveryState::read(rows)?;
            let position = DeliveryPosition {
                generation: state.generation,
                number: state.tip,
                fingerprint: state.fingerprint(rows, state.tip)?,
            };
            live_heads(rows, groups, position, state.tip)
        })
    }

    /// Validate a delivery position and reconstruct its raw head groups.
    /// The caller can merge proposal and MAIN groups using R membership.
    pub fn live_cut(
        &self,
        position: DeliveryPosition,
        groups: &[(Target, BranchId)],
    ) -> Result<std::result::Result<LiveCut, LiveCutInvalid>> {
        self.read(|rows| {
            #[cfg(feature = "testkit")]
            super::testkit::check_live_cut_fault()?;
            let tip = match validate(rows, position)? {
                Ok(tip) => tip,
                Err(reason) => return Ok(Err(reason)),
            };
            Ok(Ok(live_heads(rows, groups, position, tip)?))
        })
    }
}

struct DeliveryState {
    generation: [u8; 16],
    tip: u64,
    through: u64,
}

impl DeliveryState {
    fn read(rows: &ReadRows) -> Result<Self> {
        let tip = u64::from_be_bytes(read_counter(rows, NEXT)?)
            .checked_sub(1)
            .ok_or(StoreError::StoreCorrupt("next_commit"))?;
        let through = u64::from_be_bytes(read_counter(rows, THROUGH)?);
        if through > tip {
            return Err(StoreError::StoreCorrupt("evicted_through"));
        }
        Ok(Self {
            generation: read_counter(rows, GENERATION)?,
            tip,
            through,
        })
    }

    fn fingerprint(&self, rows: &ReadRows, position: u64) -> Result<[u8; 32]> {
        if position == self.through {
            read_counter(rows, PREDECESSOR)
        } else {
            Ok(row_prefix(
                rows.required(Tab::Delivery, &position.to_be_bytes())?
                    .value(),
            )?
            .0)
        }
    }
}

/// Return the tip of this snapshot only for a resumable prefix.
fn validate(
    rows: &ReadRows,
    position: DeliveryPosition,
) -> Result<std::result::Result<u64, LiveCutInvalid>> {
    let state = DeliveryState::read(rows)?;
    Ok(if position.generation != state.generation {
        Err(LiveCutInvalid::NewGeneration)
    } else if position.number > state.tip {
        Err(LiveCutInvalid::AheadOfHead)
    } else if position.number < state.through {
        Err(LiveCutInvalid::Evicted)
    } else if position.fingerprint != state.fingerprint(rows, position.number)? {
        Err(LiveCutInvalid::PrefixMismatch)
    } else {
        Ok(state.tip)
    })
}

pub(super) fn position_available(rows: &ReadRows, position: DeliveryPosition) -> Result<bool> {
    Ok(validate(rows, position)?.is_ok())
}

fn live_heads(
    rows: &ReadRows,
    groups: &[(Target, BranchId)],
    position: DeliveryPosition,
    high_water: u64,
) -> Result<LiveCut> {
    let keys = groups
        .iter()
        .map(|&(target, branch)| disk::heads_prefix(target, branch));
    let heads = raw_heads(rows, keys.clone(), position, high_water)?;
    Ok(LiveCut {
        position,
        high_water,
        heads: keys.map(|key| heads[&key].clone()).collect(),
    })
}

fn raw_heads(
    rows: &ReadRows,
    groups: impl Iterator<Item = [u8; 49]>,
    position: DeliveryPosition,
    high_water: u64,
) -> Result<BTreeMap<[u8; 49], Frontier>> {
    let mut missing: BTreeSet<_> = groups.collect();
    let mut heads = BTreeMap::new();
    if position.number < high_water && !missing.is_empty() {
        let mut expected = position.number + 1;
        for entry in rows[Tab::Delivery]
            .range(expected.to_be_bytes().as_slice()..=high_water.to_be_bytes().as_slice())?
        {
            let (key, value) = entry?;
            if key.value() != expected.to_be_bytes() {
                return Err(StoreError::StoreCorrupt("live cut delivery sequence"));
            }
            visit_delivery(value.value(), |group, ids| {
                if missing.remove(&group) {
                    heads.insert(group, ids.iter().copied().map(OpId).collect());
                }
            })?;
            expected += 1;
            if missing.is_empty() {
                break;
            }
        }
        if !missing.is_empty() && expected <= high_water {
            return Err(StoreError::StoreCorrupt("live cut delivery sequence"));
        }
    }
    for key in missing {
        let ids = rows.suffixes::<32>(Tab::Heads, &key)?;
        heads.insert(key, ids.into_iter().map(OpId).collect());
    }
    Ok(heads)
}

struct DeliveryRow<'a> {
    fingerprint: [u8; 32],
    admissions: &'a [[u8; 32]],
}

impl DeliveryRow<'_> {
    // CommitInfo::follows over the borrowed IDs, in admission order.
    fn follows(&self, previous: [u8; 32], number: u64) -> bool {
        let fingerprint: [u8; 32] = Sha256::new()
            .chain_update(TAG)
            .chain_update(previous)
            .chain_update(number.to_be_bytes())
            .chain_update((self.admissions.len() as u64).to_be_bytes())
            .chain_update(self.admissions.as_flattened())
            .finalize()
            .into();
        !self.admissions.is_empty() && self.fingerprint == fingerprint
    }
}

/// Only the contiguous suffix after eviction contains ordered IDs.
pub(super) fn retained(
    rows: &ReadRows,
    mut visit: impl FnMut(&[[u8; 32]]) -> Result<()>,
) -> Result<()> {
    let state = DeliveryState::read(rows)?;
    let mut previous = state.fingerprint(rows, state.through)?;
    for number in state.through + 1..=state.tip {
        let value = rows.required(Tab::Delivery, &number.to_be_bytes())?;
        let row = visit_delivery(value.value(), |_, _| {})?;
        if !row.follows(previous, number) {
            return Err(StoreError::StoreCorrupt("delivery prefix"));
        }
        visit(row.admissions)?;
        previous = row.fingerprint;
    }
    Ok(())
}

/// Borrow both lists so a cut can skip admissions and a step can skip old sets.
fn visit_delivery(
    value: &[u8],
    mut visit: impl FnMut([u8; 49], &[[u8; 32]]),
) -> Result<DeliveryRow<'_>> {
    let mut reader = Reader::versioned(value)?;
    if reader.u8()? != 1 {
        return Err(StoreError::StoreCorrupt("live cut delivery form"));
    }
    let fingerprint = reader.array()?;
    reader.option(Reader::u64)?;
    let count = reader.u32()? as usize;
    let width = count
        .checked_mul(32)
        .ok_or(StoreError::StoreCorrupt("delivery IDs"))?;
    let admissions = reader.take(width)?.as_chunks().0;
    let group_count = reader.u32()?;
    reader.count(u64::from(group_count), 53)?;
    let mut previous = None;
    for _ in 0..group_count {
        let group = reader.array::<49>()?;
        if previous.is_some_and(|prev| prev >= group) {
            return Err(StoreError::StoreCorrupt("delivery head groups"));
        }
        previous = Some(group);
        let count = reader.u32()?;
        let len = reader.count(u64::from(count), 32)?;
        let ids = reader.take(len * 32)?.as_chunks().0;
        if !ids.is_sorted_by(|a, b| a < b) {
            return Err(StoreError::StoreCorrupt("delivery before heads"));
        }
        visit(group, ids);
    }
    reader.finish()?;
    Ok(DeliveryRow {
        fingerprint,
        admissions,
    })
}

enum Admissions {
    Ids(Vec<OpId>),
    Info(Vec<Admission>),
}

impl Admissions {
    fn len(&self) -> usize {
        match self {
            Self::Ids(ids) => ids.len(),
            Self::Info(entries) => entries.len(),
        }
    }

    fn ids(&self) -> impl ExactSizeIterator<Item = &OpId> {
        (0..self.len()).map(|index| match self {
            Self::Ids(ids) => &ids[index],
            Self::Info(entries) => &entries[index].id,
        })
    }
}

pub(super) struct Commit {
    admissions: Admissions,
    heads: Option<Heads>,
    size: usize,
    budget: DeliveryBudget,
}

impl Commit {
    pub(super) fn new(budget: DeliveryBudget) -> Self {
        // Version, form, fingerprint, time flag and the two list lengths.
        Self {
            admissions: Admissions::Ids(Vec::new()),
            heads: Some(Heads::new()),
            size: 1 + 1 + 32 + 1 + 4 + 4,
            budget,
        }
    }

    pub(super) fn capture_info(&mut self) {
        debug_assert_eq!(self.admissions.len(), 0);
        self.admissions = Admissions::Info(Vec::new());
    }

    pub(super) fn admission(&mut self, rows: &WriteRows<'_>, op: &Op, id: OpId) -> Result<()> {
        match &mut self.admissions {
            Admissions::Ids(ids) => ids.push(id),
            Admissions::Info(entries) => entries.push(Admission {
                id,
                target: op.target,
                branch: op.branch,
            }),
        }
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

    pub(super) fn write_with_info(
        self,
        rows: &mut WriteRows<'_>,
        clock: Clock<'_>,
        mut total: u64,
    ) -> Result<(u64, Option<CommitInfo>)> {
        if self.admissions.len() == 0 {
            return Ok((total, None));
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
        hash.update((self.admissions.len() as u64).to_be_bytes());
        for id in self.admissions.ids() {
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
            writer.ids(self.admissions.ids().map(|id| &id.0));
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
        super::crash::barrier(Point::DeliveryRowAfter);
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
        let info = match self.admissions {
            Admissions::Ids(_) => None,
            Admissions::Info(admissions) => Some(CommitInfo {
                generation: read_counter(rows, GENERATION)?,
                number: n,
                fingerprint: fp,
                admissions,
            }),
        };
        Ok((total, info))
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

pub(super) fn read_counter<const N: usize>(
    rows: &disk::Rows<impl ReadableTable<disk::Key, disk::Value>>,
    key: &[u8],
) -> Result<[u8; N]> {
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
