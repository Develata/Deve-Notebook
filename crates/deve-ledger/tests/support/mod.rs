//! Test support for the codec: builds `Op` values and signed bodies from the
//! frozen fixture rows (`tests/common/fixtures.rs`) with this crate's
//! encoder, resolves the §F symbols, and reads L0's vector file.
//!
//! Symbols follow the fixture module's conventions: key seeds, actor and
//! branch bytes, the two repositories, `zz`, and the [`INTENTS`] numbering,
//! which is used as given and never recomputed.
#![allow(dead_code)]

use super::common::fixtures::{
    Child, Enrolment, FIXTURES, Fixture, INTENTS, Kind, Proposals, Reason, Target as FTarget,
};
use deve_ledger::{
    EnrolmentRequest, RequestedScope, encode, encode_request, op_id, public_key, repo_id,
    request_digest, sign_op,
};
use deve_model::{
    ActorId, Anchor, AuthorEntry, BranchId, Caps, Grant, IntentId, IntentKey, NodeId, NodeRef, Op,
    OpId, Payload, ProposalScope, RepoId, Revocation, RevocationReason, SignerKey, Target,
    TreeMove,
};
use std::collections::BTreeMap;

/// L0's vector file, independent of any Rust code.
pub const VECTORS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/research/2026-11-24-b5-vectors/vectors.json"
));

/// The parsed vector file.
pub fn vectors() -> serde_json::Value {
    serde_json::from_str(VECTORS_JSON).expect("vectors.json parses")
}

/// Lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Bytes from hex.
pub fn unhex(s: &str) -> Vec<u8> {
    assert!(s.len().is_multiple_of(2), "odd hex length");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex digit"))
        .collect()
}

/// Fixed-width bytes from hex.
pub fn unhex_array<const N: usize>(s: &str) -> [u8; N] {
    unhex(s).try_into().expect("hex of the right width")
}

/// The secret seed of a signer symbol (§F, "Setup").
pub fn seed(name: &str) -> [u8; 32] {
    let byte = match name {
        "R" => 0x01,
        "D1" => 0x02,
        "K" => 0x03,
        "S" => 0x04,
        "D2" => 0x05,
        "D4" => 0x07,
        other => panic!("unknown signer {other}"),
    };
    [byte; 32]
}

/// The public key of a signer symbol.
pub fn key(name: &str) -> SignerKey {
    public_key(&seed(name))
}

/// An actor symbol: `ROOT`, or the ASCII name zero-padded to 32 bytes.
pub fn actor(name: &str) -> ActorId {
    if name == "ROOT" {
        return ActorId::ROOT;
    }
    let mut bytes = [0u8; 32];
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    ActorId(bytes)
}

/// A branch symbol.
pub fn branch(name: &str) -> BranchId {
    match name {
        "MAIN" => BranchId::MAIN,
        "B" => BranchId([0x42; 16]),
        "C" => BranchId([0x43; 16]),
        other => panic!("unknown branch {other}"),
    }
}

/// A repository symbol: `R1` = `(R, 16 × 0x00)`, `R2` = `(R, 16 × 0x01)`.
pub fn repo(name: &str) -> RepoId {
    match name {
        "R1" => repo_id(&key("R"), &[0x00; 16]),
        "R2" => repo_id(&key("R"), &[0x01; 16]),
        other => panic!("unknown repository {other}"),
    }
}

/// An intent name, numbered by the frozen [`INTENTS`] table.
pub fn intent(name: &str) -> IntentId {
    let n = INTENTS
        .iter()
        .find(|(n, _)| *n == name)
        .unwrap_or_else(|| panic!("intent {name} not numbered"))
        .1;
    IntentId::from_u64(n)
}

/// G-1's request (spec §F, "G-1, the enrolment pair").
pub fn g1_request() -> EnrolmentRequest {
    EnrolmentRequest {
        repo: repo("R1"),
        server: "https://notes.example".to_owned(),
        account: "p".to_owned(),
        device_key: key("D2"),
        requested: RequestedScope {
            main: true,
            proposals: ProposalScope::None,
            caps: Caps(Caps::TEXT | Caps::UNDO_OWN),
        },
        challenge: [0x07; 32],
        label: "phone".to_owned(),
    }
}

