//! The canonical encoder (`docs/work/1b-b5.md` §A.1–§A.6, §B.4).

use crate::layout::{actor, child, kind, proposals, reason, target};
use crate::wire::Writer;
use deve_model::{
    ActorKind, Anchor, Caps, Frontier, Grant, NodeKind, NodeRef, Op, Payload, ProposalScope,
    Revocation, RevocationReason, Target, TreeMove,
};

/// The envelope's fixed part before the payload body, at its smallest:
/// rules, repo, target tag, branch, signer, author, option byte, intent,
/// two counts, payload tag (§A.3, "at least 141 bytes").
const ENVELOPE_MIN_LEN: usize = 2 + 32 + 1 + 16 + 32 + 32 + 1 + 16 + 4 + 4 + 1;

/// The body of `op`: its canonical encoding, the bytes that are hashed and
/// signed.
///
/// The encoder is faithful, not validating: it writes `op.rules` as the
/// prefix and every list in the order given. For an op that passes stage 3
/// this is the unique encoding (`decode_body(&encode(op))` returns `op`).
/// For any other value it writes bytes the decoder rejects, which is how the
/// negative vectors are built: a `Revert` with unsorted targets, or the
/// rules-1 layout under another prefix (the simulated rules-2 rows of §F).
///
/// # Panics
///
/// If a string or list is longer than `u32::MAX`, which no op within the
/// 1 MiB body bound can be.
pub fn encode(op: &Op) -> Vec<u8> {
    encode_reusing(op, Vec::new())
}

pub(crate) fn encode_reusing(op: &Op, buf: Vec<u8>) -> Vec<u8> {
    #[cfg(all(feature = "testkit", feature = "store"))]
    crate::store::HookCounts::record_encoding();
    let ids = op.parents.len()
        + op.auth_deps.len()
        + usize::from(matches!(op.target, Target::Doc(_)))
        + usize::from(op.grant.is_some());
    let payload_len = match &op.payload {
        Payload::Insert { text, .. } => 4 + 4 + text.len(),
        Payload::Delete { .. } => 4 + 4,
        _ => 64,
    };
    let mut w = Writer::reuse(buf, ENVELOPE_MIN_LEN + 32 * ids + payload_len);
    w.u16(op.rules);
    w.bytes(&op.repo.0);
    match op.target {
        Target::Repository => w.u8(target::REPOSITORY),
        Target::Tree => w.u8(target::TREE),
        Target::Doc(doc) => {
            w.u8(target::DOC);
            w.bytes(&doc.0);
        }
    }
    w.bytes(&op.branch.0);
    w.bytes(&op.signer.0);
    w.bytes(&op.author.0);
    w.option(op.grant.as_ref().map(|g| &g.0));
    w.bytes(&op.intent.0);
    frontier(&mut w, &op.parents);
    frontier(&mut w, &op.auth_deps);
    payload(&mut w, &op.payload);
    w.finish()
}

/// A `set<OpId>`. A `Frontier` iterates in ascending order without
/// duplicates, so its encoding is always strictly increasing.
fn frontier(w: &mut Writer, f: &Frontier) {
    w.count(f.len());
    for id in f.iter() {
        w.bytes(&id.0);
    }
}

fn payload(w: &mut Writer, payload: &Payload) {
    match payload {
        Payload::Insert { pos, text } => {
            w.u8(kind::INSERT);
            w.u32(*pos);
            w.str(text);
        }
        Payload::Delete { pos, len } => {
            w.u8(kind::DELETE);
            w.u32(*pos);
            w.u32(*len);
        }
        Payload::Move(m) => {
            w.u8(kind::MOVE);
            tree_move(w, m);
        }
        Payload::Undo { target } => {
            w.u8(kind::UNDO);
            w.bytes(&target.author.0);
            w.bytes(&target.intent.0);
        }
        Payload::Revert { targets } => {
            w.u8(kind::REVERT);
            w.ids(targets.iter().map(|id| &id.0));
        }
        Payload::Anchor(a) => {
            w.u8(kind::ANCHOR);
            anchor(w, a);
        }
        Payload::Grant(g) => {
            w.u8(kind::GRANT);
            grant(w, g);
        }
        Payload::Revocation(r) => {
            w.u8(kind::REVOCATION);
            revocation(w, r);
        }
    }
}

fn tree_move(w: &mut Writer, m: &TreeMove) {
    match m.child {
        NodeRef::New(k) => {
            w.u8(child::NEW);
            w.u8(match k {
                NodeKind::Dir => child::DIR,
                NodeKind::Doc => child::DOC,
            });
        }
        NodeRef::Existing(node) => {
            w.u8(child::EXISTING);
            w.bytes(&node.0);
        }
    }
    w.bytes(&m.new_parent.0);
    w.str(&m.name);
}

fn anchor(w: &mut Writer, a: &Anchor) {
    w.str(&a.name);
    w.str(&a.message);
    frontier(w, &a.frontier);
}

fn grant(w: &mut Writer, g: &Grant) {
    w.bytes(&g.grantee.0);
    w.count(g.authors.len());
    for entry in &g.authors {
        w.bytes(&entry.actor.0);
        w.u8(actor_kind(entry.kind));
        w.str(&entry.label);
    }
    scope(w, g.main, &g.proposals, g.caps);
    w.u64(g.lease_term);
    w.option(g.enrolment.as_ref());
    w.str(&g.label);
}

/// `main`, `proposals` and `caps`, as in a grant and an enrolment request.
pub(crate) fn scope(w: &mut Writer, main: bool, scope: &ProposalScope, caps: Caps) {
    w.u8(u8::from(main));
    match scope {
        ProposalScope::None => w.u8(proposals::NONE),
        ProposalScope::Any => w.u8(proposals::ANY),
        ProposalScope::List(branches) => {
            w.u8(proposals::LIST);
            w.ids(branches.iter().map(|b| &b.0));
        }
    }
    w.u16(caps.0);
}

fn actor_kind(k: ActorKind) -> u8 {
    match k {
        ActorKind::Person => actor::PERSON,
        ActorKind::Agent => actor::AGENT,
        ActorKind::ExternalEditor => actor::EXTERNAL_EDITOR,
        ActorKind::Plugin => actor::PLUGIN,
        ActorKind::Peer => actor::PEER,
    }
}

fn revocation(w: &mut Writer, r: &Revocation) {
    w.bytes(&r.grant.0);
    w.u8(match r.reason {
        RevocationReason::Revoked => reason::REVOKED,
        RevocationReason::LeaseExpired => reason::LEASE_EXPIRED,
    });
}
