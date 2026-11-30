//! The redb store of the B6 prototype (`docs/work/1b-b6.md`, "The
//! prototype"): the four tables, the fixed-width header of an op, the
//! database configuration, cold loads and the content digest.
//!
//! # Tables
//!
//! | Table | Key | Value |
//! |---|---|---|
//! | [`OPS`] | `OpId` | [`Header`], [`HEADER_LEN`] bytes |
//! | [`DOC_OPS`] | `(log, seq)` as `log ‖ seq` (big-endian) | the frame as received |
//! | [`DOCS`] | `log` | [`LogEntry`]: kind, name, op count |
//! | [`META`] | name | the descriptor, the authority index, setup data |
//!
//! # Logs and `seq`
//!
//! Every stored op is in exactly one *log*, named by a 32-byte key:
//!
//! - an admitted op on `Doc(d)` is in the log `d`;
//! - an admitted tree op in [`TREE_LOG`] (`NodeId::ROOT`'s bytes) and an
//!   admitted repository op in [`REPO_LOG`] (`NodeId::TRASH`'s bytes). No
//!   document has either ID: a creating move whose `OpId` is a reserved node
//!   is `ReservedNode` at stage 3;
//! - a rejected op, whatever its target, in [`REJECTED_LOG`]. A document's
//!   log therefore holds only admitted ops, and a cold load replays it
//!   without consulting [`OPS`]. No document has this ID either, short of a
//!   SHA-256 preimage.
//!
//! **Invariant (causal logs).** `seq` counts from 0 in arrival order within
//! a log. An op is admitted only after every dependency was admitted
//! (stage 7), so within a document's log every own-DAG parent of an op has
//! a smaller `seq`: one ascending range scan is a causal order.

use anyhow::{Context, Result, anyhow, bail};
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_ledger::{AnchorFault, Level, Rejection, Unauthorized, decode_body, op_id, parse_frame};
use deve_model::{
    BranchId, DocId, NodeKind, NodeRef, Op, OpId, Payload, Target, TextEvent, TextOp,
};
use redb::{Builder, Database, ReadableDatabase, ReadableTable, TableDefinition};
use std::collections::BTreeSet;
use std::path::Path;

/// `OpId → Header`.
pub const OPS: TableDefinition<&[u8; 32], &[u8; HEADER_LEN]> = TableDefinition::new("ops");
/// `log ‖ seq → frame`.
pub const DOC_OPS: TableDefinition<&[u8; 36], &[u8]> = TableDefinition::new("doc_ops");
/// `log → LogEntry`.
pub const DOCS: TableDefinition<&[u8; 32], &[u8]> = TableDefinition::new("docs");
/// `name → bytes`.
pub const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");

/// The log of admitted tree ops.
pub const TREE_LOG: [u8; 32] = [0x00; 32];
/// The log of admitted repository ops.
pub const REPO_LOG: [u8; 32] = [0xff; 32];
/// The log of rejected ops.
pub const REJECTED_LOG: [u8; 32] = {
    let mut k = [0xff; 32];
    k[31] = 0xfe;
    k
};

/// The redb page cache: 64 MiB, a budget line of the memory gate (the
/// default is 1 GiB). Page size and concurrency mode stay at their
/// defaults, 4 KiB and `ExclusiveWriter`.
pub const CACHE_BYTES: usize = 64 * 1024 * 1024;

/// Creates a new database at `path` with the prototype's configuration,
/// and creates the four tables. The path must not exist: the file is
/// created exclusively (`create_new`), so an existing database, perhaps
/// still held by another process, is never replaced (B6 review 13).
pub fn create(path: &Path) -> Result<Database> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("creating {} (it must not exist)", path.display()))?;
    let db = Builder::new()
        .set_cache_size(CACHE_BYTES)
        .create(path)
        .with_context(|| format!("creating {}", path.display()))?;
    let txn = db.begin_write()?;
    txn.open_table(OPS)?;
    txn.open_table(DOC_OPS)?;
    txn.open_table(DOCS)?;
    txn.open_table(META)?;
    txn.commit()?;
    Ok(db)
}

/// Opens an existing database with the prototype's configuration.
pub fn open(path: &Path) -> Result<Database> {
    Builder::new()
        .set_cache_size(CACHE_BYTES)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))
}