/// The frozen fixture row `id`.
pub fn row(id: &str) -> &'static Fixture {
    FIXTURES
        .iter()
        .find(|f| f.id == id)
        .unwrap_or_else(|| panic!("no fixture {id}"))
}

/// A fixture row as encoded and signed by this crate.
#[derive(Clone, Debug)]
pub struct Signed {
    /// The op value. For `Kind::Reserved` (`rcpt`) it holds a placeholder
    /// payload: `Op` has no reserved kind.
    pub op: Op,
    /// The body bytes.
    pub body: Vec<u8>,
    /// The body's `OpId`.
    pub id: OpId,
    /// The signer's RFC 8032 signature of `TAG_OP_SIG ‖ body`.
    pub signature: [u8; 64],
}

/// Every fixture row, encoded and signed, with its dependencies' `OpId`s
/// resolved recursively.
pub struct World {
    rows: BTreeMap<&'static str, Signed>,
}

/// A `Delete` payload is exactly 9 bytes (tag, `pos`, `len`), so an
/// envelope with it can have its payload replaced by raw bytes.
const PLACEHOLDER: Payload = Payload::Delete { pos: 0, len: 1 };
const PLACEHOLDER_LEN: usize = 9;

impl World {
    /// Encodes and signs all 75 rows.
    pub fn build() -> Self {
        let mut world = Self {
            rows: BTreeMap::new(),
        };
        for f in FIXTURES {
            world.ensure(f.id);
        }
        world
    }

    /// The row `id`, encoded and signed.
    pub fn get(&self, id: &str) -> &Signed {
        &self.rows[id]
    }

    /// The `OpId` of row `id`.
    pub fn id(&self, id: &str) -> OpId {
        self.rows[id].id
    }

    fn ensure(&mut self, id: &'static str) {
        if self.rows.contains_key(id) {
            return;
        }
        let f = row(id);
        let op = self.op_of(f);
        let body = match f.kind {
            Kind::Reserved { tag } => with_raw_payload(&op, &[tag]),
            _ => encode(&op),
        };
        let signed = Signed {
            id: op_id(&body),
            signature: sign_op(&seed(f.signer), &body),
            op,
            body,
        };
        self.rows.insert(id, signed);
    }

    fn op_id_of(&mut self, name: &str) -> OpId {
        let f = row(name);
        self.ensure(f.id);
        self.rows[f.id].id
    }

    fn node(&mut self, name: &str) -> NodeId {
        match name {
            "ROOT" => NodeId::ROOT,
            "TRASH" => NodeId::TRASH,
            "zz" => NodeId([0x5a; 32]),
            other => NodeId(self.op_id_of(other).0),
        }
    }

    fn ids(&mut self, names: &[&str]) -> Vec<OpId> {
        let mut ids: Vec<OpId> = names.iter().map(|n| self.op_id_of(n)).collect();
        ids.sort();
        ids
    }

    /// The `Op` value of a row, from its fields alone.
    pub fn op_of(&mut self, f: &Fixture) -> Op {
        let target = match f.target {
            FTarget::Repo => Target::Repository,
            FTarget::Tree => Target::Tree,
            FTarget::Doc(d) => Target::Doc(self.node(d)),
        };
        let grant = f.grant.map(|g| self.op_id_of(g));
        let parents = self.ids(f.parents).into_iter().collect();
        let auth_deps = self.ids(f.auth_deps).into_iter().collect();
        let payload = self.payload_of(&f.kind);
        Op {
            rules: f.rules,
            repo: repo(f.repo),
            target,
            branch: branch(f.branch),
            signer: key(f.signer),
            author: actor(f.author),
            grant,
            intent: intent(f.intent),
            parents,
            auth_deps,
            payload,
        }
    }

