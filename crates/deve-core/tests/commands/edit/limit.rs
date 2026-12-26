//! One `doc.edit` plans at most 10,000 ops (D137).
use super::observation::{allocations, selected, trace};
use super::*;
use deve_core::{Point::*, with_hook_counts};

const MAX: u64 = 10_000;

/// `n` one-character inserts at one point: `n` ops.
fn inserts(n: usize) -> Vec<(u32, u32, &'static str)> {
    vec![(0, 0, "x"); n]
}

/// On `a` × 5,001: 10,000 ops in 5,000 replacements, and with `over`, one
/// delete more.
fn replacements(over: bool) -> Vec<(u32, u32, &'static str)> {
    let mut splices: Vec<_> = (0..5000).map(|i| (i, 1, "b")).collect();
    if over {
        splices.push((5000, 1, ""));
    }
    splices
}

/// A device that cannot sign: a plan that gets past the limit fails at once.
struct NoKey;
impl DeviceSigner for NoKey {
    fn public_key(&self) -> SignerKey {
        key("K")
    }
    fn sign_op_body(&self, _: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        Err(DeviceSignError::DeviceKeyUnavailable)
    }
}

/// Refused under the limit's own code, before the device is asked for anything.
fn over(e: &mut Engine, n: u8, r: &RequestV1<'_>) -> Receipt {
    e.test_set_signer(Box::new(NoKey));
    let got = failure(e, n, r, Code::TooManyChanges);
    assert_eq!((got.op_count, detail(&got)), (0, Detail::None));
    e.test_set_signer(Box::new(Signer("K")));
    got
}

/// The plan gets as far as the first signature. Nothing is recorded, and
/// committing 10,000 ops is left to the heavy test.
fn reaches_the_signer(e: &mut Engine, n: u8, r: &RequestV1<'_>) {
    e.test_set_signer(Box::new(NoKey));
    assert_eq!(
        run(e, req("K", n), r),
        CommandSettlement::SignerFailed(DeviceSignError::DeviceKeyUnavailable)
    );
    absent(e, req("K", n), r);
    e.test_set_signer(Box::new(Signer("K")));
}

/// Ops are counted, not splices: 5,000 replacements are 10,000 ops, and one
/// delete more is over. A resend after a restart gets the same receipt, also
/// once another edit has made the base stale.
#[test]
fn ten_thousand_ops_pass_and_one_more_is_refused() {
    let (db, mut e, b) = setup(&"a".repeat(5001));
    let splices = replacements(true);
    let r = edit(b, false, &splices);
    let tip = e.test_reader().live_tip(&[]).unwrap();
    let refused = over(&mut e, 1, &r);
    assert_eq!(e.test_reader().live_tip(&[]).unwrap(), tip);
    reaches_the_signer(&mut e, 2, &edit(b, false, &replacements(false)));
    let mut e = db.reopen(e);
    // Before any retry, which could make a lost receipt anew.
    persisted(&e, &refused);
    assert_eq!(over(&mut e, 1, &r), refused);
    success(&mut e, 3, &edit(b, false, &[(0, 1, "c")]), 2);
    let mut e = db.reopen(e);
    assert_eq!(over(&mut e, 1, &r), refused);
}

#[test]
#[ignore = "signs and applies 10,000 ops"]
fn ten_thousand_ops_commit() {
    let (db, mut e, b) = setup(&"a".repeat(5001));
    let splices = replacements(false);
    let r = edit(b, false, &splices);
    let mut done = None;
    let points = trace(|| done = Some(success(&mut e, 1, &r, MAX)));
    assert_eq!(
        selected(&points, &[CommitBegin, CommitEnd]),
        [(CommitBegin, 1), (CommitEnd, 1)]
    );
    let mut e = db.reopen(e);
    persisted(&e, &done.unwrap());
    assert_eq!(read(&mut e).text, format!("{}a", "b".repeat(5000)));
}

#[test]
fn the_chunks_of_an_insert_are_counted() {
    let (_db, mut e, b) = setup("a");
    // One byte of text fits each body.
    e.test_set_chunk_bound(246);
    let text = "x".repeat(10_001);
    let r = edit(b, false, &[(0, 0, &text)]);
    let (_, made) = with_hook_counts(|| over(&mut e, 1, &r));
    assert_eq!(made.op_encodings, MAX);
    reaches_the_signer(&mut e, 2, &edit(b, false, &[(0, 0, &text[1..])]));
}

