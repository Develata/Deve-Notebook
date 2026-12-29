//! Atomic rebuild of derived rows, using primary data only.

#[cfg(feature = "testkit")]
use super::Point;
use super::bytes;
use super::commits::{self, GENERATION};
use super::disk::{self, DocRow, Key, OpRecord, ReadRows, Rows, Tab, Value, WriteRows};
use super::engine::{load_tree, project_admission, register};
use super::lifecycle::Versions;
use super::probes::{Context, decode_kept, dependencies};
use super::{ErrorClass, Result, Store, StoreError, immediate};
use crate::{Hold, State, authz};
use deve_model::{DocId, OpId, Payload, Target};
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io;

#[derive(Default)]
struct EdgeList {
    remaining: usize,
    children: Vec<OpId>,
}

impl Store {
    /// Rebuilds the projections in one transaction and resets delivery
    /// to an empty history with a fresh generation.
    pub fn rebuild_derived(&mut self) -> Result<()> {
        self.rebuild_online(
            #[cfg(feature = "testkit")]
            false,
        )
    }

    /// Rebuilds while taking the newest ready op first, for order comparisons.
    #[cfg(feature = "testkit")]
    pub fn test_rebuild_derived_reverse_ready(&mut self) -> Result<()> {
        self.rebuild_online(true)
    }

    fn rebuild_online(&mut self, #[cfg(feature = "testkit")] reverse_ready: bool) -> Result<()> {
        self.active_write()?;
        let result = rebuild(
            &self.db,
            &self.versions,
            self.entropy,
            #[cfg(feature = "testkit")]
            self.rebuild_fault.take(),
            #[cfg(feature = "testkit")]
            reverse_ready,
        );
        let result = self.stopped.checked(result);
        self.write_exit(matches!(
            &result,
            Err(error) if matches!(error, StoreError::Commit(_))
                || error.class() == ErrorClass::Corrupt
        ));
        self.held = result?;
        self.retained_delivery_bytes = 0;
        self.hot.clear();
        let tree: Result<_> = (|| {
            let txn = self.db.begin_read()?;
            let rows = ReadRows::read(&txn)?;
            self.pool = super::pool::Pool::scan(&rows, &self.versions, self.root_key)?;
            let load = || load_tree(&rows, &self.versions, Target::Tree);
            #[cfg(feature = "testkit")]
            let load = || self.observations.load(load);
            let tree = load()?;
            #[cfg(feature = "testkit")]
            super::crash::barrier(Point::RebuildTreeInstall);
            Ok(tree)
        })();
        let tree = self.stopped.checked(tree);
        self.write_exit(tree.is_err());
        self.tree = tree?;
        Ok(())
    }
}

pub(super) fn rebuild(
    db: &Database,
    versions: &Versions,
    entropy: fn(&mut [u8]) -> io::Result<()>,
    #[cfg(feature = "testkit")] fault: Option<super::testkit::RebuildFault>,
    #[cfg(feature = "testkit")] reverse_ready: bool,
) -> Result<BTreeSet<DocId>> {
    #[cfg(feature = "testkit")]
    super::crash::begin();
    let txn = immediate(db)?;
    let old = {
        let read = db.begin_read()?;
        match read.open_table(Tab::Counters.definition()) {
            // S1 §4 excludes the old generation only if its tag and width
            // still decode. A redb error opening or reading the table is fatal.
            Ok(counters) => counters
                .get(GENERATION)?
                .and_then(|value| bytes::payload(value.value()).and_then(bytes::fixed).ok()),
            Err(redb::TableError::TableDoesNotExist(_)) => None,
            Err(other) => return Err(other.into()),
        }
    };
    for &tab in Tab::DERIVED {
        txn.delete_table(tab.definition())?;
    }
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::DerivedDropAfter);
    let held = {
        let mut rows = WriteRows::write(&txn)?;
        super::reach::reset(&mut rows)?;
        reproject(
            &mut rows,
            versions,
            #[cfg(feature = "testkit")]
            reverse_ready,
        )?;
        super::requests::rebuild_claims(&mut rows)?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::RebuildClaimsAfter);
        commits::reset(&mut rows, old, entropy)?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::RebuildGenerationAfter);
        super::reads::held_docs(&rows)?
    };
    #[cfg(feature = "testkit")]
    if let Some(fault) = fault {
        return Err(fault.error());
    }
    #[cfg(feature = "testkit")]
    super::crash::content(super::CrashContent::Rebuild, &|| None);
    super::commit(txn)?;
    Ok(held)
}

fn checked_op<T: ReadableTable<Key, Value>>(
    rows: &Rows<T>,
    versions: &Versions,
    key: &[u8],
    value: &[u8],
) -> Result<(OpId, OpRecord, crate::Decoded)> {
    let id = OpId(bytes::fixed(key)?);
    let record = OpRecord::decode(value)?;
    let value = rows.frame(&id, &record)?;
    let decoded = decode_kept(versions, value.value())?;
    if decoded.id != id || disk::header(&decoded.op) != record.header {
        return Err(StoreError::StoreCorrupt("op header disagrees with frame"));
    }
    Ok((id, record, decoded))
}

