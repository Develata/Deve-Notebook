use super::*;
use codec::{Candidate, SigningReason};
use std::{num::NonZeroUsize, sync::mpsc::TryRecvError};

const B: BranchId = BranchId([0x42; 16]);
const C: BranchId = BranchId([0x43; 16]);

fn put(name: &str, expected: Option<BranchId>, to: BranchId) -> RequestV1<'_> {
    request(Command::BranchAliasPut {
        name,
        expected,
        to,
        intent: base(14).intent,
    })
}
fn remove(name: &str, expected: BranchId) -> RequestV1<'_> {
    request(Command::BranchAliasRemove {
        name,
        expected,
        intent: base(15).intent,
    })
}

fn submit(e: &mut Engine, s: &Session, n: u8, r: &RequestV1<'_>) -> Receipt {
    let stream = e.subscribe(MAIN, Scope::Tree).unwrap();
    let count = signatures();
    let answer = run_in(e, s, [n; 16], r);
    assert!(
        matches!(answer, CommandSettlement::Settled { commit: None, .. }),
        "{answer:?}"
    );
    assert!(matches!(stream.try_recv(), Err(TryRecvError::Empty)));
    assert_eq!(signatures(), count);
    let result = receipt(answer);
    assert_eq!(result.op_count, 0);
    assert!(result.inline_ops.is_empty());
    assert_eq!(result.digest, r.digest());
    assert_eq!(e.next_base(method(r), []).unwrap(), None);
    persisted(e, &result);
    result
}

fn success(e: &mut Engine, s: &Session, n: u8, r: &RequestV1<'_>) -> Receipt {
    let result = submit(e, s, n, r);
    assert_eq!(result.state, ReceiptState::Committed);
    check_detail(&result, Detail::None);
    result
}

#[test]
fn al1_al2_al3() {
    for name in ["AL1", "AL2", "AL3"] {
        let db = Db::host();
        let mut e = db.engine();
        let s = e.open_session(key("K")).unwrap();
        let raw = vector_request(name);
        let r = RequestV1::decode_command(&raw).unwrap();
        let result = if name == "AL1" {
            success(&mut e, &s, 1, &r)
        } else {
            let result = submit(&mut e, &s, 1, &r);
            rejected(&result, Code::AliasChanged, Detail::None);
            result
        };
        let e = db.reopen(e);
        persisted(&e, &result);
        assert_eq!(
            e.branch_alias_resolve("draft").unwrap(),
            (name == "AL1").then_some(B)
        );
    }
}

fn listing(e: &Engine) -> deve_core::AliasCursor {
    let one = NonZeroUsize::MIN;
    let (first, cursor) = e.branch_alias_list(None, one).unwrap();
    let cursor = cursor.unwrap();
    let (tail, end) = e
        .branch_alias_list(Some(&cursor), NonZeroUsize::MAX)
        .unwrap();
    assert!(end.is_none());
    assert_eq!(first, [("Zeta".into(), C)]);
    assert_eq!(tail, [("draft".into(), B), ("main".into(), MAIN)]);
    let rows = first.into_iter().chain(tail).collect::<Vec<_>>();
    for (name, id) in &rows {
        assert_eq!(e.branch_alias_resolve(name).unwrap(), Some(*id));
    }
    let hash = alias_fingerprint(rows.iter().map(|(s, id)| (s.as_str(), *id))).unwrap();
    assert_eq!(
        hash,
        unhex_array(
            vectors()["alias_fingerprints"]["F2"]["fingerprint"]
                .as_str()
                .unwrap()
        )
    );
    cursor
}

#[test]
fn lifecycle_fingerprint_rebuild_and_resend() {
    let db = Db::host();
    let mut e = db.engine();
    let s = e.open_session(key("K")).unwrap();
    let r = put("draft", None, B);
    let first = success(&mut e, &s, 1, &r);
    success(&mut e, &s, 2, &put("Zeta", None, C));
    let cursor = listing(&e);
    e.rebuild_derived().unwrap();
    assert_eq!(listing(&e), cursor);
    let mut e = db.reopen(e);
    let s = e.open_session(key("K")).unwrap();
    assert_eq!(listing(&e), cursor);
    assert_eq!(
        e.branch_alias_list(Some(&cursor), NonZeroUsize::MIN)
            .unwrap()
            .0,
        [("draft".into(), B)]
    );
    success(&mut e, &s, 3, &put("draft", Some(B), C));
    assert!(matches!(
        e.branch_alias_list(Some(&cursor), NonZeroUsize::MIN),
        Err(deve_core::ReadError::AliasesChanged)
    ));
    assert_eq!(success(&mut e, &s, 1, &r), first);
    assert_eq!(e.branch_alias_resolve("draft").unwrap(), Some(C));
    let removed = success(&mut e, &s, 4, &remove("draft", C));
    let e = db.reopen(e);
    persisted(&e, &removed);
    assert_eq!(e.branch_alias_resolve("draft").unwrap(), None);
    assert_eq!(e.branch_alias_resolve("Zeta").unwrap(), Some(C));
}

