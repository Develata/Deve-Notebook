//! The "Encoding vectors" of `docs/work/1b-b5.md` §F that stages 1–4 decide:
//! each negative vector with its exact error, the stage-3 double errors,
//! the positive vectors, the framing edges and frame lengths.
//!
//! The size boundary pair (a 1 MiB body admitted by the decoder, one more
//! byte `Malformed{size}`) is in `vectors.rs`, next to the vector it
//! reproduces. The signature vectors are in `signatures.rs`. What needs the
//! past or a store is L3's: recording, parking of dependents, `duplicate`
//! responses, and the stage-9 double error (`WrongParentDag` over
//! `BranchViolation`).
//!
//! Each vector starts from a fixture row encoded by this crate and changes
//! either the `Op` value (the encoder is faithful, so it writes unsorted or
//! out-of-bound values as given) or the raw bytes, at offsets computed from
//! the §A.3 layout.

mod common;
mod support;

use deve_crdt::ReplayError;
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_ledger::{
    Decoded, Error, MAX_ANCHOR_MESSAGE_LEN, MAX_BODY_LEN, MAX_LABEL_LEN, MAX_NAME_LEN, Malformed,
    RULES_V1, check_binding, decode_body, decode_frame, encode, encode_frame, key_is_valid,
    parse_frame, rules_version, sign_op, verify_op,
};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentKey, NodeId, NodeRef,
    Op, OpId, Payload, ProposalScope, SignerKey, Target, TextEvent, TextOp,
};
use std::sync::OnceLock;
use support::{
    SMALL_ORDER, World, actor, envelope_len, grant_option_offset, key, repo, seed, with_raw_payload,
};

fn world() -> &'static World {
    static WORLD: OnceLock<World> = OnceLock::new();
    WORLD.get_or_init(World::build)
}

/// The op of fixture row `id`.
fn op(id: &str) -> Op {
    world().get(id).op.clone()
}

/// The body of fixture row `id`.
fn body(id: &str) -> Vec<u8> {
    world().get(id).body.clone()
}

fn decode(op: &Op) -> Result<Decoded, Error> {
    decode_body(&encode(op))
}

fn malformed(detail: Malformed) -> Result<Decoded, Error> {
    Err(Error::Malformed(detail))
}

fn set_payload(mut op: Op, payload: Payload) -> Op {
    op.payload = payload;
    op
}

/// `op`'s grant payload, for editing.
fn grant_mut(op: &mut Op) -> &mut Grant {
    match &mut op.payload {
        Payload::Grant(g) => g,
        _ => panic!("not a grant"),
    }
}

/// Byte offsets of a grant payload's fields, from the §B.4 layout.
struct GrantLayout {
    authors_count: usize,
    first_actor_kind: usize,
    main: usize,
    proposals: usize,
    enrolment: usize,
}

fn grant_layout(op: &Op) -> GrantLayout {
    let Payload::Grant(g) = &op.payload else {
        panic!("not a grant")
    };
    let p = envelope_len(op); // the payload tag
    let authors_count = p + 1 + 32;
    let entries: usize = g.authors.iter().map(|a| 32 + 1 + 4 + a.label.len()).sum();
    let main = authors_count + 4 + entries;
    let proposals = main + 1;
    let list = match &g.proposals {
        ProposalScope::List(l) => 4 + 16 * l.len(),
        _ => 0,
    };
    let enrolment = proposals + 1 + list + 2 + 8;
    GrantLayout {
        authors_count,
        first_actor_kind: authors_count + 4 + 32,
        main,
        proposals,
        enrolment,
    }
}

/// Replaces the first occurrence of `from` in `bytes` by `to`.
fn replace(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let at = bytes
        .windows(from.len())
        .position(|w| w == from)
        .expect("pattern present");
    let mut out = bytes.to_vec();
    out[at..at + to.len()].copy_from_slice(to);
    out
}

fn concat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

// ---------------------------------------------------------------- stage 1

