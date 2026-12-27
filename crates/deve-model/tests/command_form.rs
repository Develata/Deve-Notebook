//! Differential checks against the signed S2 and P5 fixtures.

use deve_model::code::{Code, InvalidParamsReason};
use deve_model::request::{Command, CommandBase, DecodeError, EditInput, RequestV1, Splice};
use deve_model::{ActorId, BranchId, Frontier, IntentId, NodeId, OpId, RepoId, alias_fingerprint};
use serde_json::Value;
use sha2::{Digest, Sha256};

const B5: &str = include_str!("../../../docs/research/2026-11-24-b5-vectors/vectors.json");
const S2: &str = include_str!("../../../docs/research/2026-12-02-s2-vectors/vectors.json");
const P5: &str = include_str!("../../../docs/research/2026-12-15-p5-vectors/vectors.json");

fn vectors(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn hex(input: &str) -> Vec<u8> {
    assert_eq!(input.len() % 2, 0);
    (0..input.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&input[i..i + 2], 16).unwrap())
        .collect()
}

fn bytes(value: &Value) -> Vec<u8> {
    hex(string(value))
}

fn request_bytes(vector: &Value) -> Vec<u8> {
    let bytes = bytes(&vector["request"]);
    assert_eq!(bytes.len() as u64, vector["request_len"].as_u64().unwrap());
    bytes
}

fn actor(label: &str) -> ActorId {
    let mut id = [0; 32];
    id[..label.len()].copy_from_slice(label.as_bytes());
    ActorId(id)
}

struct Fixtures(Value);

impl Fixtures {
    fn new() -> Self {
        Self(vectors(B5))
    }

    fn repo(&self) -> RepoId {
        RepoId(bytes(&self.0["repos"]["R1"]).try_into().unwrap())
    }

    /// B5's op by name; `gH`, the one P5 fixture op, from P5's vectors.
    fn op(&self, name: &Value) -> OpId {
        let name = string(name);
        let id = if name == "gH" {
            bytes(&vectors(P5)["p5_fixture_ops"]["gH"]["op_id"])
        } else {
            bytes(&self.0["ops"][name]["op_id"])
        };
        OpId(id.try_into().unwrap())
    }

    fn node(&self, name: &Value) -> NodeId {
        match string(name) {
            "ROOT" => NodeId::ROOT,
            "TRASH" => NodeId::TRASH,
            _ => NodeId(self.op(name).0),
        }
    }

    fn intent(&self, value: &Value) -> IntentId {
        IntentId::from_u64(value.as_u64().unwrap_or_else(|| {
            let (label, number) = string(value).split_once(" (").unwrap();
            let number: u64 = number.strip_suffix(')').unwrap().parse().unwrap();
            assert_eq!(self.0["intents"][label].as_u64(), Some(number));
            number
        }))
    }

    fn base(&self, fields: &Value) -> CommandBase {
        CommandBase {
            branch: branch(&fields["branch"]),
            base: fields["base"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| self.op(x))
                .collect(),
            intent: self.intent(&fields["intent"]),
        }
    }