/// The `DOC_OPS` key of `(log, seq)`.
pub fn doc_key(log: &[u8; 32], seq: u32) -> [u8; 36] {
    let mut k = [0u8; 36];
    k[..32].copy_from_slice(log);
    k[32..].copy_from_slice(&seq.to_be_bytes());
    k
}

/// The stored state of an op. Parked ops are not stored (they wait in
/// memory, `validate`), and nothing is ever held: a capacity hold is
/// outside the prototype.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stored {
    /// Admitted.
    Admitted,
    /// Rejected at stages 7–11.
    Rejected(Rejection),
}

/// What kind of op, with what stage 9 and 10 read of it later: whether a
/// move creates a `Doc` (rule 3) and the retained level of a control op
/// (undo spec V3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// `Insert`.
    Insert,
    /// `Delete`.
    Delete,
    /// A `Move` creating a node of this kind.
    MoveNew(NodeKind),
    /// A `Move` of an existing node.
    MoveExisting,
    /// `Undo`, with its level once admitted.
    Undo(Option<Level>),
    /// `Revert`, with its level once admitted.
    Revert(Option<Level>),
    /// `Anchor`.
    Anchor,
    /// `Grant`.
    Grant,
    /// `Revocation`.
    Revocation,
}

impl Kind {
    /// The kind of `payload`, with `level` for a control op.
    pub fn of(payload: &Payload, level: Option<Level>) -> Self {
        match payload {
            Payload::Insert { .. } => Self::Insert,
            Payload::Delete { .. } => Self::Delete,
            Payload::Move(m) => match m.child {
                NodeRef::New(k) => Self::MoveNew(k),
                NodeRef::Existing(_) => Self::MoveExisting,
            },
            Payload::Undo { .. } => Self::Undo(level),
            Payload::Revert { .. } => Self::Revert(level),
            Payload::Anchor(_) => Self::Anchor,
            Payload::Grant(_) => Self::Grant,
            Payload::Revocation(_) => Self::Revocation,
        }
    }

    /// Whether this is a control op (`Undo` or `Revert`).
    pub fn is_control(self) -> bool {
        matches!(self, Self::Undo(_) | Self::Revert(_))
    }

    /// The retained level of an admitted control op.
    pub fn level(self) -> Option<Level> {
        match self {
            Self::Undo(l) | Self::Revert(l) => l,
            _ => None,
        }
    }

    fn encode(self) -> (u8, u8) {
        let lv = |l: Option<Level>| match l {
            None => 0,
            Some(Level::UndoOwn) => 1,
            Some(Level::UndoAny) => 2,
        };
        match self {
            Self::Insert => (0x01, 0),
            Self::Delete => (0x02, 0),
            Self::MoveNew(NodeKind::Doc) => (0x03, 1),
            Self::MoveNew(NodeKind::Dir) => (0x03, 2),
            Self::MoveExisting => (0x03, 3),
            Self::Undo(l) => (0x04, lv(l)),
            Self::Revert(l) => (0x05, lv(l)),
            Self::Anchor => (0x10, 0),
            Self::Grant => (0x11, 0),
            Self::Revocation => (0x12, 0),
        }
    }

    fn decode(tag: u8, aux: u8) -> Result<Self> {
        let lv = |a: u8| match a {
            0 => Ok(None),
            1 => Ok(Some(Level::UndoOwn)),
            2 => Ok(Some(Level::UndoAny)),
            _ => Err(anyhow!("bad level byte {a}")),
        };
        Ok(match (tag, aux) {
            (0x01, 0) => Self::Insert,
            (0x02, 0) => Self::Delete,
            (0x03, 1) => Self::MoveNew(NodeKind::Doc),
            (0x03, 2) => Self::MoveNew(NodeKind::Dir),
            (0x03, 3) => Self::MoveExisting,
            (0x04, a) => Self::Undo(lv(a)?),
            (0x05, a) => Self::Revert(lv(a)?),
            (0x10, 0) => Self::Anchor,
            (0x11, 0) => Self::Grant,
            (0x12, 0) => Self::Revocation,
            _ => bail!("bad kind bytes {tag:#04x} {aux}"),
        })
    }
}