#[test]
fn framing_and_truncation() {
    let t0 = world().get("t0");
    let frame = encode_frame(&t0.body, &t0.signature);
    let framing = Err(Error::Malformed(Malformed::Framing));

    // A trailing byte after the signature.
    let mut long = frame.clone();
    long.push(0);
    assert_eq!(parse_frame(&long), framing);
    // A truncated body: the frame ends one byte short of `body_len + 64`.
    let mut short = frame.clone();
    short.remove(4 + 10);
    assert_eq!(parse_frame(&short), framing);
    // A truncated signature is copy-refused; the full copy after it decodes
    // and verifies.
    let err = parse_frame(&frame[..frame.len() - 1]).unwrap_err();
    assert_eq!(err, Error::Malformed(Malformed::Framing));
    assert!(err.is_copy_refused());
    let (decoded, signature) = decode_frame(&frame).unwrap();
    verify_op(&t0.body, &decoded.op.signer, signature).unwrap();

    // A body truncated with `body_len` to match fails at stage 3 at the
    // field it cuts, never as trailing bytes or size.
    for n in 2..t0.body.len() {
        let cut = &t0.body[..n];
        let e = decode_body(cut).unwrap_err();
        assert!(
            matches!(e, Error::Malformed(m) if m != Malformed::Trailing && m != Malformed::Size),
            "prefix {n}: {e}"
        );
        let framed = encode_frame(cut, &t0.signature);
        assert_eq!(
            decode_frame(&framed).map(|_| ()),
            Err(e),
            "framed prefix {n}"
        );
    }
    let last = t0.body.len() - 1;
    assert_eq!(decode_body(&t0.body[..last]), malformed(Malformed::Text));
    let tag_at = envelope_len(&t0.op);
    assert_eq!(
        decode_body(&t0.body[..tag_at]),
        malformed(Malformed::Payload)
    );
    assert_eq!(
        decode_body(&t0.body[..tag_at + 3]),
        malformed(Malformed::Pos)
    );
}

/// Cut a valid body one byte short of the end of each fixed-width field.
/// A.3 puts the signer and author (32 bytes each) between branch and grant.
/// In g1 the grant is absent, so intent immediately follows its option tag.
#[test]
fn truncated_fixed_width_fields() {
    let g1 = world().get("g1");
    let grant = grant_option_offset(&g1.op);
    assert!(g1.op.grant.is_none());
    let e1 = world().get("e1");
    let c0 = world().get("c0");
    let undo = world().get("uP");
    let target = envelope_len(&undo.op) + 1;
    for (row, end, field) in [
        (g1, grant - 64, Malformed::Branch),
        (g1, grant, Malformed::Author),
        (g1, grant + 1 + 16, Malformed::Intent),
        (e1, e1.body.len(), Malformed::Len),
        (c0, envelope_len(&c0.op) + 3 + 32, Malformed::NewParent),
        (undo, target + 32, Malformed::TargetAuthor),
        (undo, target + 32 + 16, Malformed::TargetIntent),
        (g1, grant_layout(&g1.op).enrolment, Malformed::LeaseTerm),
    ] {
        assert!(decode_body(&row.body).is_ok());
        assert_eq!(decode_body(&row.body[..end - 1]), malformed(field));
    }
}

#[test]
fn framing_edges() {
    let framing = Error::Malformed(Malformed::Framing);
    // Fewer than the 4 length bytes.
    assert_eq!(parse_frame(&[0, 0, 0]), Err(framing));
    // `body_len = 0` followed by 64 bytes: complete, but no version.
    let mut zero = 0u32.to_be_bytes().to_vec();
    zero.extend([0u8; 64]);
    let err = parse_frame(&zero).unwrap_err();
    assert_eq!(err, framing);
    assert!(err.is_copy_refused());
    // `body_len = 1` followed by 65 bytes.
    let mut one = 1u32.to_be_bytes().to_vec();
    one.extend([1u8; 65]);
    assert_eq!(parse_frame(&one), Err(framing));
    // `body_len = 2`: the smallest frame that reaches stage 2.
    let two = encode_frame(&[0, 1], &[0; 64]);
    assert_eq!(parse_frame(&two).unwrap().body, &[0, 1]);
    assert_eq!(decode_frame(&two).map(|_| ()), Err(Malformed::Repo.into()));
    // A valid body with one appended byte and `body_len` raised to match.
    let t0 = world().get("t0");
    let mut longer = t0.body.clone();
    longer.push(0);
    let frame = encode_frame(&longer, &t0.signature);
    assert_eq!(
        decode_frame(&frame).map(|_| ()),
        Err(Malformed::Trailing.into())
    );
}

/// Frame completeness in 64-bit arithmetic: lengths near `u32::MAX` do not
/// wrap.
#[test]
fn frame_length_in_64_bit_arithmetic() {
    let framing = Err(Error::Malformed(Malformed::Framing));
    for body_len in [u32::MAX, u32::MAX - 63, u32::MAX - 64, 0xffff_ffc0] {
        let mut frame = body_len.to_be_bytes().to_vec();
        frame.extend([1u8; 100]);
        assert_eq!(parse_frame(&frame), framing, "body_len {body_len:#x}");
    }
    // A truncated frame of a valid op.
    let t0 = world().get("t0");
    let frame = encode_frame(&t0.body, &t0.signature);
    for n in 0..frame.len() {
        assert_eq!(parse_frame(&frame[..n]), framing, "prefix {n}");
    }
}

// ---------------------------------------------------------------- stage 2