    fn payload_of(&mut self, kind: &Kind) -> Payload {
        match kind {
            Kind::Insert { pos, text } => Payload::Insert {
                pos: *pos,
                text: (*text).to_owned(),
            },
            Kind::Delete { pos, len } => Payload::Delete {
                pos: *pos,
                len: *len,
            },
            Kind::Move {
                child,
                parent,
                name,
            } => Payload::Move(TreeMove {
                child: match child {
                    Child::New(k) => NodeRef::New(*k),
                    Child::Existing(n) => NodeRef::Existing(self.node(n)),
                },
                new_parent: self.node(parent),
                name: (*name).to_owned(),
            }),
            Kind::Undo { author, intent: i } => Payload::Undo {
                target: IntentKey {
                    author: actor(author),
                    intent: intent(i),
                },
            },
            Kind::Revert { targets } => Payload::Revert {
                targets: self.ids(targets),
            },
            Kind::Anchor {
                name,
                message,
                frontier,
            } => Payload::Anchor(Anchor {
                name: (*name).to_owned(),
                message: (*message).to_owned(),
                frontier: self.ids(frontier).into_iter().collect(),
            }),
            Kind::Grant {
                grantee,
                authors,
                main,
                proposals,
                caps,
                lease,
                enrolment,
                label,
            } => {
                let mut authors: Vec<AuthorEntry> = authors
                    .iter()
                    .map(|(a, k, l)| AuthorEntry {
                        actor: actor(a),
                        kind: *k,
                        label: (*l).to_owned(),
                    })
                    .collect();
                authors.sort_by_key(|e| e.actor);
                Payload::Grant(Grant {
                    grantee: key(grantee),
                    authors,
                    main: *main,
                    proposals: match proposals {
                        Proposals::None => ProposalScope::None,
                        Proposals::Any => ProposalScope::Any,
                        Proposals::List(list) => {
                            let mut list: Vec<BranchId> = list.iter().map(|b| branch(b)).collect();
                            list.sort();
                            ProposalScope::List(list)
                        }
                    },
                    caps: Caps(*caps),
                    lease_term: *lease,
                    enrolment: enrolment
                        .as_ref()
                        .map(|Enrolment::G1Request| request_digest(&encode_request(&g1_request()))),
                    label: (*label).to_owned(),
                })
            }
            Kind::Revocation { grant, reason } => Payload::Revocation(Revocation {
                grant: self.op_id_of(grant),
                reason: match reason {
                    Reason::Revoked => RevocationReason::Revoked,
                    Reason::LeaseExpired => RevocationReason::LeaseExpired,
                },
            }),
            Kind::Reserved { .. } => PLACEHOLDER,
        }
    }
}

/// The body of `op`'s envelope followed by `payload` as raw bytes, for
/// payloads `Op` cannot express (reserved and unknown tags, raw mutations).
pub fn with_raw_payload(op: &Op, payload: &[u8]) -> Vec<u8> {
    let mut placeholder = op.clone();
    placeholder.payload = PLACEHOLDER;
    let mut body = encode(&placeholder);
    body.truncate(body.len() - PLACEHOLDER_LEN);
    body.extend_from_slice(payload);
    body
}

/// The length of `op`'s envelope before the payload tag (§A.3).
pub fn envelope_len(op: &Op) -> usize {
    let doc = usize::from(matches!(op.target, Target::Doc(_))) * 32;
    let grant = usize::from(op.grant.is_some()) * 32;
    2 + 32
        + 1
        + doc
        + 16
        + 32
        + 32
        + 1
        + grant
        + 16
        + 4
        + 32 * op.parents.len()
        + 4
        + 32 * op.auth_deps.len()
}

/// The offset of the envelope's `grant` option byte.
pub fn grant_option_offset(op: &Op) -> usize {
    let doc = usize::from(matches!(op.target, Target::Doc(_))) * 32;
    2 + 32 + 1 + doc + 16 + 32 + 32
}

/// The canonical encodings of the eight points of small order (the
/// torsion subgroup of edwards25519).
pub const SMALL_ORDER: [&str; 8] = [
    "0100000000000000000000000000000000000000000000000000000000000000",
    "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000080",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
];
