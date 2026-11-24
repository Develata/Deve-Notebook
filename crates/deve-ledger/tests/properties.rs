//! The codec's properties (`docs/work/1b-b5.md`, "Tests and acceptance"):
//!
//! - **P1, round trip:** `decode(encode(op)) = op` for generated ops of every
//!   payload kind, with the `OpId` of the encoding;
//! - **P2, uniqueness:** `decode(b) = Ok(op) ⇒ encode(op) = b`, over
//!   mutations of valid encodings (bit flips, truncations, insertions,
//!   removals, length-field changes) and random bytes;
//! - **P4, domain separation:** the five tags are distinct and prefix-free.
//!
//! The enrolment request gets the same round trip and uniqueness checks.
//!
//! # Random configuration
//!
//! Every property runs through a `TestRunner` built directly from a pinned
//! `Config` (`RngAlgorithm::ChaCha`, a fixed seed, a fixed case count), so
//! no `PROPTEST_*` environment variable changes the cases. Collection sizes
//! are drawn as `usize` ranges, so the case set is pinned for 64-bit hosts.
//! The exhaustive sweeps over the fixture rows use no randomness.

mod common;
mod support;

use deve_ledger::{
    Decoded, EnrolmentRequest, RequestedScope, TAGS, decode_body, decode_request, encode,
    encode_request, op_id, public_key,
};
use deve_model::{
    ActorId, ActorKind, Anchor, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, IntentKey,
    NodeId, NodeKind, NodeRef, Op, OpId, Payload, ProposalScope, RepoId, Revocation,
    RevocationReason, SignerKey, Target, TreeMove,
};
use proptest::collection::{btree_map, btree_set, vec};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngAlgorithm, RngSeed, TestCaseError, TestRunner};
use std::cell::{Cell, RefCell};
use support::World;

fn runner(seed: u64, cases: u32) -> TestRunner {
    TestRunner::new(Config {
        cases,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: None,
        ..Config::default()
    })
}

// ------------------------------------------------------------- generators

/// Valid keys (§A.5 check 1), from eight seeds.
fn signer_key() -> impl Strategy<Value = SignerKey> {
    (1u8..=8).prop_map(|s| public_key(&[s; 32]))
}

fn op_id_strategy() -> impl Strategy<Value = OpId> {
    any::<[u8; 32]>().prop_map(OpId)
}

fn actor_not_root() -> impl Strategy<Value = ActorId> {
    any::<[u8; 32]>()
        .prop_filter("not ROOT", |a| *a != ActorId::ROOT.0)
        .prop_map(ActorId)
}

fn any_branch() -> impl Strategy<Value = BranchId> {
    prop_oneof![Just(BranchId::MAIN), any::<[u8; 16]>().prop_map(BranchId)]
}

fn frontier(max: usize) -> impl Strategy<Value = Frontier> {
    btree_set(op_id_strategy(), 0..=max).prop_map(|s| s.into_iter().collect())
}

/// Any text, with every `char` possible (NUL, controls, combining marks).
fn text(min: usize, max: usize) -> impl Strategy<Value = String> {
    vec(any::<char>(), min..=max).prop_map(String::from_iter)
}

/// A tree name that obeys G9: 1–255 bytes, no `/`, no U+0000, not `.` or
/// `..`. Short ASCII names are mixed in so `.`-like names are exercised.
fn tree_name() -> impl Strategy<Value = String> {
    prop_oneof![text(1, 12), "[a-z./\\\\]{1,4}"].prop_filter("a valid tree name", |n| {
        n.len() <= 255 && n != "." && n != ".." && !n.contains(['/', '\0'])
    })
}

fn node_kind() -> impl Strategy<Value = NodeKind> {
    prop_oneof![Just(NodeKind::Dir), Just(NodeKind::Doc)]
}

fn node_not_reserved() -> impl Strategy<Value = NodeId> {
    any::<[u8; 32]>()
        .prop_map(NodeId)
        .prop_filter("not reserved", |n| !n.is_reserved())
}

fn any_node() -> impl Strategy<Value = NodeId> {
    prop_oneof![
        Just(NodeId::ROOT),
        Just(NodeId::TRASH),
        any::<[u8; 32]>().prop_map(NodeId)
    ]
}

fn actor_kind() -> impl Strategy<Value = ActorKind> {
    prop_oneof![
        Just(ActorKind::Person),
        Just(ActorKind::Agent),
        Just(ActorKind::ExternalEditor),
        Just(ActorKind::Plugin),
        Just(ActorKind::Peer),
    ]
}