#[test]
fn rules_version_zero() {
    let zero = body("zero");
    let rules = Error::Malformed(Malformed::Rules);
    assert_eq!(rules_version(&zero, &[RULES_V1]), Err(rules));
    assert_eq!(
        rules_version(&zero, &[0, 1]),
        Err(rules),
        "0 is never supported"
    );
    assert_eq!(decode_body(&zero).map(|_| ()), Err(rules));
    let frame = encode_frame(&zero, &world().get("zero").signature);
    let err = decode_frame(&frame).unwrap_err();
    assert_eq!(err, rules);
    assert!(
        !err.is_copy_refused(),
        "rules 0 is rejected, not copy-refused"
    );
    // The version is read before the size.
    let mut big = zero.clone();
    big.resize(2 * MAX_BODY_LEN, 0);
    assert_eq!(decode_body(&big).map(|_| ()), Err(rules));
}

/// A complete frame of an unsupported version is copy-refused, whatever its
/// length, and the rest of its body is never read.
#[test]
fn unsupported_version_whatever_its_length() {
    let n2 = world().get("n2");
    let frame = encode_frame(&n2.body, &n2.signature);
    let err = decode_frame(&frame).unwrap_err();
    assert_eq!(err, Error::UnsupportedRules(2));
    assert!(err.is_copy_refused());
    for len in [2, 3, MAX_BODY_LEN + 1, 2 * MAX_BODY_LEN] {
        let mut body = vec![0xff; len];
        body[..2].copy_from_slice(&2u16.to_be_bytes());
        let frame = encode_frame(&body, &[0; 64]);
        assert_eq!(
            decode_frame(&frame).map(|_| ()),
            Err(Error::UnsupportedRules(2)),
            "length {len}"
        );
    }
    assert_eq!(
        rules_version(&[0xff, 0xff], &[RULES_V1]),
        Err(Error::UnsupportedRules(0xffff))
    );
    assert_eq!(decode_body(&n2.body), Err(Error::UnsupportedRules(2)));
}

// ---------------------------------------------------------------- stage 3

#[test]
fn dependency_sets_in_raw_order() {
    // `tw` has two parents, `e1b` two `auth_deps`, `AN4` a two-op frontier.
    for (row, first, second, detail) in [
        ("tw", "m1", "t0", Malformed::Parents),
        ("e1b", "c0", "g7", Malformed::AuthDeps),
        ("AN4", "t0", "tX", Malformed::Frontier),
    ] {
        let b = body(row);
        let (lo, hi) = {
            let (a, c) = (world().id(first).0, world().id(second).0);
            if a < c { (a, c) } else { (c, a) }
        };
        let sorted = concat(&[&lo, &hi]);
        let swapped = replace(&b, &sorted, &concat(&[&hi, &lo]));
        assert_eq!(decode_body(&swapped), malformed(detail), "{row} unsorted");
        let repeated = replace(&b, &sorted, &concat(&[&lo, &lo]));
        assert_eq!(decode_body(&repeated), malformed(detail), "{row} repeated");
    }
    // `parents ∩ auth_deps ≠ ∅`.
    let mut t = op("tX");
    t.auth_deps = Frontier::from([world().id("t0")]);
    assert_eq!(decode(&t), malformed(Malformed::Deps));
}

#[test]
fn option_bytes_and_flags() {
    // The envelope's `grant` option byte.
    let t0 = op("t0");
    let mut b = body("t0");
    b[grant_option_offset(&t0)] = 2;
    assert_eq!(decode_body(&b), malformed(Malformed::Grant));
    // A grant's `enrolment` option byte and `main` flag.
    let g1 = op("g1");
    let layout = grant_layout(&g1);
    let mut b = body("g1");
    assert_eq!(b[layout.enrolment], 0);
    b[layout.enrolment] = 2;
    assert_eq!(decode_body(&b), malformed(Malformed::Enrolment));
    let mut b = body("g1");
    assert_eq!(b[layout.main], 1);
    b[layout.main] = 2;
    assert_eq!(decode_body(&b), malformed(Malformed::Main));
}

