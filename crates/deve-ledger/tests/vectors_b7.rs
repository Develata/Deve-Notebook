//! B7's independent vectors (`docs/research/2026-11-24-b5-vectors/
//! vectors_b7.json`, from `gen_vectors_b7.py`), reproduced byte for byte.
//! They cover the encodings L0's 18 ops do not: a creating `Move` of a
//! `Dir`, an `Undo` and a `Revert` on `Tree`, an `Anchor` with a non-empty
//! frontier, and an `Insert` outside ASCII and the BMP.
//!
//! **Independence.** The Python script encodes from the spec alone. Here
//! each op is built from its frozen fixture row (`m3`, `m4`, `m5`, `tu`,
//! `AN2`, `AN4`) or from this file's own transcription of the hand-built
//! `b7*` inputs (README, "B7 vectors"), encoded by `deve_ledger::encode`,
//! and compared with the file. Nothing here reads the expected bytes to
//! build an op.

mod common;
mod harness;
mod support;

use deve_crdt::text::TextReplica;
use deve_crdt::tree::TreeReplica;
use deve_ledger::{
    Error, Ledger, Level, RULES_V1, check_binding, decode_body, encode, encode_frame, op_id,
    parse_frame, rules_version, verify_op,
};
use deve_model::{
    Anchor, CharId, Frontier, IntentId, NodeId, NodeKind, NodeRef, Op, OpId, Payload, Target,
    TreeMove,
};
use harness::{frame, ledger, node, signed};
use support::{Signed, World, actor, branch, hex, key, repo, row, unhex};

/// B7's vector file, written by `gen_vectors_b7.py`.
const VECTORS_B7_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/research/2026-11-24-b5-vectors/vectors_b7.json"
));

/// The §F rows of the file, built from the frozen fixture table.
const FIXTURE_ROWS: [&str; 6] = ["m3", "m4", "m5", "tu", "AN2", "AN4"];

/// The hand-built ops, in dependency order.
const HAND_BUILT: [&str; 6] = ["b7rv", "b7d", "b7u1", "b7u2", "b7u3", "b7an"];

/// Every op the file depends on or holds, in a causal order, in three
/// stages: up to the moves `tu` undoes, then `tu`, then the rest.
const BEFORE_UNDO: [&str; 11] = [
    "g1", "g2", "c0", "t0", "tX", "k1", "m1", "m2", "m3", "m4", "m5",
];
const AFTER_UNDO: [&str; 8] = ["AN2", "AN4", "b7rv", "b7d", "b7u1", "b7u2", "b7u3", "b7an"];

fn vectors_b7() -> serde_json::Value {
    serde_json::from_str(VECTORS_B7_JSON).expect("vectors_b7.json parses")
}

/// The fixture rows, and the B7 ops built on them.
struct B7 {
    world: World,
    built: Vec<(&'static str, Signed)>,
}

impl B7 {
    fn build() -> Self {
        let world = World::build();
        let mut b7 = Self {
            world,
            built: Vec::new(),
        };
        let (tu, m3, c0, t0, tx, m1) = (
            b7.id("tu"),
            node(&b7.world, "m3"),
            node(&b7.world, "c0"),
            b7.id("t0"),
            b7.id("tX"),
            b7.id("m1"),
        );
        // b7rv: Revert {tu} on Tree, parents {tu}.
        b7.add(
            "b7rv",
            Target::Tree,
            7001,
            &[tu],
            &[],
            Payload::Revert { targets: vec![tu] },
        );
        // b7d: New Dir under m3, name "été" (5 bytes), parents {b7rv}.
        let b7rv = b7.id("b7rv");
        b7.add(
            "b7d",
            Target::Tree,
            7002,
            &[b7rv],
            &[],
            Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Dir),
                new_parent: m3,
                name: "\u{e9}t\u{e9}".to_owned(),
            }),
        );
        // b7u1: Insert{2, U+00E9 U+20AC U+1D11E "z"} in c0, parents {t0}.
        b7.add(
            "b7u1",
            Target::Doc(c0),
            7003,
            &[t0],
            &[],
            Payload::Insert {
                pos: 2,
                text: "\u{e9}\u{20ac}\u{1d11e}z".to_owned(),
            },
        );
        // b7u2: Delete{3, 1} in c0 (the U+20AC), parents {b7u1}.
        let b7u1 = b7.id("b7u1");
        b7.add(
            "b7u2",
            Target::Doc(c0),
            7004,
            &[b7u1],
            &[],
            Payload::Delete { pos: 3, len: 1 },
        );
        // b7u3: Delete{4, 1} in c0 (the "z", after U+1D11E), parents {b7u2}.
        let b7u2 = b7.id("b7u2");
        b7.add(
            "b7u3",
            Target::Doc(c0),
            7006,
            &[b7u2],
            &[],
            Payload::Delete { pos: 4, len: 1 },
        );
        // b7an: Anchor "b7", "frontière U+1D11E", frontier {m1, tX}, with
        // auth_deps {m1, tX}.
        b7.add(
            "b7an",
            Target::Repository,
            7005,
            &[],
            &[m1, tx],
            Payload::Anchor(Anchor {
                name: "b7".to_owned(),
                message: "fronti\u{e8}re \u{1d11e}".to_owned(),
                frontier: [m1, tx].into_iter().collect(),
            }),
        );
        b7
    }

    /// An op by `D1/P/g1` on `MAIN` in `R1`, rules 1.
    fn add(
        &mut self,
        name: &'static str,
        target: Target,
        intent: u64,
        parents: &[OpId],
        auth_deps: &[OpId],
        payload: Payload,
    ) {
        let op = Op {
            rules: 1,
            repo: repo("R1"),
            target,
            branch: branch("MAIN"),
            signer: key("D1"),
            author: actor("P"),
            grant: Some(self.world.id("g1")),
            intent: IntentId::from_u64(intent),
            parents: parents.iter().copied().collect::<Frontier>(),
            auth_deps: auth_deps.iter().copied().collect::<Frontier>(),
            payload,
        };
        self.built.push((name, signed(op, "D1")));
    }

    fn get(&self, name: &str) -> &Signed {
        self.built
            .iter()
            .find(|(n, _)| *n == name)
            .map_or_else(|| self.world.get(name), |(_, s)| s)
    }

    fn id(&self, name: &str) -> OpId {
        self.get(name).id
    }

    fn signer(&self, name: &str) -> &'static str {
        if HAND_BUILT.contains(&name) {
            "D1"
        } else {
            row(name).signer
        }
    }
}