/// A scope that passes `Malformed{scope}`: a non-empty proposal list without
/// `MAIN`, and `main` set when there is no proposal scope.
fn scope() -> impl Strategy<Value = (bool, ProposalScope)> {
    let list = btree_set(
        any::<[u8; 16]>()
            .prop_filter("not MAIN", |b| *b != BranchId::MAIN.0)
            .prop_map(BranchId),
        1..=3,
    )
    .prop_map(|s| ProposalScope::List(s.into_iter().collect()));
    (
        any::<bool>(),
        prop_oneof![Just(ProposalScope::None), Just(ProposalScope::Any), list],
    )
        .prop_map(|(main, p)| (main || p == ProposalScope::None, p))
}

/// Caps that pass `Malformed{caps}`: non-empty, UNDO_ANY with UNDO_OWN.
fn caps() -> impl Strategy<Value = Caps> {
    (1u16..=Caps::ALL_V1).prop_map(|c| {
        if c & Caps::UNDO_ANY != 0 {
            Caps(c | Caps::UNDO_OWN)
        } else {
            Caps(c)
        }
    })
}

fn grant_payload() -> impl Strategy<Value = Payload> {
    let authors = btree_map(actor_not_root(), (actor_kind(), text(0, 8)), 1..=3).prop_map(|m| {
        m.into_iter()
            .map(|(actor, (kind, label))| AuthorEntry { actor, kind, label })
            .collect::<Vec<_>>()
    });
    (
        signer_key(),
        authors,
        scope(),
        caps(),
        any::<u64>(),
        proptest::option::of(any::<[u8; 32]>()),
        text(0, 8),
    )
        .prop_map(
            |(grantee, authors, (main, proposals), caps, lease_term, enrolment, label)| {
                Payload::Grant(Grant {
                    grantee,
                    authors,
                    main,
                    proposals,
                    caps,
                    lease_term,
                    enrolment,
                    label,
                })
            },
        )
}

/// A payload of every kind, with a target that fits it.
fn payload_and_target() -> impl Strategy<Value = (Payload, Target)> {
    let doc = any::<[u8; 32]>().prop_map(|d| Target::Doc(NodeId(d)));
    let dag = prop_oneof![doc.clone(), Just(Target::Tree)];
    prop_oneof![
        (any::<u32>(), text(1, 16), doc.clone())
            .prop_map(|(pos, text, t)| (Payload::Insert { pos, text }, t)),
        (any::<u32>(), 1u32.., doc).prop_map(|(pos, len, t)| (Payload::Delete { pos, len }, t)),
        (
            prop_oneof![
                node_kind().prop_map(NodeRef::New),
                node_not_reserved().prop_map(NodeRef::Existing)
            ],
            any_node(),
            tree_name()
        )
            .prop_map(|(child, new_parent, name)| (
                Payload::Move(TreeMove {
                    child,
                    new_parent,
                    name
                }),
                Target::Tree
            )),
        (actor_not_root(), any::<[u8; 16]>(), dag.clone()).prop_map(|(author, i, t)| (
            Payload::Undo {
                target: IntentKey {
                    author,
                    intent: IntentId(i)
                }
            },
            t
        )),
        (btree_set(op_id_strategy(), 1..=4), dag).prop_map(|(targets, t)| (
            Payload::Revert {
                targets: targets.into_iter().collect()
            },
            t
        )),
        (text(1, 10), text(0, 16), frontier(3)).prop_map(|(name, message, frontier)| (
            Payload::Anchor(Anchor {
                name,
                message,
                frontier
            }),
            Target::Repository
        )),
        grant_payload().prop_map(|p| (p, Target::Repository)),
        (
            op_id_strategy(),
            prop_oneof![
                Just(RevocationReason::Revoked),
                Just(RevocationReason::LeaseExpired)
            ]
        )
            .prop_map(|(grant, reason)| (
                Payload::Revocation(Revocation { grant, reason }),
                Target::Repository
            )),
    ]
}

/// A valid rules-1 op of any kind: the envelope fits the kind (§A.6), and
/// `parents` and `auth_deps` are disjoint.
fn valid_op() -> impl Strategy<Value = Op> {
    (
        any::<[u8; 32]>(),
        any_branch(),
        signer_key(),
        actor_not_root(),
        op_id_strategy(),
        any::<[u8; 16]>(),
        frontier(3),
        frontier(3),
        payload_and_target(),
    )
        .prop_map(
            |(repo, branch, signer, author, grant, intent, parents, deps, (payload, target))| {
                let auth_deps = deps
                    .iter()
                    .filter(|d| !parents.contains(d))
                    .copied()
                    .collect();
                let root_signed = matches!(payload, Payload::Grant(_) | Payload::Revocation(_));
                Op {
                    rules: 1,
                    repo: RepoId(repo),
                    target,
                    branch: if root_signed { BranchId::MAIN } else { branch },
                    signer,
                    author: if root_signed { ActorId::ROOT } else { author },
                    grant: (!root_signed).then_some(grant),
                    intent: IntentId(intent),
                    parents,
                    auth_deps,
                    payload,
                }
            },
        )
}