#[test]
fn unknown_tags() {
    // Target.
    let mut b = body("t0");
    assert_eq!(b[34], 0x02);
    b[34] = 0x03;
    assert_eq!(decode_body(&b), malformed(Malformed::Target));
    // Payload kinds, including the gaps around the defined ones.
    let t0 = op("t0");
    let insert_body = [0, 0, 0, 0, 0, 0, 0, 1, b'z'];
    for tag in [0x00, 0x06, 0x0f, 0x14, 0x1f, 0x23, 0x80, 0xff] {
        let b = with_raw_payload(&t0, &concat(&[&[tag], &insert_body]));
        assert_eq!(
            decode_body(&b),
            malformed(Malformed::Payload),
            "tag {tag:#04x}"
        );
    }
    // Node kind and child tag of a move (`c0` is `New Doc`).
    let c0 = op("c0");
    let at = envelope_len(&c0);
    let b = body("c0");
    assert_eq!(b[at..at + 3], [0x03, 0x00, 0x02]);
    for kind in [0x00, 0x03, 0xff] {
        let mut m = b.clone();
        m[at + 2] = kind;
        assert_eq!(
            decode_body(&m),
            malformed(Malformed::NodeKind),
            "kind {kind:#04x}"
        );
    }
    let mut m = b.clone();
    m[at + 1] = 0x02;
    assert_eq!(decode_body(&m), malformed(Malformed::Child));
    // Actor kind of a grant's author entry.
    let g1 = op("g1");
    let layout = grant_layout(&g1);
    for kind in [0x00, 0x06, 0xff] {
        let mut b = body("g1");
        b[layout.first_actor_kind] = kind;
        assert_eq!(
            decode_body(&b),
            malformed(Malformed::ActorKind),
            "kind {kind:#04x}"
        );
    }
    // Proposal scope tag.
    let mut b = body("g1");
    assert_eq!(b[layout.proposals], 0x01);
    b[layout.proposals] = 0x03;
    assert_eq!(decode_body(&b), malformed(Malformed::Proposals));
    // Revocation reason.
    for reason in [0x00, 0x03, 0xff] {
        let mut b = body("r1");
        *b.last_mut().unwrap() = reason;
        assert_eq!(
            decode_body(&b),
            malformed(Malformed::Reason),
            "{reason:#04x}"
        );
    }
}

/// `0x13` (D33) and `0x20`–`0x22` (D31) are reserved: `ReservedKind`,
/// whatever follows, and before any combination check (`rcpt` is a
/// repository op with a grant, which would also be a combination error).
#[test]
fn reserved_kinds() {
    let t0 = op("t0");
    for tag in [0x13, 0x20, 0x21, 0x22] {
        for rest in [&[][..], &[0u8; 40][..]] {
            let b = with_raw_payload(&t0, &concat(&[&[tag], rest]));
            assert_eq!(decode_body(&b), Err(Error::ReservedKind(tag)));
        }
    }
    assert_eq!(decode_body(&body("rcpt")), Err(Error::ReservedKind(0x13)));
}

#[test]
fn invalid_utf8() {
    let t0 = op("t0");
    let bad: [&[u8]; 9] = [
        &[0xc0, 0x80],             // overlong U+0000
        &[0xc1, 0xbf],             // overlong U+007F
        &[0xe0, 0x80, 0xaf],       // overlong '/'
        &[0xf0, 0x80, 0x80, 0x80], // overlong four-byte form
        &[0xed, 0xa0, 0x80],       // a surrogate
        &[0xf4, 0x90, 0x80, 0x80], // over U+10FFFF
        &[0xff],
        &[0x80],
        &[b'a', 0xc3], // a truncated sequence
    ];
    for bytes in bad {
        let len = (bytes.len() as u32).to_be_bytes();
        let b = with_raw_payload(&t0, &concat(&[&[0x01, 0, 0, 0, 0], &len, bytes]));
        assert_eq!(decode_body(&b), malformed(Malformed::Text), "{bytes:02x?}");
    }
    // The same check guards names and labels.
    let c0 = op("c0");
    let Payload::Move(m) = &c0.payload else {
        unreachable!()
    };
    let mut b = with_raw_payload(&c0, &[]);
    b.extend([0x03, 0x00, 0x02]);
    b.extend(m.new_parent.0);
    b.extend([0, 0, 0, 2, 0xc0, 0x80]);
    assert_eq!(decode_body(&b), malformed(Malformed::Name));
}

#[test]
fn empty_operations() {
    let t0 = set_payload(
        op("t0"),
        Payload::Insert {
            pos: 0,
            text: String::new(),
        },
    );
    assert_eq!(decode(&t0), Err(Error::EmptyOperation));
    let e1 = set_payload(op("e1"), Payload::Delete { pos: 1, len: 0 });
    assert_eq!(decode(&e1), Err(Error::EmptyOperation));
}

#[test]
fn revert_targets() {
    let (u_a, u_p) = (world().id("uA"), world().id("uP"));
    assert!(u_a < u_p);
    let v1 = op("v1");
    let with = |targets: Vec<OpId>| set_payload(v1.clone(), Payload::Revert { targets });
    assert_eq!(decode(&with(vec![])), Err(Error::InvalidRevert));
    assert_eq!(decode(&with(vec![u_p, u_a])), Err(Error::InvalidRevert));
    let repeated = with(vec![u_p, u_p]);
    let b = encode(&repeated);
    // The spec's spelling of the vector: `0x05 ‖ u32be(2) ‖ id(uP) ‖ id(uP)`.
    let tail = concat(&[&[0x05, 0, 0, 0, 2], &u_p.0, &u_p.0]);
    assert!(b.ends_with(&tail));
    assert_eq!(decode_body(&b), Err(Error::InvalidRevert));
    // A count that does not fit is a decode error, not `InvalidRevert`.
    let at = envelope_len(&v1);
    let mut b = body("v1");
    b[at + 1..at + 5].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(decode_body(&b), malformed(Malformed::Targets));
    assert!(decode(&with(vec![u_a, u_p])).is_ok());
}