/// Whether an op is an instance of one of L0's gaps.
type OpPredicate = dyn Fn(&Op) -> bool;

/// Stages 1–4 and 6 on a replica pinned to `R1` with root key `R`.
fn static_stages(frame: &[u8]) -> Result<(), Error> {
    let f = parse_frame(frame)?;
    rules_version(f.body, &[RULES_V1])?;
    let decoded = decode_body(f.body)?;
    check_binding(&decoded.op, &repo("R1"), &key("R"))?;
    verify_op(f.body, &decoded.op.signer, f.signature)
}

/// Every op of the file: body, length, `OpId` and signature, byte for byte;
/// each body decodes to the op it was built from, re-encodes to itself,
/// verifies, and passes stages 1–4 and 6.
#[test]
fn ops_match_byte_for_byte() {
    let v = vectors_b7();
    let b7 = B7::build();
    let ops = v["ops"].as_object().unwrap();
    assert_eq!(ops.len(), FIXTURE_ROWS.len() + HAND_BUILT.len());
    for name in FIXTURE_ROWS.iter().chain(HAND_BUILT.iter()) {
        let want = &ops[*name];
        let got = b7.get(name);
        assert_eq!(want["signer"].as_str().unwrap(), b7.signer(name), "{name}");
        assert_eq!(
            hex(&got.body),
            want["body"].as_str().unwrap(),
            "{name} body"
        );
        assert_eq!(
            got.body.len() as u64,
            want["body_len"].as_u64().unwrap(),
            "{name} length"
        );
        assert_eq!(
            hex(&got.id.0),
            want["op_id"].as_str().unwrap(),
            "{name} OpId"
        );
        assert_eq!(
            hex(&got.signature),
            want["signature"].as_str().unwrap(),
            "{name} signature"
        );

        let decoded = decode_body(&got.body).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            decoded.op, got.op,
            "{name} decodes to the op it was built from"
        );
        assert_eq!(decoded.id, got.id);
        assert_eq!(encode(&decoded.op), got.body);
        assert_eq!(op_id(&got.body), got.id);
        assert_eq!(static_stages(&frame(got)), Ok(()), "{name} stages 1–4, 6");
    }
    // The intent numbers the file records are the ones the ops carry.
    for (name, n) in v["intents"].as_object().unwrap() {
        assert_eq!(
            b7.get(name).op.intent,
            IntentId::from_u64(n.as_u64().unwrap()),
            "{name} intent"
        );
    }
}

/// The file's bytes, read directly: each decodes, re-encodes to itself, and
/// its signature verifies under the decoded signer through stages 1–4 and 6.
#[test]
fn vector_bytes_decode_directly() {
    let v = vectors_b7();
    for (name, want) in v["ops"].as_object().unwrap() {
        let body = unhex(want["body"].as_str().unwrap());
        let decoded = decode_body(&body).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(encode(&decoded.op), body, "{name}");
        assert_eq!(hex(&decoded.id.0), want["op_id"].as_str().unwrap());
        let signature: [u8; 64] = unhex(want["signature"].as_str().unwrap())
            .try_into()
            .unwrap();
        assert_eq!(decoded.op.signer, key(want["signer"].as_str().unwrap()));
        assert_eq!(
            static_stages(&encode_frame(&body, &signature)),
            Ok(()),
            "{name}"
        );
    }
}

