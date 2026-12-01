//! A rewritten `repo` field (`docs/work/1b-b5.md` §F, spike 5's cases: "A
//! rewritten `repo` field makes a different body, which fails stage 6").
//!
//! A valid signed op of `R1` has its `repo` bytes (body offset 2..34, §A.3
//! field 2) replaced by `R2`'s `RepoId`, keeping the signature. By §A.7:
//!
//! - on a ledger pinned to `R1`, stage 4 answers first: `rejected:
//!   WrongRepository`, not recorded, before the signature is read;
//! - on a ledger pinned to `R2`, stage 4 passes, the `OpId` is unknown
//!   (stage 5), and stage 6 fails: `copy-refused:BadSignature`;
//! - the untouched original on `R2`'s ledger is `rejected:WrongRepository`.
//!
//! The same rewritten body re-signed by its signer passes stage 6 on `R2`'s
//! ledger, so the refusal comes from the signature alone.

mod common;
mod harness;
mod support;

use deve_ledger::{Descriptor, Ledger, encode, encode_frame, op_id, sign_op};
use harness::{frame, ledger};
use support::{Signed, World, key, repo, row, seed};

/// A ledger pinned to `R2`: descriptor `(R, 16 × 0x01)` (§F, "Setup").
fn ledger_r2() -> Ledger {
    let d = Descriptor {
        root_key: key("R"),
        nonce: [0x01; 16],
    };
    Ledger::new(repo("R2"), &d, &[1]).expect("R2's descriptor hashes to R2")
}

/// `s`'s body with bytes 2..34 replaced by `R2`'s `RepoId`.
fn rewritten_body(s: &Signed) -> Vec<u8> {
    assert_eq!(&s.body[2..34], &repo("R1").0, "repo is envelope field 2");
    let mut body = s.body.clone();
    body[2..34].copy_from_slice(&repo("R2").0);
    body
}

/// For `g1` (a root-signed grant, which stage 4 also inspects) and `t0` (a
/// text op): the responses of §A.7 on each ledger, and nothing stored by any
/// refusal.
#[test]
fn rewritten_repo_fails_stage_4_then_stage_6() {
    let world = World::build();
    for (name, prefix) in [("g1", &[][..]), ("t0", &["g1", "c0"][..])] {
        let original = world.get(name);
        let body = rewritten_body(original);

        // The rewrite is exactly the op with `repo = R2`, and a different
        // body, so a different `OpId`.
        let mut op = original.op.clone();
        op.repo = repo("R2");
        assert_eq!(body, encode(&op), "{name}");
        assert_ne!(op_id(&body), original.id, "{name}");
        let rewritten = encode_frame(&body, &original.signature);

        // R1: the original is admitted; the rewrite is stage 4, unrecorded.
        let mut r1 = ledger(&[1]);
        for p in prefix {
            assert_eq!(r1.deliver(&frame(world.get(p))).to_string(), "new:admitted");
        }
        assert_eq!(r1.deliver(&frame(original)).to_string(), "new:admitted");
        let before = r1.snapshot();
        for _ in 0..2 {
            assert_eq!(
                r1.deliver(&rewritten).to_string(),
                "rejected:WrongRepository",
                "{name} on R1"
            );
        }
        assert_eq!(r1.snapshot(), before, "{name}: nothing recorded on R1");
        assert_eq!(r1.state(&op_id(&body)), None);

        // R2: the rewrite reaches stage 6 and is copy-refused; the original
        // is stage 4. Neither is stored.
        let mut r2 = ledger_r2();
        let empty = r2.snapshot();
        for _ in 0..2 {
            assert_eq!(
                r2.deliver(&rewritten).to_string(),
                "copy-refused:BadSignature",
                "{name} on R2"
            );
            assert_eq!(
                r2.deliver(&frame(original)).to_string(),
                "rejected:WrongRepository",
                "{name}'s original on R2"
            );
        }
        assert_eq!(r2.snapshot(), empty, "{name}: nothing stored on R2");

        // Control: the same rewritten body, re-signed, passes stage 6 on R2
        // and is stored (admitted for the grant, parked for `t0`, whose
        // dependencies R2 does not hold).
        let resigned = encode_frame(&body, &sign_op(&seed(row(name).signer), &body));
        let want = if prefix.is_empty() {
            "new:admitted"
        } else {
            "new:parked"
        };
        assert_eq!(r2.deliver(&resigned).to_string(), want, "{name} re-signed");
        // And R1 still refuses it at stage 4, signature or not.
        assert_eq!(
            r1.deliver(&resigned).to_string(),
            "rejected:WrongRepository"
        );
    }
}