    fn command<'a>(&self, method: &str, a: &'a Value) -> Command<'a> {
        let base = || self.base(&a["B"]);
        let parent = || self.node(&a["parent"]);
        let node = || self.node(&a["node"]);
        let dst = || self.node(&a["dst"]);
        let name = || string(&a["name"]);
        match method {
            "doc.create" => Command::DocCreate {
                parent: parent(),
                base: base(),
                name: name(),
            },
            "dir.create" => Command::DirCreate {
                parent: parent(),
                base: base(),
                name: name(),
            },
            "tree.rename" => Command::TreeRename {
                node: node(),
                base: base(),
                name: name(),
            },
            "tree.move" => Command::TreeMove {
                node: node(),
                base: base(),
                dst: dst(),
            },
            "tree.delete" => Command::TreeDelete {
                node: node(),
                base: base(),
            },
            "tree.restore" => Command::TreeRestore {
                node: node(),
                base: base(),
                dst: dst(),
            },
            "doc.edit" => Command::DocEdit {
                doc: self.node(&a["doc"]),
                base: base(),
                merge: a["merge"].as_bool().unwrap(),
                input: edit_input(&a["input"]),
            },
            "anchor.create" => Command::AnchorCreate {
                base: base(),
                name: name(),
                message: string(&a["message"]),
            },
            "undo.intent" => Command::UndoIntent {
                base: base(),
                target_author: actor(string(&a["target_author"])),
                target_intent: self.intent(&a["target_intent"]),
            },
            "redo.ops" => Command::RedoOps {
                base: base(),
                targets: a["targets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| self.op(x))
                    .collect(),
            },
            "branch.alias.put" => Command::BranchAliasPut {
                name: name(),
                expected: (!a["expected"].is_null()).then(|| branch(&a["expected"])),
                to: branch(&a["to"]),
                intent: self.intent(&a["intent"]),
            },
            "branch.alias.remove" => Command::BranchAliasRemove {
                name: name(),
                expected: branch(&a["expected"]),
                intent: self.intent(&a["intent"]),
            },
            _ => panic!("unexpected fixture method {method}"),
        }
    }

    fn frame(&self, name: &str) -> Vec<u8> {
        let op = &self.0["ops"][name];
        let body = bytes(&op["body"]);
        let len = u32::try_from(body.len()).unwrap();
        [
            len.to_be_bytes().as_slice(),
            &body,
            &bytes(&op["signature"]),
        ]
        .concat()
    }
}

fn branch(value: &Value) -> BranchId {
    match string(value) {
        "MAIN" => BranchId::MAIN,
        "B" => BranchId([b'B'; 16]),
        "C" => BranchId([b'C'; 16]),
        label => panic!("unknown fixture branch {label}"),
    }
}

fn edit_input(value: &Value) -> EditInput<'_> {
    match value.get("splices") {
        Some(splices) => EditInput::Splices(
            splices
                .as_array()
                .unwrap()
                .iter()
                .map(|s| Splice {
                    pos: s[0].as_u64().unwrap().try_into().unwrap(),
                    len: s[1].as_u64().unwrap().try_into().unwrap(),
                    text: string(&s[2]),
                })
                .collect(),
        ),
        None => EditInput::Whole(string(&value["whole"])),
    }
}

fn assert_encoding(name: &str, vector: &Value, request: &RequestV1<'_>) {
    let actual = request.encode();
    assert!(
        actual == request_bytes(vector),
        "{name}: request bytes differ"
    );
    assert_size_and_digest(name, vector, request);
}

fn assert_size_and_digest(name: &str, vector: &Value, request: &RequestV1<'_>) {
    assert_eq!(
        request.encoded_len(),
        vector["request_len"].as_u64().unwrap(),
        "{name}"
    );
    assert_eq!(
        request.digest().as_slice(),
        bytes(&vector["digest"]),
        "{name}: digest"
    );
}

fn assert_command(name: &str, vector: &Value, request: &RequestV1<'_>) {
    assert_encoding(name, vector, request);
    let raw = request_bytes(vector);
    let decoded = RequestV1::decode_command(&raw).unwrap_or_else(|err| panic!("{name}: {err}"));
    assert_eq!(&decoded, request, "{name}: decoded typed input");
}

#[test]
fn alias_fingerprint_p5_vectors() {
    let cases = &vectors(P5)["alias_fingerprints"];
    for key in ["F1", "F2"] {
        let case = &cases[key];
        let mut rows: Vec<_> = case["rows"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, id)| (name.as_str(), branch(id)))
            .collect();
        rows.sort_unstable_by_key(|row| row.0);
        let expected: [u8; 32] = bytes(&case["fingerprint"]).try_into().unwrap();
        assert_eq!(alias_fingerprint(rows.iter().copied()), Some(expected));
        rows.retain(|row| row.0 != "main");
        assert_eq!(alias_fingerprint(rows), Some(expected));
    }
}