#[test]
fn capability_bitsets() {
    let with_caps = |caps: u16| {
        let mut g = op("g1");
        grant_mut(&mut g).caps = Caps(caps);
        g
    };
    for unknown in [
        0x0020,
        0x0040,
        0x0100,
        0x8000,
        0xffff,
        Caps::ALL_V1 | 0x0020,
    ] {
        assert_eq!(
            decode(&with_caps(unknown)),
            malformed(Malformed::Caps),
            "{unknown:#06x}"
        );
    }
    assert_eq!(
        decode(&with_caps(Caps::TEXT | Caps::UNDO_ANY)),
        malformed(Malformed::Caps)
    );
    assert_eq!(decode(&with_caps(0)), malformed(Malformed::Caps));
    for ok in [Caps::TEXT, Caps::ALL_V1, Caps::UNDO_OWN | Caps::UNDO_ANY] {
        assert!(decode(&with_caps(ok)).is_ok(), "{ok:#06x}");
    }
}

#[test]
fn wrong_combinations() {
    let combination = malformed(Malformed::Combination);
    let doc = Target::Doc(NodeId(world().id("c0").0));
    let cases: Vec<(&str, Op)> = vec![
        ("a Move on Doc", {
            let mut m = op("c0");
            m.target = doc;
            m
        }),
        ("a Grant with grant = Some", {
            let mut g = op("g1");
            g.grant = Some(world().id("g2"));
            g
        }),
        ("a text op with grant = None", {
            let mut t = op("t0");
            t.grant = None;
            t
        }),
        ("a text op by ROOT", {
            let mut t = op("t0");
            t.author = ActorId::ROOT;
            t
        }),
        ("a Grant on a proposal branch", {
            let mut g = op("g1");
            g.branch = BranchId([0x42; 16]);
            g
        }),
        ("a Grant by a non-root author", {
            let mut g = op("g1");
            g.author = actor("P");
            g
        }),
        ("a Revocation with a grant", {
            let mut r = op("r1");
            r.grant = Some(world().id("g1"));
            r
        }),
        ("an Insert on the tree", {
            let mut t = op("t0");
            t.target = Target::Tree;
            t
        }),
        ("an Anchor on the tree", {
            let mut a = op("AN3");
            a.target = Target::Tree;
            a
        }),
        ("an Undo on the repository", {
            let mut u = op("uP");
            u.target = Target::Repository;
            u
        }),
        ("a Revocation on a document", {
            let mut r = op("r1");
            r.target = doc;
            r
        }),
    ];
    for (what, op) in cases {
        assert_eq!(decode(&op), combination, "{what}");
    }
    // `Undo` and `Revert` take `Doc` or `Tree`.
    let mut u = op("uP");
    u.target = Target::Tree;
    u.parents = Frontier::root();
    assert!(decode(&u).is_ok());
}

#[test]
fn tree_names() {
    let with_name = |name: &str| {
        let mut m = op("c0");
        let Payload::Move(mv) = &mut m.payload else {
            unreachable!()
        };
        mv.name = name.to_owned();
        m
    };
    for bad in ["", ".", "..", "a/b", "/", "a\0", "\0"] {
        assert_eq!(decode(&with_name(bad)), Err(Error::InvalidName), "{bad:?}");
    }
    let long = "a".repeat(MAX_NAME_LEN + 1);
    assert_eq!(decode(&with_name(&long)), malformed(Malformed::Name));
    let max = "a".repeat(MAX_NAME_LEN);
    for ok in ["...", ".a", "a.", "é", "a b", "a\\b", max.as_str()] {
        assert!(decode(&with_name(ok)).is_ok(), "{ok:?}");
    }
    // 255 bytes of a multi-byte character fit; 256 do not.
    assert!(decode(&with_name(&"é".repeat(127))).is_ok());
    assert_eq!(
        decode(&with_name(&"é".repeat(128))),
        malformed(Malformed::Name)
    );
}

#[test]
fn anchor_and_label_bounds() {
    let with_anchor = |name: &str, message: &str| {
        let mut a = op("AN3");
        let Payload::Anchor(an) = &mut a.payload else {
            unreachable!()
        };
        an.name = name.to_owned();
        an.message = message.to_owned();
        a
    };
    assert_eq!(
        decode(&with_anchor("", "")),
        malformed(Malformed::AnchorName)
    );
    assert_eq!(
        decode(&with_anchor(&"n".repeat(256), "")),
        malformed(Malformed::Name)
    );
    assert!(decode(&with_anchor(&"n".repeat(255), "")).is_ok());
    let max = "m".repeat(MAX_ANCHOR_MESSAGE_LEN);
    assert!(decode(&with_anchor("n", &max)).is_ok());
    assert_eq!(
        decode(&with_anchor("n", &(max + "m"))),
        malformed(Malformed::Message)
    );

    let mut g = op("g1");
    grant_mut(&mut g).label = "l".repeat(MAX_LABEL_LEN);
    assert!(decode(&g).is_ok());
    grant_mut(&mut g).label.push('l');
    assert_eq!(decode(&g), malformed(Malformed::Label));
    let mut g = op("g1");
    grant_mut(&mut g).authors[0].label = "l".repeat(MAX_LABEL_LEN + 1);
    assert_eq!(decode(&g), malformed(Malformed::Label));
}