/// Each request here is also over the limit, and gets the earlier refusal.
/// A missing dependency is a builder's defect, which no request can make.
#[test]
fn an_earlier_refusal_wins_over_the_limit() {
    let (_db, mut e, b) = setup("ab");
    let mut long = inserts(10_001);
    long.push((3, 0, "x"));
    failure(&mut e, 1, &edit(b, false, &long), Code::OutOfRange);
    long.pop();
    let unknown = OpId::from_u64(123);
    failure(&mut e, 2, &edit(unknown, false, &long), Code::UnknownBase);
    // `b` goes concurrently: the replacement of it conflicts, unless merged.
    admit(&mut e, &peer(b, 11, del(1, 1)));
    long.push((1, 1, "y"));
    let r = edit(b, false, &long);
    failure(&mut e, 4, &r, Code::BaseConflictGapBroken);
    over(&mut e, 5, &edit(b, true, &long));
    // Authorization is judged after the conflict and before the limit. The
    // session is from before the revocation, so it still has its author.
    let session = e.open_session(key("K")).unwrap();
    admit(&mut e, &signed(&revoke(id(&fixture("gH"))), "R"));
    for (n, merge, code) in [
        (6, false, Code::BaseConflictGapBroken),
        (7, true, Code::SigningRefusedRevoked),
    ] {
        let got = receipt(run_in(&mut e, &session, [n; 16], &edit(b, merge, &long)));
        assert_eq!(
            got.state,
            ReceiptState::Rejected {
                code: code.name().into(),
                failing: None
            }
        );
    }
}

/// At 1 MiB a body G9 can refuse only the first two ops. The narrow bound here
/// is the test's own: the second op is refused, since the delete of the
/// replacement processed first still fits.
#[test]
fn a_base_too_wide_wins_over_the_limit() {
    let (_db, mut e, b) = setup("ab");
    let mut long = inserts(10_001);
    long.push((0, 1, "y"));
    let r = edit(b, false, &long);
    e.test_set_chunk_bound(245);
    let bad = failure(&mut e, 1, &r, Code::BaseNotRepresentable);
    assert_eq!(
        detail(&bad),
        Detail::BaseNotRepresentable {
            dag: Target::Doc(doc()),
            exact_parent_count: 1,
            required_bytes: 246,
            limit: 245,
        }
    );
    e.test_set_chunk_bound(deve_ledger::MAX_BODY_LEN);
    over(&mut e, 2, &r);
}

/// The refusal encodes 10,000 bodies however long the request is, and keeps
/// none of them: what it holds grows with the splices alone.
#[test]
fn the_refusal_is_bounded() {
    let (_db, mut e, b) = setup("ab");
    // 1,000 bytes of text a body, so that 10,000 kept bodies would be 10 MB.
    // It is measured first: nothing that an earlier refusal reserved hides it.
    let text = "x".repeat(10_001_000);
    let r = edit(b, false, &[(0, 0, &text)]);
    e.test_set_chunk_bound(1_245);
    let before = allocations::start_peak();
    let (_, made) = with_hook_counts(|| over(&mut e, 1, &r));
    let after = allocations::snapshot();
    assert_eq!((made.op_encodings, made.signatures), (MAX, 0));
    let (peak, kept) = (after.peak - before, after.live.saturating_sub(before));
    println!("peak and kept heap of the refusal of 10 MB: {peak} {kept}");
    assert!(peak <= 1 << 20 && kept <= 64 << 10, "{peak} {kept}");
    e.test_set_chunk_bound(deve_ledger::MAX_BODY_LEN);
    let peaks = [(2, 20_000), (3, 200_000)].map(|(n, count)| {
        let r = edit(b, false, &inserts(count));
        let before = allocations::start_peak();
        let (_, made) = with_hook_counts(|| over(&mut e, n, &r));
        assert_eq!((made.op_encodings, made.signatures), (MAX, 0));
        allocations::snapshot().peak - before
    });
    println!("peak heap of the refusal at 20,000 and 200,000 splices: {peaks:?}");
    // A normalized splice is 32 bytes, in a list that doubles as it grows.
    assert!(peaks[1] - peaks[0] <= 128 * 180_000, "{peaks:?}");
}

/// The most ops that `whole` plans at D136's limits: 2,235 replaced
/// characters, each alone between characters that stay.
#[test]
fn the_largest_whole_plan_is_under_the_limit() {
    let text = |x: char| {
        let mut text = String::from(x);
        for gap in 0..2234 {
            text.push(char::from_u32(0x4E00 + gap).unwrap());
            text.push(x);
        }
        text
    };
    let (db, b) = seed_db(&text('a'));
    let mut e = db.engine();
    e.test_arm_splices();
    let draft = text('b');
    reaches_the_signer(&mut e, 1, &whole(b, false, &draft));
    // 4,470 ops: a delete and an insert for each.
    let splices = e.test_take_splices().unwrap();
    assert_eq!(splices.len(), 2235);
    assert!(splices.iter().all(|s| s.2 == 1 && s.4 == "b"));
}
