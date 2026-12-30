//! S1 primary rows and common table reads.

mod admission;

use super::bytes::{self, Reader};
use super::{Limits, Result, StoreError};
use crate::layout::kind;
use crate::rules::{OpHeader, OpKind};
use crate::state::created_kind;
use crate::{AnchorFault, Hold, Level, Rejection, State};
use deve_model::{ActorId, BranchId, DocId, NodeKind, Op, OpId, Payload, Target};
use redb::{
    AccessGuard, ReadOnlyTable, ReadTransaction, ReadableTable, ReadableTableMetadata, Table,
    TableDefinition, WriteTransaction,
};
use std::ops::Index;

macro_rules! tables {
    (
        primary { $($primary:ident = $pname:literal),+ $(,)? }
        derived { $($derived:ident = $dname:literal),+ $(,)? }
    ) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(super) enum Tab { $($primary,)+ $($derived,)+ }

        impl Tab {
            pub(super) const PRIMARY: &[Self] = &[$(Self::$primary,)+];
            pub(super) const DERIVED: &[Self] = &[$(Self::$derived,)+];
            pub(super) const ALL: &[Self] = &[$(Self::$primary,)+ $(Self::$derived,)+];
            pub(super) fn name(self) -> &'static str {
                match self { $(Self::$primary => $pname,)+ $(Self::$derived => $dname,)+ }
            }
        }
    };
}

tables! {
    primary {
        Meta = "meta", Ops = "ops", DagLog = "dag_log", Pending = "pending_frames",
        Requests = "requests", Chunks = "request_chunks", RejectedSeen = "rejected_seen",
        Aliases = "aliases",
    }
    derived {
        Heights = "heights", HistoryOrder = "history_order", Intents = "intents",
        Docs = "docs", Waiting = "waiting", Grants = "grants_by_grantee",
        Revocations = "revocations_by_grant", Levels = "control_levels", Heads = "heads",
        Counters = "counters", Delivery = "delivery", ClaimOps = "claim_ops",
        ReachLOp = "reach_L_op", ReachROp = "reach_R_op",
        ReachLNode = "reach_L_node", ReachRNode = "reach_R_node",
        ReachLChain = "reach_L_chain", ReachRChain = "reach_R_chain",
        ReachLRevoke = "reach_L_revoke",
    }
}

pub(super) type Key = &'static [u8];
pub(super) type Value = &'static [u8];
pub(super) type ReadTable = ReadOnlyTable<Key, Value>;
pub(super) type WriteTable<'a> = Table<'a, Key, Value>;
pub(super) type ReadRows = Rows<ReadTable>;
pub(super) type WriteRows<'a> = Rows<WriteTable<'a>>;

impl Tab {
    const ADMISSION: [Self; 3] = [Self::Heights, Self::HistoryOrder, Self::Intents];

    pub(super) fn definition(self) -> TableDefinition<'static, Key, Value> {
        TableDefinition::new(self.name())
    }

    pub(super) fn open(self, txn: &ReadTransaction) -> Result<ReadTable> {
        txn.open_table(self.definition()).map_err(|e| match e {
            redb::TableError::TableDoesNotExist(_) if Self::ADMISSION.contains(&self) => {
                StoreError::DerivedMissing
            }
            redb::TableError::TableDoesNotExist(_) => StoreError::StoreCorrupt(self.name()),
            other => other.into(),
        })
    }
}

pub(super) struct Rows<T> {
    tables: Vec<T>,
    edit: Option<Box<admission::Batch>>,
    pub(super) pool: super::reach::Pool,
    #[cfg(feature = "testkit")]
    pub(super) pre_d78: bool,
}

impl<T> Index<Tab> for Rows<T> {
    type Output = T;
    fn index(&self, tab: Tab) -> &T {
        &self.tables[tab as usize]
    }
}

impl ReadRows {
    pub(super) fn check_admission_counts(&self) -> Result<()> {
        let admitted = self[Tab::DagLog].len()?;
        for tab in Tab::ADMISSION {
            if self[tab].len()? != admitted {
                return Err(StoreError::DerivedMissing);
            }
        }
        Ok(())
    }

    pub(super) fn read(txn: &ReadTransaction) -> Result<Self> {
        let tables = Tab::ALL
            .iter()
            .map(|t| t.open(txn))
            .collect::<Result<_>>()?;
        Ok(Self {
            tables,
            edit: None,
            pool: Default::default(),
            #[cfg(feature = "testkit")]
            pre_d78: false,
        })
    }
}

impl<'a> WriteRows<'a> {
    pub(super) fn write(txn: &'a WriteTransaction) -> Result<Self> {
        let tables = Tab::ALL
            .iter()
            .map(|t| Ok(txn.open_table(t.definition())?))
            .collect::<Result<_>>()?;
        Ok(Self {
            tables,
            edit: None,
            pool: Default::default(),
            #[cfg(feature = "testkit")]
            pre_d78: false,
        })
    }

