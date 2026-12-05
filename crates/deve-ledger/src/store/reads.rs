//! Queries of committed data, plus whole-replica test diagnostics.

use super::bytes;
use super::disk::{Key, ReadRows, Rows, Tab, Value};
use super::probes::decode_kept;
use super::{Result, Store, StoreError};
use crate::{Level, State, parse_frame};
use deve_model::{ActorId, BranchId, DocId, NodeId, NodeKind, Op, OpId};
use redb::{ReadableDatabase, ReadableTable};
use std::collections::BTreeSet;

pub(super) fn held_docs<T: ReadableTable<Key, Value>>(rows: &Rows<T>) -> Result<BTreeSet<DocId>> {
    let mut held = BTreeSet::new();
    for row in rows[Tab::Docs].iter()? {
        let (doc, value) = row?;
        if super::disk::DocRow::decode(value.value())?.held {
            held.insert(NodeId(bytes::fixed(doc.value())?));
        }
    }
    Ok(held)
}

impl Store {
    /// A short-lived read cut for differential tests.
    #[cfg(feature = "testkit")]
    pub fn test_read(&self) -> Result<ReadView<'_>> {
        self.read_view()
    }

    fn read_view(&self) -> Result<ReadView<'_>> {
        self.active()?;
        let txn = self.db.begin_read()?;
        Ok(ReadView {
            rows: ReadRows::read(&txn)?,
            store: self,
        })
    }

    /// The recorded state of a known operation.
    pub fn state(&self, id: &OpId) -> Result<Option<State>> {
        self.read_view()?.state(id)
    }

    /// The signature of the first valid copy.
    pub fn kept_signature(&self, id: &OpId) -> Result<Option<[u8; 64]>> {
        self.read_view()?.kept_signature(id)
    }

    /// The canonical body as first received.
    pub fn kept_body(&self, id: &OpId) -> Result<Option<Vec<u8>>> {
        self.read_view()?.kept_body(id)
    }

    /// The decoded op of a known ID.
    pub fn op(&self, id: &OpId) -> Result<Option<Op>> {
        self.read_view()?.op(id)
    }

    /// Every stored op, in raw OpId order.
    pub fn ops(&self) -> Result<Vec<(OpId, State)>> {
        self.read_view()?.ops()
    }

    /// Retained level and author of an admitted control operation.
    pub fn control_level(&self, id: &OpId) -> Result<Option<(Level, ActorId)>> {
        self.read_view()?.control_level(id)
    }

    /// The kind established by a node's admitted creating move.
    pub fn node_kind(&self, node: &NodeId) -> Result<Option<NodeKind>> {
        self.read_view()?.node_kind(node)
    }

    /// Admitted revocations naming this grant, in OpId order.
    pub fn revocations_of(&self, grant: &OpId) -> Result<Vec<OpId>> {
        self.read_view()?.revocations_of(grant)
    }

    /// B5 branch visibility of a stored text or tree op.
    pub fn is_visible(&self, id: &OpId, branch: BranchId) -> Result<Option<bool>> {
        self.read_view()?.is_visible(id, branch)
    }

    /// Whether this document has a stage-12 capacity hold.
    pub fn is_held(&self, doc: &DocId) -> Result<bool> {
        self.active()?;
        Ok(self.held.contains(doc))
    }
}

/// One redb read transaction shared by several queries.
pub struct ReadView<'a> {
    rows: ReadRows,
    store: &'a Store,
}

impl ReadView<'_> {
    fn read<T>(&self, read: impl FnOnce(&ReadRows) -> Result<T>) -> Result<T> {
        read(&self.rows)
    }

    fn kept<T>(&self, id: &OpId, read: impl FnOnce(&[u8]) -> Result<T>) -> Result<Option<T>> {
        self.read(|rows| {
            let Some(record) = rows.record(id)? else {
                return Ok(None);
            };
            let value = rows.frame(id, &record)?;
            Ok(Some(read(value.value())?))
        })
    }

    /// The recorded state of a known operation.
    pub fn state(&self, id: &OpId) -> Result<Option<State>> {
        self.read(|rows| Ok(rows.record(id)?.map(|r| r.state)))
    }

    /// The signature of the first valid copy.
    pub fn kept_signature(&self, id: &OpId) -> Result<Option<[u8; 64]>> {
        self.kept(id, |value| {
            let frame = parse_frame(bytes::payload(value)?)
                .map_err(|_| StoreError::StoreCorrupt("kept frame"))?;
            Ok(*frame.signature)
        })
    }

    /// The canonical body as first received.
    pub fn kept_body(&self, id: &OpId) -> Result<Option<Vec<u8>>> {
        self.kept(id, |value| {
            let frame = parse_frame(bytes::payload(value)?)
                .map_err(|_| StoreError::StoreCorrupt("kept frame"))?;
            Ok(frame.body.to_vec())
        })
    }

    /// The decoded op of a known ID.
    pub fn op(&self, id: &OpId) -> Result<Option<Op>> {
        self.kept(id, |value| {
            let decoded = decode_kept(&self.store.versions, value)?;
            if *id != decoded.id {
                return Err(StoreError::StoreCorrupt("kept OpId"));
            }
            Ok(decoded.op)
        })
    }

    /// Every stored op, in raw OpId order.
    pub fn ops(&self) -> Result<Vec<(OpId, State)>> {
        self.read(|rows| {
            rows[Tab::Ops]
                .iter()?
                .map(|row| {
                    let (id, value) = row?;
                    Ok((
                        OpId(bytes::fixed(id.value())?),
                        super::disk::OpRecord::decode(value.value())?.state,
                    ))
                })
                .collect()
        })
    }

    /// Retained level and author of an admitted control operation.
    pub fn control_level(&self, id: &OpId) -> Result<Option<(Level, ActorId)>> {
        self.read(|rows| rows.level(id))
    }

    /// The kind established by a node's admitted creating move.
    pub fn node_kind(&self, node: &NodeId) -> Result<Option<NodeKind>> {
        self.read(|rows| {
            Ok(rows
                .record(&OpId(node.0))?
                .filter(|r| r.state == State::Admitted)
                .and_then(|r| r.header.creates))
        })
    }

    /// Admitted revocations naming this grant, in OpId order.
    pub fn revocations_of(&self, grant: &OpId) -> Result<Vec<OpId>> {
        self.read(|rows| {
            Ok(rows
                .suffixes(Tab::Revocations, &grant.0)?
                .into_iter()
                .map(OpId)
                .collect())
        })
    }

    /// B5 branch visibility of a stored text or tree op.
    pub fn is_visible(&self, id: &OpId, branch: BranchId) -> Result<Option<bool>> {
        self.read(|rows| {
            let Some(r) = rows.record(id)? else {
                return Ok(None);
            };
            Ok(crate::views::has_view(r.header.target)
                .then(|| crate::views::branch_visible(r.header.branch, branch)))
        })
    }
}

