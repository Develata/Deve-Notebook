//! P4b domains and the independent S1 proof vector.
use deve_ledger::{TAG_OP_SIG, verify_ed25519};
use deve_model::{
    SignerKey,
    session::{TAG_LOCAL_SESSION, proof_message},
};

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn s1_proof_vector_verifies_only_under_one_session_tag() {
    let vectors: serde_json::Value = serde_json::from_str(include_str!(
        "../../../docs/research/2026-12-02-s2-vectors/vectors.json"
    ))
    .unwrap();
    let v = &vectors["sessions"]["S1"];
    let field = |name: &str| hex(v[name].as_str().unwrap());
    let repo = deve_ledger::repo_id(&deve_ledger::public_key(&[1; 32]), &[0; 16]);
    let key = SignerKey(field("key").try_into().unwrap());
    let challenge = field("challenge").try_into().unwrap();
    let sig = field("signature").try_into().unwrap();
    let message = proof_message(repo, &challenge, key);
    assert_eq!(message.as_slice(), field("message"));
    let tagged = [TAG_LOCAL_SESSION, message.as_slice()].concat();
    assert_eq!((message.len(), tagged.len()), (99, 127));
    verify_ed25519(&tagged, &key, &sig).unwrap();
    for bytes in [
        message.to_vec(),
        [TAG_LOCAL_SESSION, &tagged].concat(),
        [TAG_OP_SIG, &message].concat(),
    ] {
        assert!(verify_ed25519(&bytes, &key, &sig).is_err());
    }
    for pos in [3, 35, 67] {
        let mut changed = message;
        changed[pos] ^= 1;
        assert!(verify_ed25519(&[TAG_LOCAL_SESSION, &changed].concat(), &key, &sig).is_err());
    }
}

#[cfg(feature = "store")]
#[test]
fn all_nine_production_tags_are_disjoint() {
    use deve_model::request::TAG_REQUEST_DIGEST;
    // The production delivery constant is private to P2a's commits module.
    // Read its actual byte literal so changing that constant changes this test.
    let source = include_str!("../src/store/commits.rs");
    let literal = source
        .lines()
        .find_map(|line| line.strip_prefix("const TAG: &[u8] = b\""))
        .unwrap();
    let mut delivery = literal.strip_suffix("\\0\";").unwrap().as_bytes().to_vec();
    assert!(!delivery.contains(&b'\\'));
    delivery.push(0);
    let mut tags = deve_ledger::TAGS.to_vec();
    tags.extend([
        TAG_REQUEST_DIGEST,
        TAG_LOCAL_SESSION,
        deve_ledger::store::codec::TAG_RECEIPT,
        &delivery,
    ]);
    for (i, a) in tags.iter().enumerate() {
        assert!(a.ends_with(&[0]) && !a[..a.len() - 1].contains(&0));
        for (j, b) in tags.iter().enumerate() {
            assert!(i == j || !a.starts_with(b));
        }
    }
}
