//! L0's independent vectors (`docs/research/2026-11-24-b5-vectors/
//! vectors.json`), reproduced byte for byte: the encoder builds each op from
//! its frozen fixture row (`tests/common/fixtures.rs`) and must give the
//! same body, `OpId` and signature as the independent Python encoder. Also
//! the domain tags, keys, `RepoId`s, intent numbering, G-1's request, digest
//! and signature, and the 1 MiB `t0` variant of the size boundary.

mod common;
mod support;

use deve_ledger::{
    Error, MAX_BODY_LEN, Malformed, TAG_ENROL_DIGEST, TAG_ENROL_SIG, TAG_OP_ID, TAG_OP_SIG,
    TAG_REPO, decode_body, decode_frame, decode_request, encode, encode_frame, encode_request,
    op_id, request_digest, sign_op, sign_request, verify_op, verify_request,
};
use deve_model::{Payload, SignerKey};
use support::{World, g1_request, hex, intent, key, repo, row, seed, unhex, vectors};

#[test]
fn tags_match() {
    let v = vectors();
    let tag = |name: &str| v["tags"][name].as_str().unwrap().replace("\\0", "\0");
    assert_eq!(tag("op_id").as_bytes(), TAG_OP_ID);
    assert_eq!(tag("op_sig").as_bytes(), TAG_OP_SIG);
    assert_eq!(tag("enrol_sig").as_bytes(), TAG_ENROL_SIG);
    assert_eq!(tag("enrol_digest").as_bytes(), TAG_ENROL_DIGEST);
    assert_eq!(tag("repo").as_bytes(), TAG_REPO);
}

#[test]
fn keys_and_repos_match() {
    let v = vectors();
    let keys = v["keys"].as_object().unwrap();
    assert_eq!(keys.len(), 6);
    for (name, want) in keys {
        assert_eq!(hex(&key(name).0), want.as_str().unwrap(), "key {name}");
    }
    let repos = v["repos"].as_object().unwrap();
    assert_eq!(repos.len(), 2);
    for (name, want) in repos {
        assert_eq!(hex(&repo(name).0), want.as_str().unwrap(), "repo {name}");
    }
}

#[test]
fn intent_numbering_matches() {
    let v = vectors();
    let intents = v["intents"].as_object().unwrap();
    assert!(!intents.is_empty());
    for (name, n) in intents {
        assert_eq!(
            intent(name),
            deve_model::IntentId::from_u64(n.as_u64().unwrap()),
            "intent {name}"
        );
    }
}

/// Every op of the vector file: body, length, `OpId` and signature, byte for
/// byte; and each body decodes to the fixture's op and verifies.
#[test]
fn ops_match_byte_for_byte() {
    let v = vectors();
    let world = World::build();
    let ops = v["ops"].as_object().unwrap();
    assert_eq!(ops.len(), 18);
    for (name, want) in ops {
        let got = world.get(name);
        let f = row(name);
        assert_eq!(want["signer"].as_str().unwrap(), f.signer, "{name} signer");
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
        assert_eq!(decoded.op, got.op, "{name} decodes to its fixture");
        assert_eq!(decoded.id, got.id);
        assert_eq!(encode(&decoded.op), got.body);
        verify_op(&got.body, &got.op.signer, &got.signature).unwrap();

        let frame = encode_frame(&got.body, &got.signature);
        let (framed, signature) = decode_frame(&frame).unwrap();
        assert_eq!(framed, decoded);
        assert_eq!(signature, &got.signature);
    }
}