#[test]
fn alias_fingerprint_requires_order_and_unique_names() {
    let b = BranchId([b'B'; 16]);
    let c = BranchId([b'C'; 16]);
    assert_eq!(alias_fingerprint([("z", b), ("a", c)]), None);
    assert_eq!(alias_fingerprint([("a", b), ("a", c)]), None);
    assert_eq!(alias_fingerprint([("main", b)]), None);
    assert_eq!(alias_fingerprint([("main", BranchId::MAIN); 2]), None);
    let implicit = alias_fingerprint([("a", b), ("é", c)]).unwrap();
    assert_eq!(
        alias_fingerprint([("a", b), ("main", BranchId::MAIN), ("é", c)]),
        Some(implicit)
    );
}

#[test]
fn command_form_p5_catalog_vectors() {
    let f = Fixtures::new();
    let p5 = vectors(P5);
    let commands = p5["commands"].as_object().unwrap();
    assert_eq!(commands.len(), 20);
    for (name, vector) in commands {
        let method = string(&vector["method"]);
        assert_eq!(vector["method_version"], 1);
        let request = RequestV1::command(
            f.repo(),
            actor(string(&vector["author"])),
            f.command(method, &vector["args"]),
        )
        .unwrap();
        assert_command(name, vector, &request);
    }
}

#[test]
fn command_form_s2_doc_edit_vectors() {
    let f = Fixtures::new();
    let s2 = vectors(S2);
    let p5 = vectors(P5);
    for (name, author, merge, input) in [
        ("C1", "P", false, two_splices("é")),
        ("C2", "Q", false, two_splices("é")),
        ("C3", "P", true, two_splices("é")),
        ("C4", "P", false, two_splices("e\u{301}")),
        ("C5", "P", false, EditInput::Whole("hi éc\n")),
    ] {
        let request = RequestV1::command(
            f.repo(),
            actor(author),
            Command::DocEdit {
                doc: f.node(&Value::from("c0")),
                base: CommandBase {
                    branch: BranchId::MAIN,
                    base: Frontier::from([f.op(&Value::from("t0"))]),
                    intent: IntentId::from_u64(1000),
                },
                merge,
                input,
            },
        )
        .unwrap();
        assert_command(name, &s2["commands"][name], &request);
        assert_size_and_digest(name, &p5["reproduced"][name], &request);
    }
}

fn two_splices(text: &str) -> EditInput<'_> {
    EditInput::Splices(vec![
        Splice {
            pos: 0,
            len: 0,
            text: "hi ",
        },
        Splice {
            pos: 3,
            len: 2,
            text,
        },
    ])
}

#[test]
fn command_form_signed_entry_vectors_unchanged() {
    let f = Fixtures::new();
    let s2 = vectors(S2);
    let p5 = vectors(P5);
    let g1 = f.frame("g1");
    let g2 = f.frame("g2");
    let mut bad_sig = g1.clone();
    *bad_sig.last_mut().unwrap() ^= 1;
    let cases: [(&str, &[&[u8]]); 4] = [
        ("E1", &[&g1]),
        ("E2", &[&g1, &g2]),
        ("E3", &[&g2, &g1]),
        ("E4", &[&bad_sig]),
    ];
    for (name, frames) in cases {
        let request = RequestV1::signed_entry(f.repo(), frames).unwrap();
        assert_encoding(name, &s2["signed_entries"][name], &request);
        assert_size_and_digest(name, &p5["reproduced"][name], &request);
    }
}