    pub(super) fn put(&mut self, tab: Tab, key: &[u8], value: &[u8]) -> Result<()> {
        self.tables[tab as usize].insert(key, value)?;
        #[cfg(all(test, feature = "testkit"))]
        super::tests::observation::put(tab);
        #[cfg(feature = "store-metrics")]
        if super::metrics_rebuild::counting() && tab.name().starts_with("reach_") {
            super::metrics_rebuild::count(2);
        }
        Ok(())
    }

    pub(super) fn remove(&mut self, tab: Tab, key: &[u8]) -> Result<()> {
        self.tables[tab as usize].remove(key)?;
        Ok(())
    }

    pub(super) fn clear(&mut self, tab: Tab) -> Result<()> {
        self.tables[tab as usize].retain(|_, _| false)?;
        Ok(())
    }

    pub(super) fn claim_tables(
        &mut self,
    ) -> (&WriteTable<'a>, &WriteTable<'a>, &mut WriteTable<'a>) {
        let [requests, chunks, claims] = self
            .tables
            .get_disjoint_mut([
                Tab::Requests as usize,
                Tab::Chunks as usize,
                Tab::ClaimOps as usize,
            ])
            .expect("distinct request tables");
        (requests, chunks, claims)
    }
}

pub(super) fn check_frame_count<T: ReadableTable<Key, Value>>(rows: &Rows<T>) -> Result<()> {
    let dag_log = rows[Tab::DagLog].len()?;
    let pending = rows[Tab::Pending].len()?;
    let ops = rows[Tab::Ops].len()?;
    #[cfg(feature = "store-metrics")]
    super::metrics_open::primary_counts(ops, dag_log, pending);
    if dag_log.checked_add(pending) != Some(ops) {
        return Err(StoreError::StoreCorrupt("ops frame count"));
    }
    Ok(())
}

#[cfg(feature = "testkit")]
thread_local! {
    pub(super) static REQUIRED_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl<T: ReadableTable<Key, Value>> Rows<T> {
    pub(super) fn required(&self, tab: Tab, key: &[u8]) -> Result<AccessGuard<'_, Value>> {
        #[cfg(feature = "testkit")]
        REQUIRED_READS.set(REQUIRED_READS.get().wrapping_add(1));
        self[tab]
            .get(key)?
            .ok_or(StoreError::StoreCorrupt(tab.name()))
    }

    pub(super) fn staged(&self, id: &OpId) -> Option<&(OpRecord, u64)> {
        self.edit.as_ref()?.rows.get(id)
    }

    pub(super) fn record(&self, id: &OpId) -> Result<Option<OpRecord>> {
        if let Some((record, _)) = self.staged(id) {
            return Ok(Some(*record));
        }
        let row = self[Tab::Ops].get(id.0.as_slice())?;
        #[cfg(feature = "store-metrics")]
        if row.is_some() {
            super::metrics_rebuild::count(1);
        }
        row.map(|row| OpRecord::decode(row.value())).transpose()
    }

    pub(super) fn is_admitted(&self, id: &OpId) -> Result<bool> {
        #[cfg(all(test, feature = "testkit"))]
        super::tests::observation::admission_read();
        Ok(self
            .record(id)?
            .is_some_and(|row| row.state == State::Admitted))
    }

    pub(super) fn frame(&self, id: &OpId, record: &OpRecord) -> Result<AccessGuard<'_, Value>> {
        let frame = match record.seq {
            Some(seq) => self.required(Tab::DagLog, &log_key(record.header.target, seq)),
            None => self.required(Tab::Pending, &id.0),
        };
        #[cfg(feature = "store-metrics")]
        if frame.is_ok() {
            super::metrics_rebuild::count(0);
        }
        #[cfg(feature = "testkit")]
        if frame.is_ok() {
            super::testkit::dependency_frame(*id);
        }
        frame
    }

    pub(super) fn docs(&self, doc: DocId) -> Result<DocRow> {
        self[Tab::Docs]
            .get(doc.0.as_slice())?
            .map_or(Ok(DocRow::default()), |row| DocRow::decode(row.value()))
    }

    pub(super) fn level(&self, id: &OpId) -> Result<Option<(Level, ActorId)>> {
        self[Tab::Levels]
            .get(id.0.as_slice())?
            .map(|row| {
                let mut r = Reader::versioned(row.value())?;
                let author = ActorId(r.array()?);
                let level = match r.u8()? {
                    1 => Level::UndoOwn,
                    2 => Level::UndoAny,
                    _ => return Err(StoreError::StoreCorrupt("control level")),
                };
                r.finish()?;
                Ok((level, author))
            })
            .transpose()
    }

    pub(super) fn suffixes<const N: usize>(&self, tab: Tab, prefix: &[u8]) -> Result<Vec<[u8; N]>> {
        let mut out = Vec::new();
        for result in self[tab].range(prefix..)? {
            #[cfg(feature = "testkit")]
            if matches!(tab, Tab::Chunks) {
                super::testkit::chunk_access();
            }
            let (key, _) = result?;
            let Some(suffix) = key.value().strip_prefix(prefix) else {
                break;
            };
            out.push(bytes::fixed(suffix)?);
        }
        Ok(out)
    }
}