/// A count or length larger than the remaining bytes is rejected before
/// anything is allocated: `u32::MAX` IDs or bytes would be 128 GiB or 4 GiB.
#[test]
fn lengths_checked_before_allocation() {
    let t0 = op("t0");
    let max = u32::MAX.to_be_bytes();
    // `parents` (t0 has none, then one `auth_deps` entry).
    let at = envelope_len(&t0) - 4 - 32 - 4;
    let mut b = body("t0");
    assert_eq!(b[at..at + 4], [0, 0, 0, 0]);
    b[at..at + 4].copy_from_slice(&max);
    assert_eq!(decode_body(&b), malformed(Malformed::Parents));
    // A count that fits the bytes as 32-byte IDs but not with the rest.
    let mut b = body("t0");
    b[at..at + 4].copy_from_slice(&2u32.to_be_bytes());
    assert!(decode_body(&b).is_err());
    // `text`'s length.
    let b = with_raw_payload(&t0, &concat(&[&[0x01, 0, 0, 0, 0], &max, b"ab"]));
    assert_eq!(decode_body(&b), malformed(Malformed::Text));
    // A grant's `authors`: `u32::MAX`, and 2 entries where the remaining
    // bytes hold fewer than 2 × 37.
    let g1 = op("g1");
    let layout = grant_layout(&g1);
    let mut b = body("g1");
    b[layout.authors_count..layout.authors_count + 4].copy_from_slice(&max);
    assert_eq!(decode_body(&b), malformed(Malformed::Authors));
    let mut b = body("g1");
    b.truncate(layout.authors_count);
    b.extend(2u32.to_be_bytes());
    b.extend([0x50; 70]);
    assert_eq!(decode_body(&b), malformed(Malformed::Authors));
}

/// Keys at decode (§A.5 check 1): a non-canonical key that dalek's
/// `from_bytes` accepts, and every small-order point, in `signer` and in
/// `grantee`.
#[test]
fn signer_and_grantee_keys() {
    // y = p + 3: decodes to the point with y = 3, which is not of small
    // order, but its canonical encoding is `03 00 … 00`.
    let mut noncanonical = [0xff; 32];
    noncanonical[0] = 0xf0;
    noncanonical[31] = 0x7f;
    let vk = ed25519_dalek::VerifyingKey::from_bytes(&noncanonical).expect("dalek decodes it");
    assert!(!vk.is_weak());
    assert_ne!(vk.to_edwards().compress().to_bytes(), noncanonical);
    assert_eq!(vk.to_bytes(), noncanonical, "to_bytes returns the input");

    let mut keys = vec![SignerKey(noncanonical)];
    for small in SMALL_ORDER {
        let k: [u8; 32] = support::unhex_array(small);
        let vk = ed25519_dalek::VerifyingKey::from_bytes(&k).unwrap();
        assert!(vk.is_weak(), "{small}");
        keys.push(SignerKey(k));
    }
    for k in keys {
        assert!(!key_is_valid(&k));
        let mut t = op("t0");
        t.signer = k;
        assert_eq!(decode(&t), malformed(Malformed::Signer));
        let mut g = op("g1");
        grant_mut(&mut g).grantee = k;
        assert_eq!(decode(&g), malformed(Malformed::Grantee));
    }
    assert!(key_is_valid(&key("D1")));
}

/// `ReservedNode` on an `Existing` child. The `New` case, whose resolved
/// child is the op's own `OpId`, is the unit test in `src/check.rs`, which
/// injects the `OpId`.
#[test]
fn reserved_nodes() {
    for node in [NodeId::ROOT, NodeId::TRASH] {
        let mut m = op("m2");
        let Payload::Move(mv) = &mut m.payload else {
            unreachable!()
        };
        mv.child = NodeRef::Existing(node);
        assert_eq!(decode(&m), Err(Error::ReservedNode));
    }
    // Reserved nodes are fine as the new parent.
    let mut m = op("m2");
    let Payload::Move(mv) = &mut m.payload else {
        unreachable!()
    };
    mv.new_parent = NodeId::TRASH;
    assert!(decode(&m).is_ok());
}

// ---------------------------------------------------------------- stage 4