#[test]
fn command_form_rejects_not_encodable_vectors() {
    use DecodeError as E;

    let p5 = vectors(P5);
    let mut count = 0;
    for (name, vector) in p5["negative"].as_object().unwrap() {
        if vector["group"] != "not encodable" {
            continue;
        }
        count += 1;
        let expected = match string(&vector["decoder"]) {
            "option tag" => E::InvalidTag {
                field: "option",
                tag: 2,
            },
            "trailing bytes" => E::TrailingBytes,
            "length overflow" => E::Length,
            "set out of order or repeated" => E::SetOrder,
            "method_version is not 1" => E::MethodVersion(2),
            "invalid UTF-8" => E::Utf8,
            reason => panic!("unexpected fixture reason {reason}"),
        };
        let raw = request_bytes(vector);
        assert_eq!(RequestV1::decode_command(&raw), Err(expected), "{name}");
    }
    assert_eq!(count, 7);
}

#[test]
fn command_form_other_digests() {
    let p5 = vectors(P5);
    let f = Fixtures::new();
    for name in ["D1", "D2", "D3", "D4"] {
        let vector = &p5["negative"][name];
        assert_eq!(vector["group"], "legal bytes, other digest");
        let original = &p5["commands"][string(&vector["of"])];
        let mut args = original["args"].clone();
        let author = if name == "D1" {
            actor("E")
        } else {
            actor(string(&original["author"]))
        };
        match name {
            "D2" => args["B"]["intent"] = Value::from(2013),
            "D3" => args["expected"] = Value::from("MAIN"),
            "D4" => args["name"] = Value::from("ne\u{301}w.md"),
            _ => {}
        }
        let command = f.command(string(&original["method"]), &args);
        let request = RequestV1::command(f.repo(), author, command).unwrap();
        assert_command(name, vector, &request);
        assert_ne!(
            request.digest().as_slice(),
            bytes(&original["digest"]),
            "{name}"
        );
    }

    // N6 is outside the typed catalog. Hash its published bytes without decoding.
    let n6 = &p5["negative"]["N6"];
    let mut hash = Sha256::new();
    hash.update(b"deve-notebook.request-digest\0");
    hash.update(request_bytes(n6));
    let digest: [u8; 32] = hash.finalize().into();
    assert_eq!(digest.as_slice(), bytes(&n6["digest"]));
    assert_ne!(digest.as_slice(), bytes(&p5["commands"]["RD1"]["digest"]));
}

#[test]
fn command_form_argument_rejections_are_encodable() {
    let p5 = vectors(P5);
    let f = Fixtures::new();
    let mut count = 0;
    for (name, vector) in p5["negative"].as_object().unwrap() {
        if vector["group"] != "argument rejection before settlement" {
            continue;
        }
        count += 1;
        let command = f.command(string(&vector["method"]), &vector["args"]);
        let request = RequestV1::command(f.repo(), actor("P"), command).unwrap();
        assert_command(name, vector, &request);
    }
    assert_eq!(count, 17);
}

#[test]
fn command_form_unknown_tags_versions_and_truncation() {
    let s2 = vectors(S2);
    let raw = request_bytes(&s2["commands"]["C5"]);
    let args = 35 + 4 + "doc.edit".len() + 2 + 32;
    let merge = args + 32 + 16 + 4 + 32 + 16;
    for (offset, byte, error) in [
        (1, 2, DecodeError::RequestVersion(2)),
        (
            34,
            2,
            DecodeError::InvalidTag {
                field: "request form",
                tag: 2,
            },
        ),
        (39, b'D', DecodeError::UnknownMethod),
        (
            merge,
            2,
            DecodeError::InvalidTag {
                field: "merge",
                tag: 2,
            },
        ),
        (
            merge + 1,
            3,
            DecodeError::InvalidTag {
                field: "edit input",
                tag: 3,
            },
        ),
    ] {
        let mut invalid = raw.clone();
        invalid[offset] = byte;
        assert_eq!(
            RequestV1::decode_command(&invalid),
            Err(error),
            "byte {offset}"
        );
    }
    for end in 0..raw.len() {
        assert_eq!(
            RequestV1::decode_command(&raw[..end]),
            Err(DecodeError::Length),
            "prefix length {end}"
        );
    }
    let mut invalid = raw.clone();
    invalid[args + 32 + 16..][..4].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(
        RequestV1::decode_command(&invalid),
        Err(DecodeError::Length)
    );
}