pub(super) fn pair(a: &[u8; 32], b: &[u8; 32]) -> [u8; 64] {
    let mut key = [0; 64];
    key[..32].copy_from_slice(a);
    key[32..].copy_from_slice(b);
    key
}

pub(super) fn log_key(target: Target, seq: u64) -> [u8; 41] {
    let mut key = [0; 41];
    key[..33].copy_from_slice(&bytes::dag(target));
    key[33..].copy_from_slice(&seq.to_be_bytes());
    key
}

pub(super) fn history_key(target: Target, height: u64, id: OpId) -> [u8; 73] {
    let mut key = [0; 73];
    key[..33].copy_from_slice(&bytes::dag(target));
    key[33..41].copy_from_slice(&height.to_be_bytes());
    key[41..].copy_from_slice(&id.0);
    key
}

fn intent_key(intent: deve_model::IntentKey, target: Target, id: OpId) -> [u8; 113] {
    let mut key = [0; 113];
    key[..32].copy_from_slice(&intent.author.0);
    key[32..48].copy_from_slice(&intent.intent.0);
    key[48..81].copy_from_slice(&bytes::dag(target));
    key[81..].copy_from_slice(&id.0);
    key
}

pub(super) fn heads_prefix(target: Target, branch: BranchId) -> [u8; 49] {
    let mut key = [0; 49];
    key[..33].copy_from_slice(&bytes::dag(target));
    key[33..].copy_from_slice(&branch.0);
    key
}

pub(super) fn head_key(prefix: &[u8; 49], id: OpId) -> [u8; 81] {
    let mut row = [0; 81];
    row[..49].copy_from_slice(prefix);
    row[49..].copy_from_slice(&id.0);
    row
}

#[derive(Clone, Copy, Default)]
pub(super) struct DocRow {
    pub(super) next_seq: u64,
    pub(super) held: bool,
}

impl DocRow {
    pub(super) fn decode(value: &[u8]) -> Result<Self> {
        let mut r = Reader::versioned(value)?;
        let row = Self {
            next_seq: r.u64()?,
            held: r.flag()?,
        };
        r.finish()?;
        if row.next_seq == 0 && !row.held {
            return Err(StoreError::StoreCorrupt("empty docs row"));
        }
        Ok(row)
    }

    pub(super) fn put(self, rows: &mut WriteRows<'_>, doc: DocId) -> Result<()> {
        if self.next_seq == 0 && !self.held {
            return rows.remove(Tab::Docs, &doc.0);
        }
        let mut w = bytes::writer(10);
        w.u64(self.next_seq);
        w.u8(u8::from(self.held));
        rows.put(Tab::Docs, &doc.0, &w.finish())
    }
}

impl Limits {
    pub(super) fn encode(self) -> Vec<u8> {
        let mut w = bytes::writer(25);
        for n in self.fields() {
            w.u64(n);
        }
        w.finish()
    }

    pub(super) fn decode(value: &[u8]) -> Result<Self> {
        let mut r = Reader::versioned(value)?;
        let limits = Self {
            events: r.u64()?,
            chars: r.u64()?,
            parent_links: r.u64()?,
        };
        r.finish()?;
        Ok(limits)
    }
}

pub(super) fn header(op: &Op) -> OpHeader {
    let kind = match op.payload {
        Payload::Insert { .. } => OpKind::Insert,
        Payload::Delete { .. } => OpKind::Delete,
        Payload::Move(_) => OpKind::Move,
        Payload::Undo { .. } => OpKind::Undo,
        Payload::Revert { .. } => OpKind::Revert,
        Payload::Anchor(_) => OpKind::Anchor,
        Payload::Grant(_) => OpKind::Grant,
        Payload::Revocation(_) => OpKind::Revocation,
    };
    OpHeader {
        rules: op.rules,
        target: op.target,
        branch: op.branch,
        kind,
        creates: created_kind(&op.payload),
    }
}

#[derive(Clone, Copy)]
pub(super) struct OpRecord {
    pub(super) header: OpHeader,
    pub(super) state: State,
    pub(super) seq: Option<u64>,
    pub(super) received: Option<u64>,
}