#[test]
fn compare_and_set() {
    let db = Db::host();
    let mut e = db.engine();
    let s = e.open_session(key("K")).unwrap();
    success(&mut e, &s, 1, &put("draft", None, B));
    let old = e.branch_alias_resolve("draft").unwrap();
    assert_eq!(old, Some(B));
    success(&mut e, &s, 2, &put("draft", old, C));
    for (i, r) in [
        put("draft", old, MAIN),
        remove("draft", B),
        put("draft", None, B),
        put("free", Some(B), C),
        remove("free", B),
    ]
    .iter()
    .enumerate()
    {
        let result = submit(&mut e, &s, i as u8 + 3, r);
        rejected(&result, Code::AliasChanged, Detail::None);
    }
    let e = db.reopen(e);
    assert_eq!(e.branch_alias_resolve("draft").unwrap(), Some(C));
    assert_eq!(e.branch_alias_resolve("free").unwrap(), None);
}

// No tree or anchor capability. A branch grant alone suffices.
fn scoped(branch: BranchId, term: u64) -> Vec<u8> {
    scoped_to(branch, term, Caps::TEXT)
}
fn scoped_to(branch: BranchId, term: u64, caps: u16) -> Vec<u8> {
    let mut g = grant(700, term, Frontier::root());
    let Payload::Grant(ref mut fields) = g.payload else {
        unreachable!()
    };
    fields.caps = Caps(caps);
    fields.main = branch == MAIN;
    fields.proposals = if fields.main {
        ProposalScope::None
    } else {
        ProposalScope::List(vec![branch])
    };
    signed(&g, "R")
}

#[test]
fn any_one_capability_suffices() {
    for caps in [Caps::TEXT, Caps::TREE, Caps::ANCHOR] {
        let db = Db::new(&[scoped_to(MAIN, 0, caps)]);
        let mut e = db.engine();
        let s = e.open_session(key("K")).unwrap();
        success(&mut e, &s, 1, &put("draft", None, MAIN));
        success(&mut e, &s, 2, &put("draft", Some(MAIN), MAIN));
        assert_eq!(e.branch_alias_resolve("draft").unwrap(), Some(MAIN));
        success(&mut e, &s, 3, &remove("draft", MAIN));
        assert_eq!(e.branch_alias_resolve("draft").unwrap(), None);
    }
}

#[test]
fn empty_name_main_and_same_branch() {
    let g = scoped(MAIN, 0);
    let db = Db::new(std::slice::from_ref(&g));
    let mut e = db.engine();
    let s = e.open_session(key("K")).unwrap();
    for (i, name) in ["", "a/b\0", &"x".repeat(256)].into_iter().enumerate() {
        success(&mut e, &s, i as u8 + 1, &put(name, None, MAIN));
        assert_eq!(e.branch_alias_resolve(name).unwrap(), Some(MAIN));
    }
    let same = put("", Some(MAIN), MAIN);
    success(&mut e, &s, 4, &same);
    let rv = admit(&mut e, &signed(&revoke(id(&g)), "R"));
    let refused = submit(&mut e, &s, 5, &same);
    denied(
        &refused,
        Code::AliasNotAuthorizedRevoked,
        SigningReason::Revoked,
        vec![Candidate {
            grant: id(&g),
            expires_at: None,
            revocations: vec![rv],
        }],
    );
    let e = db.reopen(e);
    assert_eq!(e.branch_alias_resolve("").unwrap(), Some(MAIN));
}

fn denied(r: &Receipt, code: Code, reason: SigningReason, candidates: Vec<Candidate>) {
    rejected(r, code, Detail::SigningRefused { reason, candidates });
}

fn unchanged(db: &Db, e: Engine, r: &Receipt) {
    let e = db.reopen(e);
    persisted(&e, r);
    assert_eq!(e.branch_alias_resolve("draft").unwrap(), Some(B));
}

#[test]
fn unauthorized_revoked() {
    let g = scoped(B, 0);
    let db = Db::new(std::slice::from_ref(&g));
    let mut e = db.engine();
    let s = e.open_session(key("K")).unwrap();
    success(&mut e, &s, 1, &put("draft", None, B));
    let rv = admit(&mut e, &signed(&revoke(id(&g)), "R"));
    let r = submit(&mut e, &s, 2, &remove("draft", B));
    denied(
        &r,
        Code::AliasNotAuthorizedRevoked,
        SigningReason::Revoked,
        vec![Candidate {
            grant: id(&g),
            expires_at: None,
            revocations: vec![rv],
        }],
    );
    unchanged(&db, e, &r);
}