/// Every rejection the store can record, in code order: the code of
/// `REJECTIONS[i]` is `i + 1`.
const REJECTIONS: [Rejection; 23] = [
    Rejection::DependsOnRejected,
    Rejection::RulesVersionRegression,
    Rejection::WrongParentDag,
    Rejection::BranchViolation,
    Rejection::UnknownDocument,
    Rejection::InvalidRevert,
    Rejection::InvalidRevocation,
    Rejection::InvalidAnchor(AnchorFault::NotInPast),
    Rejection::InvalidAnchor(AnchorFault::NotAntichain),
    Rejection::InvalidAnchor(AnchorFault::NotVisible),
    Rejection::Unauthorized(Unauthorized::RootOnly),
    Rejection::Unauthorized(Unauthorized::RootCannotWrite),
    Rejection::Unauthorized(Unauthorized::GrantNotInPast),
    Rejection::Unauthorized(Unauthorized::NotAGrant),
    Rejection::Unauthorized(Unauthorized::SignerMismatch),
    Rejection::Unauthorized(Unauthorized::AuthorNotGranted),
    Rejection::Unauthorized(Unauthorized::BranchNotGranted),
    Rejection::Unauthorized(Unauthorized::CapabilityNotGranted),
    Rejection::Unauthorized(Unauthorized::Revoked),
    Rejection::OutOfRange,
    Rejection::EmptyUndo,
    Rejection::UnknownNode,
    Rejection::NotADirectory,
];

fn rejection_code(r: Rejection) -> u8 {
    let i = REJECTIONS
        .iter()
        .position(|&x| x == r)
        .expect("REJECTIONS lists every rejection");
    (i + 1) as u8
}

/// The summary id of an op with no authority summary (a rejected op).
pub const NO_SUMMARY: u32 = u32::MAX;

/// The `ops` value of one stored op (`docs/work/1b-b6.md`, "redb
/// tables"): state, rules version, kind, target, branch, authority summary
/// id, and the op's `(log, seq)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Header {
    /// Admitted or rejected.
    pub state: Stored,
    /// The rules version.
    pub rules: u16,
    /// The kind, with the retained level of a control op.
    pub kind: Kind,
    /// The DAG.
    pub target: Target,
    /// The branch.
    pub branch: BranchId,
    /// The interned id of `S(o)` (`authority`); [`NO_SUMMARY`] for a
    /// rejected op.
    pub summary: u32,
    /// The op's log.
    pub log: [u8; 32],
    /// Its position in the log.
    pub seq: u32,
}

/// Bytes of an encoded [`Header`].
pub const HEADER_LEN: usize = 95;

impl Header {
    /// The fixed-width encoding:
    /// `state u8 ‖ rejection u8 ‖ rules u16 ‖ kind u8 ‖ aux u8 ‖ target u8 ‖
    /// doc [32] ‖ branch [16] ‖ summary u32 ‖ log [32] ‖ seq u32`,
    /// big-endian.
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut h = [0u8; HEADER_LEN];
        match self.state {
            Stored::Admitted => {}
            Stored::Rejected(r) => {
                h[0] = 1;
                h[1] = rejection_code(r);
            }
        }
        h[2..4].copy_from_slice(&self.rules.to_be_bytes());
        let (tag, aux) = self.kind.encode();
        h[4] = tag;
        h[5] = aux;
        match self.target {
            Target::Repository => h[6] = 0,
            Target::Tree => h[6] = 1,
            Target::Doc(d) => {
                h[6] = 2;
                h[7..39].copy_from_slice(&d.0);
            }
        }
        h[39..55].copy_from_slice(&self.branch.0);
        h[55..59].copy_from_slice(&self.summary.to_be_bytes());
        h[59..91].copy_from_slice(&self.log);
        h[91..95].copy_from_slice(&self.seq.to_be_bytes());
        h
    }

    /// Decodes [`Header::encode`]'s bytes.
    pub fn decode(h: &[u8; HEADER_LEN]) -> Result<Self> {
        let state = match h[0] {
            0 => Stored::Admitted,
            1 => Stored::Rejected(
                *REJECTIONS
                    .get(usize::from(h[1]).wrapping_sub(1))
                    .ok_or_else(|| anyhow!("bad rejection code {}", h[1]))?,
            ),
            s => bail!("bad state byte {s}"),
        };
        let target = match h[6] {
            0 => Target::Repository,
            1 => Target::Tree,
            2 => Target::Doc(deve_model::NodeId(h[7..39].try_into()?)),
            t => bail!("bad target byte {t}"),
        };
        Ok(Self {
            state,
            rules: u16::from_be_bytes([h[2], h[3]]),
            kind: Kind::decode(h[4], h[5])?,
            target,
            branch: BranchId(h[39..55].try_into()?),
            summary: u32::from_be_bytes(h[55..59].try_into()?),
            log: h[59..91].try_into()?,
            seq: u32::from_be_bytes(h[91..95].try_into()?),
        })
    }
}