#[test]
fn root_as_grantee_and_wrong_repository() {
    let (r1, root) = (repo("R1"), key("R"));
    // `R1`'s own grant naming its root key passes stage 3 and fails stage 4.
    let g_root = decode_body(&body("gRoot")).unwrap();
    assert_eq!(
        check_binding(&g_root.op, &r1, &root),
        Err(Malformed::Grantee.into())
    );
    // The same grant from `R2`, received by `R1`: the repository first.
    let mut from_r2 = op("gRoot");
    from_r2.repo = repo("R2");
    let d = decode(&from_r2).unwrap();
    assert_eq!(
        check_binding(&d.op, &r1, &root),
        Err(Error::WrongRepository)
    );
    // `x8`, a text op from `R2`.
    let x8 = decode_body(&body("x8")).unwrap();
    assert_eq!(
        check_binding(&x8.op, &r1, &root),
        Err(Error::WrongRepository)
    );
    // A grant naming another key passes.
    let g1 = decode_body(&body("g1")).unwrap();
    assert_eq!(check_binding(&g1.op, &r1, &root), Ok(()));
}

/// Bodies rejected at stages 2–4 (rules 0, a small-order `signer`, a wrong
/// `repo`) give the same error on every send: the answer is a function of
/// the bytes. Recording nothing and parking dependents are L3's.
#[test]
fn static_rejections_are_repeatable() {
    let mut small = op("t0");
    small.signer = SignerKey(support::unhex_array(SMALL_ORDER[0]));
    let small = encode(&small);
    let judge = |b: &[u8]| -> Result<(), Error> {
        rules_version(b, &[RULES_V1])?;
        let d = decode_body(b)?;
        check_binding(&d.op, &repo("R1"), &key("R"))
    };
    for (b, want) in [
        (body("zero"), Error::Malformed(Malformed::Rules)),
        (small, Error::Malformed(Malformed::Signer)),
        (body("x8"), Error::WrongRepository),
    ] {
        assert_eq!(judge(&b), Err(want));
        assert_eq!(judge(&b), Err(want), "resend");
    }
}

// ------------------------------------------------------ stage-3 double errors

fn grant_with(authors: &[&str], main: bool, proposals: ProposalScope, caps: u16) -> Op {
    let mut g = op("g1");
    let grant = grant_mut(&mut g);
    grant.authors = authors
        .iter()
        .map(|a| AuthorEntry {
            actor: actor(a),
            kind: ActorKind::Person,
            label: (*a).to_owned(),
        })
        .collect();
    grant.main = main;
    grant.proposals = proposals;
    grant.caps = Caps(caps);
    g
}

#[test]
fn grant_double_errors_by_field_order() {
    let any_without_own = Caps::TEXT | Caps::UNDO_ANY;
    assert_eq!(
        decode(&grant_with(
            &["ROOT", "P"],
            true,
            ProposalScope::None,
            any_without_own
        )),
        malformed(Malformed::Authors),
        "ROOT author and UNDO_ANY without UNDO_OWN"
    );
    // An unknown caps bit is a decode error (step 2), so it comes before
    // the `ROOT` author predicate (step 5), though `authors` precedes
    // `caps` in field order.
    assert_eq!(
        decode(&grant_with(
            &["ROOT", "P"],
            true,
            ProposalScope::None,
            0x0020
        )),
        malformed(Malformed::Caps),
        "ROOT author and an unknown caps bit"
    );
    assert_eq!(
        decode(&grant_with(&[], false, ProposalScope::None, Caps::TEXT)),
        malformed(Malformed::Authors),
        "no authors, no scope"
    );
    assert_eq!(
        decode(&grant_with(&["P"], false, ProposalScope::None, Caps::TEXT)),
        malformed(Malformed::Scope),
        "one author, no scope"
    );
    assert_eq!(
        decode(&grant_with(
            &["P"],
            false,
            ProposalScope::List(vec![BranchId::MAIN]),
            Caps::TEXT
        )),
        malformed(Malformed::Scope),
        "a proposal list [MAIN]"
    );
    assert_eq!(
        decode(&grant_with(
            &["P"],
            false,
            ProposalScope::List(vec![]),
            Caps::TEXT
        )),
        malformed(Malformed::Scope),
        "an empty proposal list"
    );
    assert_eq!(
        decode(&grant_with(&["P"], true, ProposalScope::None, 0)),
        malformed(Malformed::Caps),
        "caps 0 with a valid scope"
    );
    // Authors out of `actor` order are a decode error, before the scope.
    assert_eq!(
        decode(&grant_with(&["P", "E"], false, ProposalScope::None, 0)),
        malformed(Malformed::Authors),
        "authors out of order"
    );
    assert_eq!(
        decode(&grant_with(
            &["P", "P"],
            true,
            ProposalScope::None,
            Caps::TEXT
        )),
        malformed(Malformed::Authors),
        "a repeated author"
    );
    // Proposal lists out of order are a decode error too.
    let (b, c) = (BranchId([0x42; 16]), BranchId([0x43; 16]));
    assert_eq!(
        decode(&grant_with(
            &["P"],
            false,
            ProposalScope::List(vec![c, b]),
            Caps::TEXT
        )),
        malformed(Malformed::Proposals)
    );
    assert!(
        decode(&grant_with(
            &["P"],
            false,
            ProposalScope::List(vec![b, c]),
            Caps::TEXT
        ))
        .is_ok()
    );
}

