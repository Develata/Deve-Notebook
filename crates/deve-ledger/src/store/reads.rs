//! Queries of committed data, plus whole-replica test diagnostics.

#[cfg(feature = "testkit")]
use super::Point;
use super::bytes;
use super::disk::{Key, ReadRows, Rows, Tab, Value, heads_prefix};
use super::probes::decode_kept;
use super::reach::{Index, Query};
use super::{Result, Store, StoreError};
use crate::{Level, State, parse_frame};
use deve_model::{ActorId, BranchId, DocId, NodeId, NodeKind, Op, OpId, Target};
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
        self.run_read(|| self.open_view(true))
    }

    fn open_view(&self, check_stop: bool) -> Result<ReadView<'_>> {
        let txn = self.db.begin_read()?;
        Ok(ReadView {
            rows: ReadRows::read(&txn)?,
            #[cfg(feature = "testkit")]
            txn,
            store: self,
            check_stop,
        })
    }

    fn run_view<T>(&self, run: impl FnOnce(ReadView<'_>) -> Result<T>) -> Result<T> {
        self.run_read(|| {
            let view = self.open_view(false)?;
            #[cfg(feature = "testkit")]
            super::crash::barrier(Point::StoreReadSnapshot);
            run(view)
        })
    }

    /// The recorded state of a known operation.
    pub fn state(&self, id: &OpId) -> Result<Option<State>> {
        self.run_view(|view| view.state(id))
    }

    /// The signature of the first valid copy.
    pub fn kept_signature(&self, id: &OpId) -> Result<Option<[u8; 64]>> {
        self.run_view(|view| view.kept_signature(id))
    }

    /// The canonical body as first received.
    pub fn kept_body(&self, id: &OpId) -> Result<Option<Vec<u8>>> {
        self.run_view(|view| view.kept_body(id))
    }

    /// The decoded op of a known ID.
    pub fn op(&self, id: &OpId) -> Result<Option<Op>> {
        self.run_view(|view| view.op(id))
    }

    /// Every stored op, in raw OpId order.
    pub fn ops(&self) -> Result<Vec<(OpId, State)>> {
        self.run_view(|view| view.ops())
    }

    /// Retained level and author of an admitted control operation.
    pub fn control_level(&self, id: &OpId) -> Result<Option<(Level, ActorId)>> {
        self.run_view(|view| view.control_level(id))
    }

    /// The kind established by a node's admitted creating move.
    pub fn node_kind(&self, node: &NodeId) -> Result<Option<NodeKind>> {
        self.run_view(|view| view.node_kind(node))
    }

    /// Admitted revocations naming this grant, in OpId order.
    pub fn revocations_of(&self, grant: &OpId) -> Result<Vec<OpId>> {
        self.run_view(|view| view.revocations_of(grant))
    }

    /// B5 branch visibility of a stored text or tree op.
    pub fn is_visible(&self, id: &OpId, branch: BranchId) -> Result<Option<bool>> {
        self.run_view(|view| view.is_visible(id, branch))
    }

    /// The tree or document's visible heads in a single committed read cut.
    /// The repository DAG has no branch view and returns an empty list.
    pub fn heads(&self, target: Target, branch: BranchId) -> Result<Vec<OpId>> {
        self.run_view(|view| view.heads(target, branch))
    }

    /// Whether this document has a stage-12 capacity hold.
    pub fn is_held(&self, doc: &DocId) -> Result<bool> {
        self.active()?;
        Ok(self.held.contains(doc))
    }
}

/// One redb read transaction shared by several queries.
pub struct ReadView<'a> {
    #[cfg(feature = "testkit")]
    txn: redb::ReadTransaction,
    rows: ReadRows,
    store: &'a Store,
    // The direct Store entry has already admitted its operation. An
    // obtained view admits each method independently on the same cut.
    check_stop: bool,
}

#[cfg(feature = "testkit")]
impl ReadView<'_> {
    /// Tests membership on the supplied op's dependency sets at this cut.
    pub fn test_membership(&self, id: OpId, op: &Op, target: OpId, replay: bool) -> Result<bool> {
        use crate::rules::Probes;
        self.read(|rows| {
            let cx = super::probes::Context::new(rows, &self.store.versions, id, op)
                .observed(&self.store.observations);
            if replay {
                cx.in_replay_past(&id, &target)
            } else {
                cx.in_ledger_past(&id, &target)
            }
        })
    }

    /// Tests revocation at the supplied op's dependencies.
    pub fn test_revoked(&self, id: OpId, op: &Op, grant: OpId) -> Result<bool> {
        use crate::rules::Probes;
        self.read(|rows| {
            super::probes::Context::new(rows, &self.store.versions, id, op)
                .observed(&self.store.observations)
                .revoked_in_ledger_past(&id, &grant)
        })
    }

    /// Tests the production antichain decision with the handle's shadow.
    pub fn test_antichain(
        &self,
        id: OpId,
        op: &Op,
        frontier: &deve_model::Frontier,
    ) -> Result<bool> {
        use crate::rules::Probes;
        self.read(|rows| {
            super::probes::Context::new(rows, &self.store.versions, id, op)
                .observed(&self.store.observations)
                .is_antichain(frontier)
        })
    }

    /// Measures either antichain check independently using the same read cut.
    pub fn test_antichain_work(
        &self,
        frontier: &deve_model::Frontier,
        scan: bool,
    ) -> Result<(bool, super::QueryWork)> {
        use super::reach::Check;
        self.read(|rows| {
            let query = Query::new(rows, Index::L).measured();
            let answer = query.antichain(
                frontier,
                Some(if scan { Check::Scan } else { Check::Literal }),
            )?;
            Ok((answer, query.work()))
        })
    }

    /// Measures the NotInPast check independently of NotAntichain.
    pub fn test_anchor_past(
        &self,
        frontier: &deve_model::Frontier,
        op: &Op,
    ) -> Result<(bool, super::QueryWork)> {
        self.read(|rows| {
            let query = Query::new(rows, Index::L).measured();
            for &target in frontier.iter() {
                if !query.member(op, target)? {
                    return Ok((false, query.work()));
                }
            }
            Ok((true, query.work()))
        })
    }
}