#[test]
fn command_form_redo_encodes_nonempty_sets_in_raw_order() {
    let low = OpId([0x01; 32]);
    let high = OpId([0x80; 32]);
    let request = RequestV1::command(
        RepoId([0x74; 32]),
        actor("P"),
        Command::RedoOps {
            base: CommandBase {
                branch: BranchId::MAIN,
                base: Frontier::from([high, low, high]),
                intent: IntentId::from_u64(1),
            },
            targets: [high, low].into_iter().collect(),
        },
    )
    .unwrap();
    let raw = request.encode();
    let set = [b"\0\0\0\x02".as_slice(), &low.0, &high.0].concat();
    let base_set = 35 + 4 + "redo.ops".len() + 2 + 32 + 16;
    assert_eq!(&raw[base_set..][..set.len()], set);
    assert!(raw.ends_with(&set));
    assert_eq!(RequestV1::decode_command(&raw), Ok(request));
}

#[test]
fn command_form_code_names_and_detail_tags() {
    for (code, name, sub, tag) in [
        (
            Code::DependsOnRejectedRequest,
            "DependsOnRejectedRequest",
            None,
            0,
        ),
        (Code::UnknownBase, "UnknownBase", None, 0),
        (Code::EmptyUndo, "EmptyUndo", None, 0),
        (Code::InvalidRevert, "InvalidRevert", None, 0),
        (Code::OutOfRange, "OutOfRange", None, 0),
        (Code::AliasChanged, "AliasChanged", None, 0),
        (
            Code::MalformedFraming,
            "Malformed{framing}",
            Some("framing"),
            0,
        ),
        (
            Code::MalformedUndoTarget,
            "Malformed{undo-target}",
            Some("undo-target"),
            0,
        ),
        (
            Code::MalformedAuthDeps,
            "Malformed{auth_deps}",
            Some("auth_deps"),
            0,
        ),
        (Code::BadSignature, "BadSignature", None, 0),
        (
            Code::UnauthorizedRevoked,
            "Unauthorized:Revoked",
            Some("Revoked"),
            0,
        ),
        (
            Code::InvalidAnchorNotAntichain,
            "InvalidAnchor:NotAntichain",
            Some("NotAntichain"),
            0,
        ),
        (Code::DependsOnHeld, "DependsOnHeld", None, 0),
        (Code::CapacityExceeded, "CapacityExceeded", None, 0),
        (Code::TooManyChanges, "TooManyChanges", None, 0),
        (
            Code::BaseConflictRunBroken,
            "BaseConflict:RunBroken",
            Some("RunBroken"),
            0x0010,
        ),
        (
            Code::BaseConflictGapBroken,
            "BaseConflict:GapBroken",
            Some("GapBroken"),
            0x0010,
        ),
        (
            Code::BaseConflictAmbiguousSlide,
            "BaseConflict:AmbiguousSlide",
            Some("AmbiguousSlide"),
            0x0010,
        ),
        (
            Code::BaseConflictMovedToTrash,
            "BaseConflict:MovedToTrash",
            Some("MovedToTrash"),
            0x0010,
        ),
        (
            Code::BaseNotRepresentable,
            "BaseNotRepresentable",
            None,
            0x0011,
        ),
        (Code::NodeNotInBase, "NodeNotInBase", None, 0x0012),
        (Code::TargetTrashed, "TargetTrashed", None, 0x0012),
        (Code::TargetUnplaced, "TargetUnplaced", None, 0x0012),
        (
            Code::NodeChangedName,
            "NodeChanged:name",
            Some("name"),
            0x0012,
        ),
        (
            Code::NodeChangedParent,
            "NodeChanged:parent",
            Some("parent"),
            0x0012,
        ),
        (
            Code::NodeNotPlacedNode,
            "NodeNotPlaced:node",
            Some("node"),
            0x0012,
        ),
        (
            Code::NodeNotPlacedParent,
            "NodeNotPlaced:parent",
            Some("parent"),
            0x0012,
        ),
        (
            Code::NodeNotPlacedDst,
            "NodeNotPlaced:dst",
            Some("dst"),
            0x0012,
        ),
        (
            Code::NotADirectoryTargetParent,
            "NotADirectoryTarget:parent",
            Some("parent"),
            0x0012,
        ),
        (
            Code::NotADirectoryTargetDst,
            "NotADirectoryTarget:dst",
            Some("dst"),
            0x0012,
        ),
        (Code::NotTrashedInBase, "NotTrashedInBase", None, 0x0012),
        (Code::DescendantsChanged, "DescendantsChanged", None, 0x0012),
        (Code::NameExists, "NameExists", None, 0x0012),
        (Code::WouldCreateCycle, "WouldCreateCycle", None, 0x0012),
        (
            Code::SigningRefusedRevoked,
            "SigningRefused:Revoked",
            Some("Revoked"),
            0x0013,
        ),
        (
            Code::SigningRefusedLeaseExpired,
            "SigningRefused:LeaseExpired",
            Some("LeaseExpired"),
            0x0013,
        ),
        (
            Code::SigningRefusedNoGrant,
            "SigningRefused:NoGrant",
            Some("NoGrant"),
            0x0013,
        ),
        (
            Code::AliasNotAuthorizedRevoked,
            "AliasNotAuthorized:Revoked",
            Some("Revoked"),
            0x0013,
        ),
        (
            Code::AliasNotAuthorizedLeaseExpired,
            "AliasNotAuthorized:LeaseExpired",
            Some("LeaseExpired"),
            0x0013,
        ),
        (
            Code::AliasNotAuthorizedNoGrant,
            "AliasNotAuthorized:NoGrant",
            Some("NoGrant"),
            0x0013,
        ),
    ] {
        assert_eq!(code.name(), name);
        assert_eq!(code.sub_code(), sub, "{name}");
        assert!(code.is_recorded(), "{name}");
        assert_eq!(code.detail_tag(), Some(tag), "{name}");
        assert_eq!(Code::from_recorded_name(name), Some(code));
    }

    for (code, name) in [
        (Code::AuthorNotBound, "AuthorNotBound"),
        (Code::CommandNeedsHostSession, "CommandNeedsHostSession"),
        (Code::ClockUnavailable, "ClockUnavailable"),
        (Code::RequestConflict, "RequestConflict"),
        (Code::AliasReserved, "AliasReserved"),
        (Code::SplicesOutOfOrder, "SplicesOutOfOrder"),
        (Code::InitLedgerNotEmpty, "InitLedgerNotEmpty"),
        (Code::NotInitialized, "NotInitialized"),
        (Code::UnknownAnchor, "UnknownAnchor"),
        (Code::AnchorBranchMismatch, "AnchorBranchMismatch"),
    ] {
        assert_eq!(code.name(), name);
        assert_eq!(code.sub_code(), None, "{name}");
        assert!(!code.is_recorded(), "{name}");
        assert_eq!(code.detail_tag(), None, "{name}");
        assert_eq!(Code::from_recorded_name(name), None);
    }

    for (reason, name) in [
        (InvalidParamsReason::ReservedNode, "ReservedNode"),
        (InvalidParamsReason::InvalidName, "InvalidName"),
        (InvalidParamsReason::MessageTooLong, "MessageTooLong"),
    ] {
        assert_eq!(reason.name(), name);
        let code = Code::InvalidParams(reason);
        assert_eq!(code.name(), "InvalidParams");
        assert_eq!(code.sub_code(), None);
        assert!(!code.is_recorded());
        assert_eq!(code.detail_tag(), None);
    }
    for name in [
        "InvalidParams",
        "StoreMissing",
        "DerivedMissing",
        "MissingDependency",
        "NodeChanged:dst",
        "Malformed:framing",
        "Unauthorized{Revoked}",
    ] {
        assert_eq!(Code::from_recorded_name(name), None, "{name}");
    }
}