#[cfg(feature = "testkit")]
type TableRows = Vec<(Vec<u8>, Vec<u8>)>;

#[cfg(feature = "testkit")]
impl Store {
    /// An all-branch diagnostic of a document's admitted ops.
    pub fn text(&self, doc: &DocId) -> Result<Option<String>> {
        self.read_view()?.text(doc)
    }

    /// The same all-branch diagnostics as the reference snapshot.
    pub fn snapshot(&self) -> Result<crate::Snapshot> {
        self.read_view()?.snapshot()
    }

    /// Sorted raw rows for storage-layout assertions.
    pub fn table_rows(&self, name: &str) -> Result<TableRows> {
        self.read_view()?.table_rows(name)
    }
}

#[cfg(feature = "testkit")]
impl ReadView<'_> {
    /// An all-branch diagnostic of a document's admitted ops.
    pub fn text(&self, doc: &DocId) -> Result<Option<String>> {
        use deve_crdt::text::TextReplica;
        self.read(|rows| {
            if rows.docs(*doc)?.next_seq == 0 {
                return Ok(None);
            }
            let text = super::engine::load_text(rows, &self.store.versions, *doc)?;
            Ok(Some(deve_crdt::text::to_string(&text.replica.visible())))
        })
    }

    /// The same all-branch diagnostics as the reference snapshot.
    pub fn snapshot(&self) -> Result<crate::Snapshot> {
        use deve_crdt::{text::TextReplica, tree::TreeReplica};
        self.read(|rows| {
            let mut ops = std::collections::BTreeMap::new();
            for row in rows[Tab::Ops].iter()? {
                let (key, value) = row?;
                let id = OpId(bytes::fixed(key.value())?);
                let record = super::disk::OpRecord::decode(value.value())?;
                let value = rows.frame(&id, &record)?;
                let frame = parse_frame(bytes::payload(value.value())?)
                    .map_err(|_| StoreError::StoreCorrupt("kept frame"))?;
                ops.insert(
                    id,
                    crate::OpSnapshot {
                        state: record.state,
                        signature: *frame.signature,
                        level: rows.level(&id)?.map(|(level, _)| level),
                    },
                );
            }
            let mut docs = std::collections::BTreeMap::new();
            for row in rows[Tab::Docs].iter()? {
                let (key, value) = row?;
                if super::disk::DocRow::decode(value.value())?.next_seq == 0 {
                    continue;
                }
                let doc = NodeId(bytes::fixed(key.value())?);
                let text = super::engine::load_text(rows, &self.store.versions, doc)?.replica;
                docs.insert(
                    doc,
                    crate::DocSnapshot {
                        visible: text.visible(),
                        undone: text.undone(),
                        control: text.control(),
                    },
                );
            }
            Ok(crate::Snapshot {
                ops,
                docs,
                held: self.store.held.clone(),
                tree: crate::TreeSnapshot {
                    nodes: self.store.tree.nodes(),
                    undone: self.store.tree.undone(),
                    control: self.store.tree.control(),
                },
                supported: self.store.versions.supported.clone(),
            })
        })
    }

    /// Sorted raw rows for storage-layout assertions.
    pub fn table_rows(&self, name: &str) -> Result<TableRows> {
        let tab = Tab::ALL
            .iter()
            .copied()
            .find(|t| t.name() == name)
            .ok_or(StoreError::StoreCorrupt("unknown test table"))?;
        self.read(|rows| {
            rows[tab]
                .iter()?
                .map(|row| {
                    let (k, v) = row?;
                    Ok((k.value().to_vec(), v.value().to_vec()))
                })
                .collect()
        })
    }
}
