//! Every frozen fixture row (`tests/common/fixtures.rs`), encoded and signed
//! by this crate, through the static stages 1–4 and 6 of
//! `docs/work/1b-b5.md` §A.7.
//!
//! The rows whose expected outcome is a stage 2–4 rejection or an
//! unsupported version (`recorded: false`) must fail there with exactly
//! that error. Every other row must pass stages 1–4 and 6, since its
//! outcome is decided at stage 7 or later (L3).

mod common;
mod support;

use common::fixtures::FIXTURES;
use deve_ledger::{
    Error, RULES_V1, check_binding, decode_body, encode, encode_frame, parse_frame, rules_version,
    verify_op,
};
use support::{World, key, repo};

/// Stages 1–4 and 6 of one frame on a replica that supports rules 1, is
/// pinned to `R1`, and whose root key is `R`.
fn static_stages(frame: &[u8]) -> Result<(), Error> {
    let f = parse_frame(frame)?;
    rules_version(f.body, &[RULES_V1])?;
    let decoded = decode_body(f.body)?;
    check_binding(&decoded.op, &repo("R1"), &key("R"))?;
    verify_op(f.body, &decoded.op.signer, f.signature)
}

#[test]
fn every_row_meets_its_static_outcome() {
    let world = World::build();
    let mut rejected = 0;
    for f in FIXTURES {
        let s = world.get(f.id);
        let frame = encode_frame(&s.body, &s.signature);
        let got = static_stages(&frame);
        if f.recorded {
            assert_eq!(got, Ok(()), "{} passes stages 1–4 and 6", f.id);
            continue;
        }
        rejected += 1;
        let want = match f.expected {
            "unsupported" => "UnsupportedRules",
            other => other,
        };
        let err = got.expect_err(f.id);
        assert_eq!(err.to_string(), want, "{}", f.id);
        assert_eq!(
            err.is_copy_refused(),
            f.expected == "unsupported",
            "{}",
            f.id
        );
        // Judged again, a resend gets the same answer.
        assert_eq!(static_stages(&frame), Err(err), "{} resend", f.id);
    }
    assert_eq!(
        rejected, 8,
        "6 unrecorded rejections and 2 unsupported rows"
    );
}

/// Every rules-1 row that decodes gives back its own op and bytes.
#[test]
fn decoded_rows_round_trip() {
    let world = World::build();
    let mut decoded_rows = 0;
    for f in FIXTURES {
        let s = world.get(f.id);
        if let Ok(d) = decode_body(&s.body) {
            assert_eq!(d.op, s.op, "{}", f.id);
            assert_eq!(d.id, s.id, "{}", f.id);
            assert_eq!(encode(&d.op), s.body, "{}", f.id);
            decoded_rows += 1;
        }
    }
    // 75 rows minus `zero`, `n2`, `n5`, `rcpt`, `uRoot`, `emptyRv`.
    assert_eq!(decoded_rows, 69);
}

/// The pinned bytes the spec leaves open (fixture module docs): `rcpt`'s
/// payload is the lone tag `0x13`, and the simulated rules-2 and rules-0
/// rows are the rules-1 encoding under another prefix.
#[test]
fn pinned_open_bytes() {
    let world = World::build();
    let rcpt = world.get("rcpt");
    assert_eq!(rcpt.body.last(), Some(&0x13));
    assert_eq!(rcpt.body.len(), support::envelope_len(&rcpt.op) + 1);
    for (id, prefix) in [("n2", [0, 2]), ("n5", [0, 2]), ("zero", [0, 0])] {
        let s = world.get(id);
        assert_eq!(s.body[..2], prefix, "{id}");
        let mut as_v1 = s.op.clone();
        as_v1.rules = RULES_V1;
        assert_eq!(encode(&as_v1)[2..], s.body[2..], "{id}");
    }
    // The simulated rules-2 rows decode with the rules-1 grammar once a
    // replica supports version 2 (the test seam of `decode_body`).
    let n2 = world.get("n2");
    assert_eq!(rules_version(&n2.body, &[1, 2]), Ok(2));
    let decoded = deve_ledger::decode_body_with_rules1_grammar(&n2.body).unwrap();
    assert_eq!(decoded.op.rules, 2);
    assert_eq!(decoded.op, n2.op);
}