/// What a log is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogKind {
    /// A document.
    Doc,
    /// A directory (no ops of its own; listed for completeness).
    Dir,
    /// [`TREE_LOG`].
    Tree,
    /// [`REPO_LOG`].
    Repository,
    /// [`REJECTED_LOG`].
    Rejected,
}

/// The `docs` value of a log: its kind, its name (a node's name under its
/// first parent; empty for the other logs) and how many ops it holds.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LogEntry {
    /// The kind.
    pub kind: LogKind,
    /// The ops in the log so far: the next op's `seq`.
    pub ops: u32,
    /// The node's name.
    pub name: String,
}

impl LogEntry {
    /// `kind u8 ‖ ops u32 ‖ name`.
    pub fn encode(&self) -> Vec<u8> {
        let k = match self.kind {
            LogKind::Doc => 1,
            LogKind::Dir => 2,
            LogKind::Tree => 0x10,
            LogKind::Repository => 0x11,
            LogKind::Rejected => 0x12,
        };
        let mut v = Vec::with_capacity(5 + self.name.len());
        v.push(k);
        v.extend_from_slice(&self.ops.to_be_bytes());
        v.extend_from_slice(self.name.as_bytes());
        v
    }

    /// Decodes [`LogEntry::encode`]'s bytes.
    pub fn decode(b: &[u8]) -> Result<Self> {
        if b.len() < 5 {
            bail!("short docs entry");
        }
        let kind = match b[0] {
            1 => LogKind::Doc,
            2 => LogKind::Dir,
            0x10 => LogKind::Tree,
            0x11 => LogKind::Repository,
            0x12 => LogKind::Rejected,
            k => bail!("bad log kind {k}"),
        };
        Ok(Self {
            kind,
            ops: u32::from_be_bytes(b[1..5].try_into()?),
            name: String::from_utf8(b[5..].to_vec())?,
        })
    }
}

/// The text event of a decoded text op, or `None` for another kind.
pub fn text_event(id: OpId, op: &Op) -> Option<TextEvent> {
    let text = match &op.payload {
        Payload::Insert { pos, text } => TextOp::Insert {
            pos: *pos,
            text: text.clone(),
        },
        Payload::Delete { pos, len } => TextOp::Delete {
            pos: *pos,
            len: *len,
        },
        Payload::Undo { target } => TextOp::Undo { target: *target },
        Payload::Revert { targets } => TextOp::Revert {
            targets: targets.clone(),
        },
        _ => return None,
    };
    Some(TextEvent {
        id,
        author: op.author,
        intent: op.intent,
        text_parents: op.parents.clone(),
        auth_deps: op.auth_deps.clone(),
        op: text,
    })
}

/// Decodes a stored frame: stages 1–3 only. The signature was verified on
/// admission, and the store is trusted, so it is not verified again.
pub fn decode_stored(frame: &[u8]) -> Result<(OpId, Op)> {
    let f = parse_frame(frame).map_err(|e| anyhow!("stored frame: {e}"))?;
    let d = decode_body(f.body).map_err(|e| anyhow!("stored body: {e}"))?;
    Ok((d.id, d.op))
}

/// A document replayed from its log: the replica, its frontier, and the
/// number of ops replayed.
pub struct Loaded {
    /// The text replica.
    pub text: EgWalkerText,
    /// The frontier of the replayed version.
    pub frontier: BTreeSet<OpId>,
    /// Ops replayed.
    pub ops: u32,
}