impl ReadView<'_> {
    /// The tree or document's visible heads at this cut, ordered by OpId.
    pub fn heads(&self, target: Target, branch: BranchId) -> Result<Vec<OpId>> {
        self.read(|rows| {
            let heads = |branch| rows.suffixes::<32>(Tab::Heads, &heads_prefix(target, branch));
            let mut result: Vec<_> = heads(branch)?.into_iter().map(OpId).collect();
            if branch == BranchId::MAIN {
                return Ok(result);
            }
            let query = Query::new(rows, Index::R);
            // Reuse the proposal prefix of the sorted Vec result and run
            // the shadow check at each probe, without building a Frontier.
            let branch_heads = result.len();
            for main in heads(BranchId::MAIN)?.into_iter().map(OpId) {
                let mut covered = false;
                for &head in &result[..branch_heads] {
                    let found = query.head_covers(head, main)?;
                    #[cfg(feature = "testkit")]
                    if self.store.observations.shadow {
                        let op = self
                            .op_at(rows, &head)?
                            .ok_or(StoreError::StoreCorrupt("head op"))?;
                        super::probes::Context::new(rows, &self.store.versions, head, &op)
                            .observed(&self.store.observations)
                            .shadow_head(main, found);
                    }
                    if found {
                        covered = true;
                        break;
                    }
                }
                if !covered {
                    result.push(main);
                }
            }
            result.sort_unstable();
            Ok(result)
        })
    }

    fn read<T>(&self, read: impl FnOnce(&ReadRows) -> Result<T>) -> Result<T> {
        if self.check_stop {
            self.store.run_read(|| read(&self.rows))
        } else {
            read(&self.rows)
        }
    }

    fn kept<T>(
        rows: &ReadRows,
        id: &OpId,
        read: impl FnOnce(&[u8]) -> Result<T>,
    ) -> Result<Option<T>> {
        let Some(record) = rows.record(id)? else {
            return Ok(None);
        };
        let value = rows.frame(id, &record)?;
        Ok(Some(read(value.value())?))
    }

    /// The recorded state of a known operation.
    pub fn state(&self, id: &OpId) -> Result<Option<State>> {
        self.read(|rows| Ok(rows.record(id)?.map(|r| r.state)))
    }

    /// The signature of the first valid copy.
    pub fn kept_signature(&self, id: &OpId) -> Result<Option<[u8; 64]>> {
        self.read(|rows| {
            Self::kept(rows, id, |value| {
                let frame = parse_frame(bytes::payload(value)?)
                    .map_err(|_| StoreError::StoreCorrupt("kept frame"))?;
                Ok(*frame.signature)
            })
        })
    }

    /// The canonical body as first received.
    pub fn kept_body(&self, id: &OpId) -> Result<Option<Vec<u8>>> {
        self.read(|rows| {
            Self::kept(rows, id, |value| {
                let frame = parse_frame(bytes::payload(value)?)
                    .map_err(|_| StoreError::StoreCorrupt("kept frame"))?;
                Ok(frame.body.to_vec())
            })
        })
    }

    /// The decoded op of a known ID.
    pub fn op(&self, id: &OpId) -> Result<Option<Op>> {
        self.read(|rows| self.op_at(rows, id))
    }

    fn op_at(&self, rows: &ReadRows, id: &OpId) -> Result<Option<Op>> {
        Self::kept(rows, id, |value| {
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
pub(super) type TableRows = Vec<(Vec<u8>, Vec<u8>)>;

#[cfg(feature = "testkit")]
impl Store {
    /// An all-branch diagnostic of a document's admitted ops.
    pub fn text(&self, doc: &DocId) -> Result<Option<String>> {
        self.run_view(|view| view.text(doc))
    }

    /// The same all-branch diagnostics as the reference snapshot.
    pub fn snapshot(&self) -> Result<crate::Snapshot> {
        self.run_view(|view| view.snapshot())
    }

    /// Sorted raw rows for storage-layout assertions.
    pub fn table_rows(&self, name: &str) -> Result<TableRows> {
        self.run_view(|view| view.table_rows(name))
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
            let text = self
                .store
                .observations
                .load(|| super::engine::load_text(rows, &self.store.versions, *doc))?;
            #[cfg(feature = "testkit")]
            super::crash::barrier(Point::ReadTextInstall);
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
                let text = self
                    .store
                    .observations
                    .load(|| super::engine::load_text(rows, &self.store.versions, doc))?
                    .replica;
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
        self.read(|rows| {
            if super::folder::TABLES.contains(&name) {
                return super::folder::View::open(&self.txn)?.raw(name);
            }
            let tab = Tab::ALL
                .iter()
                .copied()
                .find(|t| t.name() == name)
                .ok_or(StoreError::StoreCorrupt("unknown test table"))?;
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