/// The file covers each gap of L0, case by case, and L0's own ops cover
/// none of them (so the gap was real).
///
/// Each case lists its **instances**, ops of the uncovered encoding, and
/// its **companions**, ops that exercise it without being one: the moves a
/// tree `Undo` covers, and the deletes whose positions count an inserted
/// text's scalars. Every instance must satisfy the case's predicate, and
/// every companion its own relation to the instances.
#[test]
fn cases_cover_the_l0_gaps() {
    let v = vectors_b7();
    let b7 = B7::build();
    let decode = |hex_body: &str| decode_body(&unhex(hex_body)).unwrap().op;
    let new_dir =
        |op: &Op| matches!(&op.payload, Payload::Move(m) if m.child == NodeRef::New(NodeKind::Dir));
    let undo_tree =
        |op: &Op| op.target == Target::Tree && matches!(op.payload, Payload::Undo { .. });
    let revert_tree =
        |op: &Op| op.target == Target::Tree && matches!(op.payload, Payload::Revert { .. });
    let anchor_frontier =
        |op: &Op| matches!(&op.payload, Payload::Anchor(a) if !a.frontier.is_empty());
    let non_bmp_insert = |op: &Op| {
        matches!(&op.payload, Payload::Insert { text, .. }
            if !text.is_ascii() && text.chars().any(|c| c > '\u{ffff}'))
    };
    let checks: [(&str, &OpPredicate); 5] = [
        ("move_new_dir", &new_dir),
        ("undo_tree", &undo_tree),
        ("revert_tree", &revert_tree),
        ("anchor_nonempty_frontier", &anchor_frontier),
        ("insert_non_ascii", &non_bmp_insert),
    ];
    let cases = v["cases"].as_object().unwrap();
    assert_eq!(cases.len(), checks.len());
    let names = |case: &str, field: &str| -> Vec<String> {
        cases[case][field]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap().to_owned())
            .collect()
    };
    let l0 = support::vectors();
    for (case, holds) in checks {
        let instances = names(case, "instances");
        assert!(!instances.is_empty(), "{case}");
        for name in &instances {
            assert!(holds(&b7.get(name).op), "{case}: {name}");
            assert!(
                holds(&decode(v["ops"][name]["body"].as_str().unwrap())),
                "{case}: {name} from the file"
            );
        }
        for (name, op) in l0["ops"].as_object().unwrap() {
            assert!(
                !holds(&decode(op["body"].as_str().unwrap())),
                "{case}: L0 already has {name}"
            );
        }
        let companions = names(case, "companions");
        for name in &companions {
            assert!(!holds(&b7.get(name).op), "{case}: {name} is a companion");
        }
        match case {
            // The tree `Undo` covers its companions: tree moves of its
            // target author and intent.
            "undo_tree" => {
                let Payload::Undo { target } = &b7.get(&instances[0]).op.payload else {
                    unreachable!()
                };
                assert_eq!(companions, ["m4", "m5"]);
                for name in &companions {
                    let op = &b7.get(name).op;
                    assert!(matches!(op.payload, Payload::Move(_)), "{name}");
                    assert_eq!((op.author, op.intent), (target.author, target.intent));
                }
            }
            // Deletes in the inserted text's document, each on the version
            // its predecessor left: b7u1 ← b7u2 ← b7u3.
            "insert_non_ascii" => {
                assert_eq!(companions, ["b7u2", "b7u3"]);
                let mut prev = b7.get(&instances[0]);
                for name in &companions {
                    let op = &b7.get(name).op;
                    assert!(matches!(op.payload, Payload::Delete { .. }), "{name}");
                    assert_eq!(op.target, prev.op.target, "{name}");
                    assert_eq!(op.parents.iter().copied().collect::<Vec<_>>(), [prev.id]);
                    prev = b7.get(name);
                }
            }
            _ => assert!(companions.is_empty(), "{case}"),
        }
    }
    // Text is UTF-8 counted in bytes, positions count scalars (F1).
    // `b7u1`: tag 01, pos u32 2, str length u32 10, then C3 A9, E2 82 AC,
    // F0 9D 84 9E, 7A.
    assert!(
        b7.get("b7u1")
            .body
            .ends_with(&unhex("01000000020000000ac3a9e282acf09d849e7a")),
        "b7u1 payload: Insert, pos 2, a 10-byte str"
    );
    // `b7u3` deletes position 4 of "ab" U+00E9 U+1D11E "z": the "z" as a
    // scalar position, which is UTF-16 unit 5.
    let version = "ab\u{e9}\u{1d11e}z";
    assert_eq!(version.chars().nth(4), Some('z'));
    assert_eq!(
        version.chars().take(4).map(char::len_utf16).sum::<usize>(),
        5
    );
    assert_eq!(
        b7.get("b7u3").op.payload,
        Payload::Delete { pos: 4, len: 1 }
    );
}