#[cfg(feature = "testkit")]
pub(super) fn audit(rows: &ReadRows, versions: &Versions) -> Result<()> {
    disk::check_frame_count(rows)?;
    let mut sequences = BTreeSet::new();
    let mut pending = 0u64;
    for row in rows[Tab::Ops].iter()? {
        let (key, value) = row?;
        let (_, record, _) = checked_op(rows, versions, key.value(), value.value())?;
        if let Some(seq) = record.seq {
            if !sequences.insert((disk::log_key(record.header.target, 0), seq)) {
                return Err(StoreError::StoreCorrupt("duplicate DAG sequence"));
            }
        } else {
            pending += 1;
        }
    }
    if rows[Tab::DagLog].len()? != sequences.len() as u64 || rows[Tab::Pending].len()? != pending {
        return Err(StoreError::StoreCorrupt("orphaned frame"));
    }
    let mut previous = None;
    for (dag, seq) in sequences {
        let expected = match previous {
            Some((prior, seq)) if prior == dag => seq + 1,
            _ => 0,
        };
        if seq != expected {
            return Err(StoreError::StoreCorrupt("DAG audit sequence"));
        }
        previous = Some((dag, seq));
    }
    Ok(())
}

fn reproject(
    rows: &mut WriteRows<'_>,
    versions: &Versions,
    #[cfg(feature = "testkit")] reverse_ready: bool,
) -> Result<()> {
    let mut dag = BTreeMap::<OpId, EdgeList>::new();
    let mut docs = BTreeMap::new();
    let mut waiters = Vec::new();
    let mut log_count = 0u64;
    let mut pending_count = 0u64;
    for row in rows[Tab::Ops].iter()? {
        let (key, value) = row?;
        #[cfg(feature = "store-metrics")]
        super::metrics_rebuild::count(1);
        let (id, record, decoded) = checked_op(rows, versions, key.value(), value.value())?;
        if let Some(seq) = record.seq {
            log_count = log_count
                .checked_add(1)
                .ok_or(StoreError::CounterOverflow)?;
            let mut count = 0;
            for dep in dependencies(&decoded.op) {
                dag.entry(*dep).or_default().children.push(id);
                count += 1;
            }
            dag.entry(id).or_default().remaining = count;
            if let Target::Doc(doc) = decoded.op.target {
                let row = docs.entry(doc).or_insert_with(DocRow::default);
                row.next_seq = row
                    .next_seq
                    .max(seq.checked_add(1).ok_or(StoreError::CounterOverflow)?);
            }
        } else {
            pending_count = pending_count
                .checked_add(1)
                .ok_or(StoreError::CounterOverflow)?;
            if record.state.is_pending() {
                waiters.push(id);
            }
            if let State::Held(Hold::CapacityExceeded) = record.state {
                let Target::Doc(doc) = decoded.op.target else {
                    return Err(StoreError::StoreCorrupt("hold outside a document"));
                };
                docs.entry(doc).or_insert_with(DocRow::default).held = true;
            }
        }
    }
    if rows[Tab::DagLog].len()? != log_count || rows[Tab::Pending].len()? != pending_count {
        return Err(StoreError::StoreCorrupt("orphaned frame"));
    }
    for (doc, row) in docs {
        row.put(rows, doc)?;
    }
    let mut ready: VecDeque<_> = dag
        .iter()
        .filter_map(|(id, edges)| (edges.remaining == 0).then_some(*id))
        .collect();
    let next_ready = VecDeque::pop_front;
    #[cfg(feature = "testkit")]
    let next_ready = if reverse_ready {
        VecDeque::pop_back
    } else {
        next_ready
    };
    while let Some(id) = next_ready(&mut ready) {
        let record = rows
            .record(&id)?
            .filter(|r| r.state == State::Admitted)
            .ok_or(StoreError::StoreCorrupt("causal rebuild dependency"))?;
        let weight = dag
            .remove(&id)
            .ok_or(StoreError::StoreCorrupt("causal rebuild node"))?;
        let op = {
            let frame = rows.frame(&id, &record)?;
            decode_kept(versions, frame.value())?.op
        };
        let level = {
            let cx = Context::new(rows, versions, id, &op);
            let targets = match &op.payload {
                Payload::Revert { targets } => targets.as_slice(),
                _ => &[],
            };
            authz::control_level(&cx, &op, targets)?
        };
        project_admission(rows, id, &op, level, None)?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::ReprojectAfter);
        for child in weight.children {
            let pending = &mut dag
                .get_mut(&child)
                .ok_or(StoreError::StoreCorrupt("causal rebuild edge"))?
                .remaining;
            *pending -= 1;
            if *pending == 0 {
                ready.push_back(child);
            }
        }
    }
    if !dag.is_empty() {
        return Err(StoreError::StoreCorrupt("causal rebuild cycle"));
    }
    for id in waiters {
        let op = {
            let frame = rows.required(Tab::Pending, &id.0)?;
            #[cfg(feature = "store-metrics")]
            super::metrics_rebuild::count(0);
            decode_kept(versions, frame.value())?.op
        };
        register(rows, id, &op)?;
    }
    Ok(())
}