#[test]
fn unauthorized_expired() {
    let g = scoped(B, 10);
    let db = Db::new(std::slice::from_ref(&g));
    let mut e = db.engine();
    let s = e.open_session(key("K")).unwrap();
    success(&mut e, &s, 1, &put("draft", None, B));
    e.test_set_clock(Box::new(|| Some(10000)));
    let r = submit(&mut e, &s, 2, &remove("draft", B));
    denied(
        &r,
        Code::AliasNotAuthorizedLeaseExpired,
        SigningReason::LeaseExpired,
        vec![Candidate {
            grant: id(&g),
            expires_at: Some(10),
            revocations: vec![],
        }],
    );
    unchanged(&db, e, &r);
}

#[test]
fn unauthorized_absent() {
    let db = Db::new(&[scoped(B, 0)]);
    let mut e = db.engine();
    let s = e.open_session(key("K")).unwrap();
    let r = submit(&mut e, &s, 1, &put("draft", None, C));
    denied(
        &r,
        Code::AliasNotAuthorizedNoGrant,
        SigningReason::NoGrant,
        vec![],
    );
    let e = db.reopen(e);
    persisted(&e, &r);
    assert_eq!(e.branch_alias_resolve("draft").unwrap(), None);
}

#[test]
fn priority_cas() {
    let g = scoped(B, 0);
    let db = Db::new(std::slice::from_ref(&g));
    let mut e = db.engine();
    let s = e.open_session(key("K")).unwrap();
    success(&mut e, &s, 1, &put("draft", None, B));
    admit(&mut e, &signed(&revoke(id(&g)), "R"));
    let before = e.test_command_reads();
    let r = submit(&mut e, &s, 2, &put("draft", Some(MAIN), C));
    rejected(&r, Code::AliasChanged, Detail::None);
    assert_eq!(e.test_command_reads().grants, before.grants);
    unchanged(&db, e, &r);
}

#[test]
fn priority_current() {
    let b = scoped(B, 10);
    let c = scoped(C, 0);
    let db = Db::new(&[b.clone(), c.clone()]);
    let mut e = db.engine();
    let s = e.open_session(key("K")).unwrap();
    success(&mut e, &s, 1, &put("draft", None, B));
    let rv = admit(&mut e, &signed(&revoke(id(&c)), "R"));
    e.test_set_clock(Box::new(|| Some(10000)));
    let r = submit(&mut e, &s, 2, &put("draft", Some(B), C));
    denied(
        &r,
        Code::AliasNotAuthorizedLeaseExpired,
        SigningReason::LeaseExpired,
        vec![Candidate {
            grant: id(&b),
            expires_at: Some(10),
            revocations: vec![],
        }],
    );
    let target = submit(&mut e, &s, 3, &put("other", None, C));
    denied(
        &target,
        Code::AliasNotAuthorizedRevoked,
        SigningReason::Revoked,
        vec![Candidate {
            grant: id(&c),
            expires_at: None,
            revocations: vec![rv],
        }],
    );
    unchanged(&db, e, &r);
}

#[test]
fn priority_target() {
    let db = Db::new(&[scoped(B, 0)]);
    let mut e = db.engine();
    let s = e.open_session(key("K")).unwrap();
    success(&mut e, &s, 1, &put("draft", None, B));
    let r = submit(&mut e, &s, 2, &put("draft", Some(B), C));
    denied(
        &r,
        Code::AliasNotAuthorizedNoGrant,
        SigningReason::NoGrant,
        vec![],
    );
    unchanged(&db, e, &r);
}

#[test]
fn clock_unavailable_on_either_branch() {
    for (b, c) in [(10, 0), (0, 10)] {
        let db = Db::new(&[scoped(B, b), scoped(C, c)]);
        let mut e = db.engine();
        let s = e.open_session(key("K")).unwrap();
        success(&mut e, &s, 1, &put("draft", None, B));
        let r = put("draft", Some(B), C);
        e.test_set_clock(Box::new(|| None));
        assert_eq!(
            run_in(&mut e, &s, [2; 16], &r),
            CommandSettlement::Unrecorded(Code::ClockUnavailable)
        );
        absent(&e, req("K", 2), &r);
        assert_eq!(e.branch_alias_resolve("draft").unwrap(), Some(B));
        e.test_set_clock(Box::new(|| Some(1000)));
        success(&mut e, &s, 2, &r);
        assert_eq!(e.branch_alias_resolve("draft").unwrap(), Some(C));
    }
}