/// A mutation of a byte string, with positions drawn as `u32` and reduced
/// modulo the length.
#[derive(Clone, Debug)]
enum Mutation {
    FlipBit(u32, u8),
    Truncate(u32),
    Insert(u32, u8),
    Remove(u32),
    Overwrite(u32, u8),
    /// Adds a small delta to the big-endian `u32` at a position: hits every
    /// length and count field.
    LengthDelta(u32, i8),
    /// Writes a `u32` at a position.
    LengthSet(u32, u32),
}

fn mutation() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        (any::<u32>(), 0u8..8).prop_map(|(i, b)| Mutation::FlipBit(i, b)),
        any::<u32>().prop_map(Mutation::Truncate),
        (any::<u32>(), any::<u8>()).prop_map(|(i, v)| Mutation::Insert(i, v)),
        any::<u32>().prop_map(Mutation::Remove),
        (any::<u32>(), any::<u8>()).prop_map(|(i, v)| Mutation::Overwrite(i, v)),
        (any::<u32>(), any::<i8>()).prop_map(|(i, d)| Mutation::LengthDelta(i, d)),
        (any::<u32>(), any::<u32>()).prop_map(|(i, v)| Mutation::LengthSet(i, v)),
    ]
}

fn apply(bytes: &[u8], m: &Mutation) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let n = out.len().max(1);
    let at = |i: u32| i as usize % n;
    match *m {
        Mutation::FlipBit(i, b) if !out.is_empty() => out[at(i)] ^= 1 << b,
        Mutation::Truncate(i) => out.truncate(at(i)),
        Mutation::Insert(i, v) => out.insert(i as usize % (out.len() + 1), v),
        Mutation::Remove(i) if !out.is_empty() => {
            out.remove(at(i));
        }
        Mutation::Overwrite(i, v) if !out.is_empty() => out[at(i)] = v,
        Mutation::LengthDelta(i, d) if out.len() >= 4 => {
            let at = i as usize % (out.len() - 3);
            let v = u32::from_be_bytes(out[at..at + 4].try_into().unwrap());
            let v = v.wrapping_add_signed(i32::from(d));
            out[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        Mutation::LengthSet(i, v) if out.len() >= 4 => {
            let at = i as usize % (out.len() - 3);
            out[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        _ => {}
    }
    out
}

/// P2 on one byte string: if it decodes, it is the encoding of what it
/// decodes to, and the `OpId` is its hash.
fn unique(bytes: &[u8]) -> Result<bool, TestCaseError> {
    match decode_body(bytes) {
        Ok(Decoded { op, id }) => {
            prop_assert_eq!(encode(&op), bytes);
            prop_assert_eq!(id, op_id(bytes));
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

// ------------------------------------------------------------- properties

#[test]
fn p1_round_trip() {
    let kinds = RefCell::new([0usize; 8]);
    runner(0xb5_c0de_0001, 2048)
        .run(&valid_op(), |op| {
            let k = match op.payload {
                Payload::Insert { .. } => 0,
                Payload::Delete { .. } => 1,
                Payload::Move(_) => 2,
                Payload::Undo { .. } => 3,
                Payload::Revert { .. } => 4,
                Payload::Anchor(_) => 5,
                Payload::Grant(_) => 6,
                Payload::Revocation(_) => 7,
            };
            kinds.borrow_mut()[k] += 1;
            let body = encode(&op);
            prop_assert_eq!(
                decode_body(&body),
                Ok(Decoded {
                    op,
                    id: op_id(&body)
                })
            );
            Ok(())
        })
        .unwrap();
    let kinds = kinds.into_inner();
    assert!(kinds.iter().all(|&n| n > 100), "kinds generated: {kinds:?}");
}

#[test]
fn p2_uniqueness_under_mutation() {
    let decoded = Cell::new(0usize);
    runner(0xb5_c0de_0002, 8192)
        .run(&(valid_op(), vec(mutation(), 1..=3)), |(op, ms)| {
            let mut bytes = encode(&op);
            for m in &ms {
                bytes = apply(&bytes, m);
            }
            if unique(&bytes)? {
                decoded.set(decoded.get() + 1);
            }
            Ok(())
        })
        .unwrap();
    // Some mutants must decode, or the property says nothing: a flipped bit
    // in a fixed-width field gives another valid op.
    let decoded = decoded.get();
    assert!(decoded > 500, "only {decoded} mutants decoded");
}

#[test]
fn p2_uniqueness_on_random_bytes() {
    runner(0xb5_c0de_0003, 4096)
        .run(&vec(any::<u8>(), 0..400), |bytes| {
            unique(&bytes)?;
            Ok(())
        })
        .unwrap();
    // With a rules-1 prefix, so the decoder reads past stage 2.
    runner(0xb5_c0de_0004, 4096)
        .run(&vec(any::<u8>(), 0..400), |mut bytes| {
            bytes.splice(0..0, [0, 1]);
            unique(&bytes)?;
            Ok(())
        })
        .unwrap();
}

/// Exhaustive single mutations of every fixture row: every bit flip, every
/// truncation, every removal, an insertion of 0x00 and 0xff at every
/// position, and ±1 on the `u32` at every offset.
#[test]
fn p2_uniqueness_exhaustive_on_fixture_rows() {
    let world = World::build();
    let mut checked = 0usize;
    let mut decoded = 0usize;
    for f in common::fixtures::FIXTURES {
        let body = &world.get(f.id).body;
        let mut mutants: Vec<Vec<u8>> = Vec::new();
        for i in 0..body.len() {
            for b in 0..8 {
                mutants.push(apply(body, &Mutation::FlipBit(i as u32, b)));
            }
            mutants.push(apply(body, &Mutation::Truncate(i as u32)));
            mutants.push(apply(body, &Mutation::Remove(i as u32)));
            for v in [0x00, 0xff] {
                let mut m = body.clone();
                m.insert(i, v);
                mutants.push(m);
            }
            if i + 4 <= body.len() {
                mutants.push(apply(body, &Mutation::LengthDelta(i as u32, 1)));
                mutants.push(apply(body, &Mutation::LengthDelta(i as u32, -1)));
            }
        }
        let mut appended = body.clone();
        appended.push(0);
        mutants.push(appended);
        for m in &mutants {
            checked += 1;
            if unique(m).map_err(|e| panic!("{}: {e}", f.id)).unwrap() {
                decoded += 1;
            }
        }
    }
    assert!(checked > 100_000, "{checked} mutants");
    assert!(decoded > 1_000, "only {decoded} mutants decoded");
}

fn request() -> impl Strategy<Value = EnrolmentRequest> {
    (
        any::<[u8; 32]>(),
        text(0, 12),
        text(0, 12),
        signer_key(),
        scope(),
        caps(),
        any::<[u8; 32]>(),
        text(0, 8),
    )
        .prop_map(
            |(repo, server, account, device_key, (main, proposals), caps, challenge, label)| {
                EnrolmentRequest {
                    repo: RepoId(repo),
                    server,
                    account,
                    device_key,
                    requested: RequestedScope {
                        main,
                        proposals,
                        caps,
                    },
                    challenge,
                    label,
                }
            },
        )
}

#[test]
fn request_round_trip_and_uniqueness() {
    runner(0xb5_c0de_0005, 1024)
        .run(&request(), |r| {
            prop_assert_eq!(decode_request(&encode_request(&r)), Ok(r));
            Ok(())
        })
        .unwrap();
    let decoded = Cell::new(0usize);
    runner(0xb5_c0de_0006, 4096)
        .run(&(request(), vec(mutation(), 1..=3)), |(r, ms)| {
            let mut bytes = encode_request(&r);
            for m in &ms {
                bytes = apply(&bytes, m);
            }
            if let Ok(r) = decode_request(&bytes) {
                prop_assert_eq!(encode_request(&r), bytes);
                decoded.set(decoded.get() + 1);
            }
            Ok(())
        })
        .unwrap();
    let decoded = decoded.get();
    assert!(decoded > 200, "only {decoded} mutants decoded");
}

#[test]
fn p4_domain_tags_are_distinct_and_prefix_free() {
    for (i, a) in TAGS.iter().enumerate() {
        assert!(a.is_ascii() && a.ends_with(&[0]), "{a:?}");
        assert_eq!(
            a.iter().filter(|&&b| b == 0).count(),
            1,
            "one NUL, at the end"
        );
        for (j, b) in TAGS.iter().enumerate() {
            if i != j {
                assert_ne!(a, b);
                assert!(!b.starts_with(a), "{a:?} is a prefix of {b:?}");
            }
        }
    }
}