impl OpRecord {
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut w = bytes::writer(96);
        let (state, reason) = match self.state {
            State::Admitted => (0, None),
            State::Parked => (1, None),
            State::Held(hold) => (2, Some(hold.name())),
            State::Rejected(rejection) => (3, Some(rejection.name())),
        };
        w.u8(state);
        w.u8(u8::from(reason.is_some()));
        if let Some(reason) = reason {
            w.str(reason);
        }
        w.u16(self.header.rules);
        w.u8(match self.header.kind {
            OpKind::Insert => kind::INSERT,
            OpKind::Delete => kind::DELETE,
            OpKind::Move => kind::MOVE,
            OpKind::Undo => kind::UNDO,
            OpKind::Revert => kind::REVERT,
            OpKind::Anchor => kind::ANCHOR,
            OpKind::Grant => kind::GRANT,
            OpKind::Revocation => kind::REVOCATION,
        });
        w.u8(match self.header.creates {
            None => 0,
            Some(NodeKind::Dir) => 1,
            Some(NodeKind::Doc) => 2,
        });
        w.bytes(&bytes::dag(self.header.target));
        w.bytes(&self.header.branch.0);
        bytes::put_time(&mut w, self.seq);
        bytes::put_time(&mut w, self.received);
        w.finish()
    }

    pub(super) fn decode(value: &[u8]) -> Result<Self> {
        let mut r = Reader::versioned(value)?;
        let tag = r.u8()?;
        let reason = if r.flag()? { Some(r.str()?) } else { None };
        let state = match (tag, reason) {
            (0, None) => State::Admitted,
            (1, None) => State::Parked,
            (2, Some("DependsOnHeld")) => State::Held(Hold::DependsOnHeld),
            (2, Some("CapacityExceeded")) => State::Held(Hold::CapacityExceeded),
            (3, Some(reason)) => State::Rejected(rejection(reason)?),
            _ => return Err(StoreError::StoreCorrupt("op state")),
        };
        let rules = r.u16()?;
        let kind = match r.u8()? {
            kind::INSERT => OpKind::Insert,
            kind::DELETE => OpKind::Delete,
            kind::MOVE => OpKind::Move,
            kind::UNDO => OpKind::Undo,
            kind::REVERT => OpKind::Revert,
            kind::ANCHOR => OpKind::Anchor,
            kind::GRANT => OpKind::Grant,
            kind::REVOCATION => OpKind::Revocation,
            _ => return Err(StoreError::StoreCorrupt("op kind")),
        };
        let creates = match r.u8()? {
            0 => None,
            1 if kind == OpKind::Move => Some(NodeKind::Dir),
            2 if kind == OpKind::Move => Some(NodeKind::Doc),
            _ => return Err(StoreError::StoreCorrupt("created kind")),
        };
        let target = bytes::target(r.array()?)?;
        let branch = BranchId(r.array()?);
        let seq = r.option(Reader::u64)?;
        let received = r.option(Reader::u64)?;
        r.finish()?;
        if (state == State::Admitted) != seq.is_some() {
            return Err(StoreError::StoreCorrupt("op sequence"));
        }
        Ok(Self {
            header: OpHeader {
                rules,
                target,
                branch,
                kind,
                creates,
            },
            state,
            seq,
            received,
        })
    }
}

fn rejection(name: &str) -> Result<Rejection> {
    use Rejection::*;
    const REASONS: &[Rejection] = &[
        DependsOnRejected,
        RulesVersionRegression,
        WrongParentDag,
        BranchViolation,
        UnknownDocument,
        InvalidRevert,
        InvalidRevocation,
        InvalidAnchor(AnchorFault::NotInPast),
        InvalidAnchor(AnchorFault::NotAntichain),
        InvalidAnchor(AnchorFault::NotVisible),
        Unauthorized(crate::Unauthorized::RootOnly),
        Unauthorized(crate::Unauthorized::RootCannotWrite),
        Unauthorized(crate::Unauthorized::GrantNotInPast),
        Unauthorized(crate::Unauthorized::NotAGrant),
        Unauthorized(crate::Unauthorized::SignerMismatch),
        Unauthorized(crate::Unauthorized::AuthorNotGranted),
        Unauthorized(crate::Unauthorized::BranchNotGranted),
        Unauthorized(crate::Unauthorized::CapabilityNotGranted),
        Unauthorized(crate::Unauthorized::Revoked),
        OutOfRange,
        EmptyUndo,
        UnknownNode,
        NotADirectory,
    ];
    REASONS
        .iter()
        .copied()
        .find(|r| r.name() == name)
        .ok_or(StoreError::StoreCorrupt("rejection name"))
}