/// Replays the log of `doc` from `table` (the `DOC_OPS` table of a read or
/// write transaction) with one ascending range scan.
///
/// **Precondition:** the causal-log invariant (module docs), so the scan is
/// a causal order and every apply succeeds. **Postcondition:** `frontier` is
/// the set of maximal ops: each op removes its parents and adds itself,
/// which is exact because a parent of a later op is never maximal again.
pub fn load_doc<T: ReadableTable<&'static [u8; 36], &'static [u8]>>(
    table: &T,
    doc: DocId,
) -> Result<Loaded> {
    let mut text = EgWalkerText::new();
    let mut frontier = BTreeSet::new();
    let mut ops = 0u32;
    let lo = doc_key(&doc.0, 0);
    let hi = doc_key(&doc.0, u32::MAX);
    for entry in table.range(&lo..=&hi)? {
        let (_, v) = entry?;
        let (id, op) = decode_stored(v.value())?;
        let event = text_event(id, &op).context("a non-text op in a document's log")?;
        text.apply(&event)
            .map_err(|e| anyhow!("cold load of a stored op failed: {e}"))?;
        for p in op.parents.iter() {
            frontier.remove(p);
        }
        frontier.insert(id);
        ops += 1;
    }
    Ok(Loaded {
        text,
        frontier,
        ops,
    })
}

/// A digest of the database's contents (not its file bytes): a hash chain
/// over every entry of every table, tables in a fixed order and entries in
/// key order. Each link is `op_id(prev ‖ table ‖ len(k) ‖ k ‖ len(v) ‖ v)`,
/// the tagged SHA-256 of `deve-ledger` used as a plain hash.
pub fn content_digest(db: &Database) -> Result<[u8; 32]> {
    fn link(h: &mut [u8; 32], table: u8, k: &[u8], v: &[u8]) {
        let mut buf = Vec::with_capacity(32 + 1 + 8 + k.len() + v.len());
        buf.extend_from_slice(h);
        buf.push(table);
        buf.extend_from_slice(&(k.len() as u32).to_be_bytes());
        buf.extend_from_slice(k);
        buf.extend_from_slice(&(v.len() as u32).to_be_bytes());
        buf.extend_from_slice(v);
        *h = op_id(&buf).0;
    }
    let txn = db.begin_read()?;
    let mut h = [0u8; 32];
    for e in txn.open_table(OPS)?.range(..)? {
        let (k, v) = e?;
        link(&mut h, 1, k.value(), v.value());
    }
    for e in txn.open_table(DOC_OPS)?.range(..)? {
        let (k, v) = e?;
        link(&mut h, 2, k.value(), v.value());
    }
    for e in txn.open_table(DOCS)?.range(..)? {
        let (k, v) = e?;
        link(&mut h, 3, k.value(), v.value());
    }
    for e in txn.open_table(META)?.range(..)? {
        let (k, v) = e?;
        link(&mut h, 4, k.value().as_bytes(), v.value());
    }
    Ok(h)
}

/// Lowercase hex of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_round_trips_every_rejection_and_kind() {
        let kinds = [
            Kind::Insert,
            Kind::Delete,
            Kind::MoveNew(NodeKind::Doc),
            Kind::MoveNew(NodeKind::Dir),
            Kind::MoveExisting,
            Kind::Undo(None),
            Kind::Undo(Some(Level::UndoOwn)),
            Kind::Revert(Some(Level::UndoAny)),
            Kind::Anchor,
            Kind::Grant,
            Kind::Revocation,
        ];
        let states = std::iter::once(Stored::Admitted).chain(REJECTIONS.map(Stored::Rejected));
        for (i, state) in states.enumerate() {
            let h = Header {
                state,
                rules: 1,
                kind: kinds[i % kinds.len()],
                target: if i % 3 == 0 {
                    Target::Doc(deve_model::NodeId::from_u64(i as u64 + 1))
                } else if i % 3 == 1 {
                    Target::Tree
                } else {
                    Target::Repository
                },
                branch: BranchId::MAIN,
                summary: i as u32,
                log: [i as u8; 32],
                seq: 7 * i as u32,
            };
            assert_eq!(Header::decode(&h.encode()).unwrap(), h);
        }
    }
}
