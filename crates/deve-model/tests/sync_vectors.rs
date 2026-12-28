//! Independent post-Open spellings and malformed wire controls.
use deve_model::{json::Encode, wire::sync::*};
const VECTORS: &str = include_str!("../../../experiments/sync-model/wire.jsonl");

#[test]
fn peer_vectors() {
    assert_eq!(VECTORS.lines().count(), 25);
    for text in VECTORS.lines() {
        let push = Push::parse(text).unwrap();
        assert!(deve_model::json::incoming(text).is_err());
        assert_eq!(push.to_json(), text);
        assert_eq!(push.encoded_len(), text.len());
        for bad in [
            text.replacen('{', "{ ", 1),
            text.replacen("method", r"m\u0065thod", 1),
            text.replacen("binding", r#"binding":"00","binding"#, 1),
            text.replacen("binding", r#"extra":0,"binding"#, 1),
            text.replacen("jsonrpc", r#"jsonrpc":"2.0","jsonrpc"#, 1),
            text.replacen("2.0", "2.1", 1),
        ] {
            assert_eq!(Push::parse(&bad), Err(Abort::Protocol));
        }
    }
}

#[test]
fn computed_vectors() {
    use deve_model::OpId;
    use sha2::{Digest, Sha256};
    let body = |i| match Push::parse(VECTORS.lines().nth(i).unwrap()).unwrap() {
        Push::Data { body, .. } => body,
        _ => unreachable!(),
    };
    let Body::Hello { versions, .. } = body(0) else {
        unreachable!()
    };
    let mut rules = vec![0; 8192];
    rules[0] = 2;
    rules[1] = 2;
    rules[8191] = 128;
    assert_eq!(versions.0, rules);
    let Body::Hint {
        summary: Summary::Bloom(b),
    } = body(9)
    else {
        unreachable!()
    };
    let hash = Sha256::new()
        .chain_update(&b.salt.0)
        .chain_update([3; 32])
        .finalize();
    let mut map = [0u8; 2];
    for word in hash.chunks_exact(4).take(7) {
        let i = u32::from_be_bytes(word.try_into().unwrap()) as usize % 16;
        map[i / 8] |= 1 << (i % 8);
    }
    assert!(map[1] >= 4);
    assert_eq!(b.bitmap.0, map);
    let Body::Cut {
        digests: Some(ds), ..
    } = body(24)
    else {
        unreachable!()
    };
    let mut g = Group::new(3);
    let mut target = [3; 33];
    target[0] = 2;
    g.target(&target, 257);
    for i in 0u16..257 {
        let mut id = [0; 32];
        id[30..].copy_from_slice(&i.to_be_bytes());
        g.heads(&[OpId(id)]);
    }
    assert_eq!(g.finish(), ds[3]);
}

#[test]
fn peer_limits() {
    let vector = |i| VECTORS.lines().nth(i).unwrap();
    let invalid = |text: String| assert_eq!(Push::parse(&text), Err(Abort::Protocol));
    invalid(vector(6).replace("AQ==", "AR=="));
    invalid(vector(6).replace("AQ==", "AA==AA=="));
    invalid(vector(6).replace("AQ==", &"A".repeat(44)));
    invalid(vector(1).replace("\"3\"", "\"03\""));
    invalid(vector(1).replace("\"3\"", "3"));
    invalid(vector(13).replace("18446744073709551615", "18446744073709551616"));
    invalid(vector(4).replace(&"03".repeat(32), &"FF".repeat(32)));
    invalid(vector(4).replace(&"03".repeat(32), &vec!["03".repeat(32); 257].join("\",\"")));
    invalid(vector(0).replacen("AAAA", "", 1));
    invalid(vector(15).replace(
        &format!("{}==", "A".repeat(94)),
        &format!("{}=", "A".repeat(87383)),
    ));
    assert_eq!(Push::parse(&"a".repeat(MESSAGE + 1)), Err(Abort::Limit));
}
