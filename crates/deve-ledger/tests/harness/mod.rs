//! Shared helpers for the ledger tests (L3): a ledger pinned to `R1`,
//! frames with the first, a second valid, or a forged signature, a builder
//! for ops beyond the fixture table, and the expected state of a row on a
//! delivered prefix.
//!
//! **Independence.** [`prefix_state`] is derived only from the rows'
//! dependency lists and the frozen `expected` column. It judges no stage
//! itself; it is not the P3 oracle (L3.5, a different writer).
#![allow(dead_code)]

use super::common::fixtures::{FIXTURES, Fixture};
use super::support::{Signed, World, key, repo, row, seed};
use deve_ledger::{
    Descriptor, Ledger, TAG_OP_SIG, decode_body, encode, encode_frame, op_id, sign_op,
};
use deve_model::{Frontier, IntentId, NodeId, Op, OpId, Payload, Target, TextEvent, TextOp};
use std::collections::{HashMap, HashSet};

/// The descriptor of `R1`: root key `R`, nonce `16 × 0x00` (§F, "Setup").
pub fn descriptor() -> Descriptor {
    Descriptor {
        root_key: key("R"),
        nonce: [0x00; 16],
    }
}

/// A ledger pinned to `R1` that supports `versions`.
pub fn ledger(versions: &[u16]) -> Ledger {
    Ledger::new(repo("R1"), &descriptor(), versions).expect("R1's descriptor hashes to R1")
}

/// The frame of a signed op with its own signature.
pub fn frame(s: &Signed) -> Vec<u8> {
    encode_frame(&s.body, &s.signature)
}

/// The frame of a signed op's body with another signature.
pub fn frame_with(s: &Signed, signature: &[u8; 64]) -> Vec<u8> {
    encode_frame(&s.body, signature)
}

/// The op's signature with one bit of `R` flipped: not a valid signature.
pub fn forged(s: &Signed) -> [u8; 64] {
    let mut sig = s.signature;
    sig[0] ^= 0x01;
    sig
}

/// A second valid signature of `body` by `signer`: RFC 8032 signing with
/// another nonce prefix, so `R` and `S` differ from the deterministic
/// signature while the equation of §A.5 still holds.
pub fn second_signature(signer: &str, body: &[u8]) -> [u8; 64] {
    use ed25519_dalek::SigningKey;
    use ed25519_dalek::hazmat::{ExpandedSecretKey, raw_sign};
    let seed = seed(signer);
    let mut esk = ExpandedSecretKey::from(&seed);
    esk.hash_prefix[0] ^= 0xff;
    let vk = SigningKey::from_bytes(&seed).verifying_key();
    let mut message = TAG_OP_SIG.to_vec();
    message.extend_from_slice(body);
    let sig = raw_sign::<sha2::Sha512>(&esk, &message, &vk).to_bytes();
    assert_ne!(sig, sign_op(&seed, body), "a different signature");
    sig
}

/// The second valid signature of a fixture row.
pub fn second(world: &World, id: &str) -> [u8; 64] {
    second_signature(row(id).signer, &world.get(id).body)
}

/// Encodes and signs an op built by hand.
pub fn signed(op: Op, signer: &str) -> Signed {
    let body = encode(&op);
    Signed {
        id: op_id(&body),
        signature: sign_op(&seed(signer), &body),
        op,
        body,
    }
}

/// The `NodeId` (and `DocId`) a fixture row's creating move gives.
pub fn node(world: &World, id: &str) -> NodeId {
    NodeId(world.id(id).0)
}

/// A text op by `D1/P/g1` on `MAIN` in the document created by `doc`,
/// shaped like `t0`, with the given payload, dependencies and intent
/// number. Intent numbers from 1000 up are not in the fixture table.
pub fn text_op(
    world: &World,
    doc: &str,
    payload: Payload,
    parents: &[OpId],
    auth_deps: &[OpId],
    intent: u64,
) -> Signed {
    let mut op = world.get("t0").op.clone();
    op.target = Target::Doc(node(world, doc));
    op.intent = IntentId::from_u64(intent);
    op.parents = parents.iter().copied().collect::<Frontier>();
    op.auth_deps = auth_deps.iter().copied().collect::<Frontier>();
    op.payload = payload;
    signed(op, "D1")
}

/// Reads a text event from the signed body for independent replay.
pub fn text_event(frame: &Signed) -> TextEvent {
    let d = decode_body(&frame.body).unwrap();
    let op = match d.op.payload {
        Payload::Insert { pos, text } => TextOp::Insert { pos, text },
        Payload::Delete { pos, len } => TextOp::Delete { pos, len },
        Payload::Undo { target } => TextOp::Undo { target },
        Payload::Revert { targets } => TextOp::Revert { targets },
        other => panic!("unexpected text payload {other:?}"),
    };
    TextEvent {
        id: d.id,
        author: d.op.author,
        intent: d.op.intent,
        text_parents: d.op.parents,
        auth_deps: d.op.auth_deps,
        op,
    }
}

/// An insert payload.
pub fn insert(pos: u32, text: &str) -> Payload {
    Payload::Insert {
        pos,
        text: text.to_owned(),
    }
}

/// The response of a row whose expected outcome is a stage 2–4 rejection
/// or an unsupported version. It is the same for every copy, whatever its
/// signature, because stages 2–4 come before stage 6.
pub fn unrecorded_response(f: &Fixture) -> String {
    assert!(!f.recorded, "{}", f.id);
    match f.expected {
        "unsupported" => "copy-refused:UnsupportedRules".to_owned(),
        other => format!("rejected:{other}"),
    }
}

/// Whether an expected string names a recorded rejection.
pub fn is_rejection(state: &str) -> bool {
    !matches!(state, "admitted" | "parked" | "held")
}

/// The state of row `id` once exactly the rows of `delivered` have arrived,
/// within the replica limits, or `None` if it is not stored. Derived from
/// the table alone:
///
/// - a row not delivered, or not recorded, is not stored;
/// - a dependency with a recorded rejection gives `DependsOnRejected`;
/// - else a dependency not admitted gives `parked`;
/// - else the row's frozen expected outcome.
pub fn prefix_state(id: &str, delivered: &HashSet<&str>) -> Option<String> {
    prefix_memo(id, delivered, &mut HashMap::new())
}

fn prefix_memo<'a>(
    id: &'a str,
    delivered: &HashSet<&str>,
    memo: &mut HashMap<&'a str, Option<String>>,
) -> Option<String> {
    if let Some(s) = memo.get(id) {
        return s.clone();
    }
    let f = row(id);
    let state = if !f.recorded || !delivered.contains(id) {
        None
    } else {
        let deps: Vec<Option<String>> = f
            .parents
            .iter()
            .chain(f.auth_deps.iter())
            .map(|d| prefix_memo(d, delivered, memo))
            .collect();
        if deps.iter().flatten().any(|s| is_rejection(s)) {
            Some("DependsOnRejected".to_owned())
        } else if deps.iter().any(|s| s.as_deref() != Some("admitted")) {
            Some("parked".to_owned())
        } else {
            Some(f.expected.to_owned())
        }
    };
    memo.insert(id, state.clone());
    state
}

/// The position of a row in the table.
pub fn position(id: &str) -> usize {
    FIXTURES
        .iter()
        .position(|f| f.id == id)
        .unwrap_or_else(|| panic!("no fixture {id}"))
}

/// SplitMix64: a fixed-seed generator for delivery orders.
pub struct Rng(u64);

impl Rng {
    /// A generator with seed `seed`.
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next 64 random bits.
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A value in `0..n`, for `n > 0`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// Fisher–Yates.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}