#[test]
fn other_stage3_double_errors() {
    // An empty `Revert` with valid fields.
    assert_eq!(
        decode(&set_payload(op("v1"), Payload::Revert { targets: vec![] })),
        Err(Error::InvalidRevert)
    );
    // `Undo` of the root actor's intent.
    let mut u = op("uP");
    let Payload::Undo { target } = &mut u.payload else {
        unreachable!()
    };
    *target = IntentKey {
        author: ActorId::ROOT,
        intent: target.intent,
    };
    assert_eq!(decode(&u), malformed(Malformed::UndoTarget));
    assert_eq!(
        decode_body(&body("uRoot")),
        malformed(Malformed::UndoTarget)
    );
    // `Move{Existing(ROOT)}` with the name "" is `InvalidName` first.
    let mut m = op("m2");
    let Payload::Move(mv) = &mut m.payload else {
        unreachable!()
    };
    mv.child = NodeRef::Existing(NodeId::ROOT);
    mv.name = String::new();
    assert_eq!(decode(&m), Err(Error::InvalidName));
    // The stage-3 order across steps: a bad key is reported before a
    // reserved payload tag after it; trailing bytes before a combination
    // error; a combination error before `deps`; `deps` before a predicate.
    let mut t = op("t0");
    t.signer = SignerKey([0; 32]);
    assert_eq!(
        decode_body(&with_raw_payload(&t, &[0x13])),
        malformed(Malformed::Signer)
    );
    let mut t = op("t0");
    t.grant = None;
    let mut b = encode(&t);
    b.push(0);
    assert_eq!(decode_body(&b), malformed(Malformed::Trailing));
    let mut t = op("tX");
    t.grant = None;
    t.auth_deps = t.parents.clone();
    assert_eq!(decode(&t), malformed(Malformed::Combination));
    let mut t = set_payload(
        op("tX"),
        Payload::Insert {
            pos: 0,
            text: String::new(),
        },
    );
    t.auth_deps = t.parents.clone();
    assert_eq!(decode(&t), malformed(Malformed::Deps));
}

/// An empty insert with a missing parent: `EmptyOperation` through the
/// ledger, where stage 3 needs no past, and `MissingParent` through the
/// kernel's own entry, which checks parents first.
#[test]
fn empty_insert_with_missing_parent() {
    let missing = OpId([0x77; 32]);
    let mut t = set_payload(
        op("t0"),
        Payload::Insert {
            pos: 0,
            text: String::new(),
        },
    );
    t.parents = Frontier::from([missing]);
    let b = encode(&t);
    assert_eq!(decode_body(&b), Err(Error::EmptyOperation));

    let event = TextEvent {
        id: deve_ledger::op_id(&b),
        author: t.author,
        intent: t.intent,
        text_parents: t.parents.clone(),
        auth_deps: t.auth_deps.clone(),
        op: TextOp::Insert {
            pos: 0,
            text: String::new(),
        },
    };
    let err = EgWalkerText::new().apply(&event).unwrap_err();
    assert!(
        matches!(err, ReplayError::MissingParent { parent, .. } if parent == missing),
        "{err:?}"
    );
}

// ---------------------------------------------------------------- positive

/// Composed and decomposed `é` are two different ops: no normalization.
#[test]
fn no_unicode_normalization() {
    let with_text = |text: &str| {
        set_payload(
            op("t0"),
            Payload::Insert {
                pos: 0,
                text: text.to_owned(),
            },
        )
    };
    let composed = with_text("\u{e9}");
    let decomposed = with_text("e\u{301}");
    let (a, b) = (encode(&composed), encode(&decomposed));
    assert_ne!(a, b);
    let (da, db) = (decode_body(&a).unwrap(), decode_body(&b).unwrap());
    assert_ne!(da.id, db.id);
    assert_eq!(da.op, composed);
    assert_eq!(db.op, decomposed);
    for (body, op) in [(&a, &composed), (&b, &decomposed)] {
        let signature = sign_op(&seed("D1"), body);
        verify_op(body, &op.signer, &signature).unwrap();
    }
}

/// `parents` need not be an antichain: `tX` is a child of `t0`, and an op
/// naming both is accepted.
#[test]
fn non_antichain_parents() {
    let mut t = op("tX");
    t.parents = Frontier::from([world().id("t0"), world().id("tX")]);
    let d = decode(&t).unwrap();
    assert_eq!(d.op.parents.len(), 2);
}
