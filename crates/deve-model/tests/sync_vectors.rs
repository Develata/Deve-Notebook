//! Independent post-Open spellings and malformed wire controls.
use deve_model::{json::Encode, wire::sync::*};
const VECTORS: &str = include_str!("../../../experiments/sync-model/wire.jsonl");

#[test]
fn peer_vectors() {
    assert_eq!(VECTORS.lines().count(), 24);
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
fn bloom_uses_all_allocated_bits_like_core() {
    let text = VECTORS.lines().nth(9).unwrap().replace("fwA=", "//8=");
    assert!(Push::parse(&text).is_ok());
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