/// The tree entries of `m1` and `c0`, as `(parent, name)`.
fn placed(l: &Ledger, b7: &B7) -> [(NodeId, String); 2] {
    let nodes = l.tree().nodes();
    ["m1", "c0"].map(|n| {
        let e = &nodes[&node(&b7.world, n)];
        (e.parent, e.name.clone())
    })
}

/// Delivered with their closure in a causal order to a ledger pinned to
/// `R1`, every op is admitted except `AN4` (`InvalidAnchor:NotAntichain`,
/// §F). The kernels show what each case encodes:
///
/// - the tree `Undo` and `Revert` each change the tree: after `m5`, `m1` and
///   `c0` are under `m3`; `tu` undoes intent p10 (`m4`, `m5`), putting `m1`
///   back under `ROOT` as "b.md" (`m2`) and `c0` as "notes.md" (`c0`); `b7rv`
///   reverts `tu`, so both are under `m3` again, with level `UNDO_OWN`
///   (undo spec V3);
/// - `m3` and `b7d` are directories;
/// - `b7u2` deletes the U+20AC of `b7u1` and `b7u3` its "z", at scalar
///   position 4 (UTF-16 unit 5);
/// - `b7an`'s two-element frontier is admitted.
#[test]
fn ledger_admits_each_case() {
    let b7 = B7::build();
    let mut l: Ledger = ledger(&[1]);
    let deliver = |l: &mut Ledger, name: &str| {
        let want = if name == "AN4" {
            "new:InvalidAnchor:NotAntichain"
        } else {
            "new:admitted"
        };
        assert_eq!(l.deliver(&frame(b7.get(name))).to_string(), want, "{name}");
    };
    let m3 = node(&b7.world, "m3");
    let root = NodeId::ROOT;

    for name in BEFORE_UNDO {
        deliver(&mut l, name);
    }
    let under_m3 = [(m3, "a.md".to_owned()), (m3, "notes.md".to_owned())];
    assert_eq!(placed(&l, &b7), under_m3, "after m5");

    deliver(&mut l, "tu");
    assert_eq!(
        placed(&l, &b7),
        [(root, "b.md".to_owned()), (root, "notes.md".to_owned())],
        "after tu"
    );

    for name in AFTER_UNDO {
        deliver(&mut l, name);
    }
    assert_eq!(placed(&l, &b7), under_m3, "after b7rv");
    assert_eq!(
        l.control_level(&b7.id("tu")),
        Some((Level::UndoOwn, actor("P")))
    );
    assert_eq!(
        l.control_level(&b7.id("b7rv")),
        Some((Level::UndoOwn, actor("P")))
    );

    let nodes = l.tree().nodes();
    let b7d = NodeId(b7.id("b7d").0);
    assert_eq!(l.node_kind(&m3), Some(NodeKind::Dir));
    assert_eq!(l.node_kind(&b7d), Some(NodeKind::Dir));
    assert_eq!(nodes[&b7d].parent, m3);
    assert_eq!(nodes[&b7d].name, "\u{e9}t\u{e9}");

    // Document c0, restricted to `t0`, `tX` and `b7u1` (the diagnostic text
    // also holds `k1`'s proposal "z"): "Xab", then U+00E9 U+1D11E. U+20AC,
    // `CharId (b7u1, 1)`, and "z", `(b7u1, 3)`, are deleted.
    let c0 = node(&b7.world, "c0");
    let mine = [b7.id("t0"), b7.id("tX"), b7.id("b7u1")];
    let visible: Vec<_> = l
        .text_replica(&c0)
        .unwrap()
        .visible()
        .into_iter()
        .filter(|c| mine.contains(&c.id.op))
        .collect();
    let text: String = visible.iter().map(|c| c.value).collect();
    assert_eq!(text, "Xab\u{e9}\u{1d11e}");
    let b7u1 = b7.id("b7u1");
    let ids: Vec<CharId> = visible.iter().map(|c| c.id).collect();
    for (offset, present) in [(0, true), (1, false), (2, true), (3, false)] {
        assert_eq!(
            ids.contains(&CharId { op: b7u1, offset }),
            present,
            "(b7u1, {offset})"
        );
    }
}