/// G-1: the request bytes, length, digest and signature; the digest
/// recomputes from the bytes; the signature verifies under `TAG_ENROL_SIG`
/// and fails under `TAG_OP_SIG`; `g4` carries the digest.
#[test]
fn g1_request_matches() {
    let v = vectors();
    let want = &v["g1_request"];
    let request = encode_request(&g1_request());
    assert_eq!(hex(&request), want["request"].as_str().unwrap());
    assert_eq!(request.len(), 141);
    assert_eq!(request.len() as u64, want["request_len"].as_u64().unwrap());

    let digest = request_digest(&request);
    assert_eq!(hex(&digest), want["digest"].as_str().unwrap());
    assert!(hex(&digest).starts_with("8d736e5c"));

    let signature = sign_request(&seed("D2"), &request);
    assert_eq!(hex(&signature), want["signature"].as_str().unwrap());
    verify_request(&request, &key("D2"), &signature).unwrap();
    assert_eq!(
        verify_op(&request, &key("D2"), &signature),
        Err(Error::BadSignature),
        "the request signature must not verify as an op signature"
    );

    assert_eq!(decode_request(&request), Ok(g1_request()));

    let world = World::build();
    let Payload::Grant(g4) = &world.get("g4").op.payload else {
        panic!("g4 is a grant");
    };
    assert_eq!(g4.enrolment, Some(digest));
    assert_eq!(g4.grantee, g1_request().device_key);
    assert!(hex(&world.id("g4").0).starts_with("aa826e2d"));
}

/// The `t0` variant with 1,048,331 ASCII `a`: a body of exactly 1 MiB. It
/// decodes, its `OpId` matches the vector, and it signs and verifies. The
/// same op with one more byte of text is `Malformed{size}`, as is the 1 MiB
/// body with one byte appended (size is checked before trailing bytes).
#[test]
fn one_mib_t0_is_the_size_boundary() {
    let v = vectors();
    let world = World::build();
    let mut op = world.get("t0").op.clone();
    let Payload::Insert { text, .. } = &mut op.payload else {
        panic!("t0 is an insert");
    };
    *text = "a".repeat(1_048_331);
    let body = encode(&op);
    assert_eq!(body.len(), MAX_BODY_LEN);
    assert_eq!(
        body.len() as u64,
        v["t0_1mib"]["body_len"].as_u64().unwrap()
    );
    assert_eq!(
        hex(&op_id(&body).0),
        v["t0_1mib"]["op_id"].as_str().unwrap()
    );
    let decoded = decode_body(&body).unwrap();
    assert_eq!(decoded.op, op);
    let signature = sign_op(&seed("D1"), &body);
    verify_op(&body, &op.signer, &signature).unwrap();
    let frame = encode_frame(&body, &signature);
    assert_eq!(decode_frame(&frame).unwrap().0, decoded);

    let mut longer = body.clone();
    longer.push(0);
    assert_eq!(decode_body(&longer), Err(Malformed::Size.into()));

    let Payload::Insert { text, .. } = &mut op.payload else {
        unreachable!()
    };
    text.push('a');
    let over = encode(&op);
    assert_eq!(over.len(), MAX_BODY_LEN + 1);
    assert_eq!(decode_body(&over), Err(Malformed::Size.into()));
    let frame = encode_frame(&over, &sign_op(&seed("D1"), &over));
    assert_eq!(
        decode_frame(&frame).map(|_| ()),
        Err(Malformed::Size.into())
    );
}

/// The vector file's G-1 bytes decode, and the signer of every vector op is
/// a key the decoder accepts.
#[test]
fn vector_bytes_decode_directly() {
    let v = vectors();
    for (name, want) in v["ops"].as_object().unwrap() {
        let body = unhex(want["body"].as_str().unwrap());
        let decoded = decode_body(&body).unwrap_or_else(|e| panic!("{name}: {e}"));
        let signature: [u8; 64] = unhex(want["signature"].as_str().unwrap())
            .try_into()
            .unwrap();
        let signer: SignerKey = decoded.op.signer;
        verify_op(&body, &signer, &signature).unwrap();
    }
    let request = unhex(v["g1_request"]["request"].as_str().unwrap());
    assert_eq!(encode_request(&decode_request(&request).unwrap()), request);
}
