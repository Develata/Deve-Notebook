//! S2 §1.2 and D69: the author is bound when the session opens and stays for
//! its lifetime, while grants are judged at each command's cut. Each test
//! holds one session open across the grants and revocations it delivers.

use super::*;
use codec::{Candidate, SigningReason};

fn by<'a>(author: &str, name: &'a str) -> RequestV1<'a> {
    RequestV1::command(
        repo("R1"),
        actor(author),
        Command::DocCreate {
            parent: NodeId::ROOT,
            base: base(6),
            name,
        },
    )
    .unwrap()
}

/// A root-signed grant to `K` naming only `author`.
fn grant_to(author: &str, n: u64, parents: Frontier) -> Vec<u8> {
    let mut op = grant(n, 0, parents);
    let Payload::Grant(g) = &mut op.payload else {
        unreachable!()
    };
    g.authors[0].actor = actor(author);
    signed(&op, "R")
}

fn admit(e: &mut Engine, frame: &[u8]) -> OpId {
    assert_eq!(deliver(e, frame), Response::New(State::Admitted));
    id(frame)
}

fn host_session(e: &Engine) -> Session {
    e.open_session(key("K")).unwrap()
}

fn commits(e: &mut Engine, s: &Session, n: u8, r: &RequestV1<'_>) -> Receipt {
    let before = signatures();
    let receipt = receipt(run_in(e, s, [n; 16], r));
    assert_eq!(receipt.state, ReceiptState::Committed);
    assert_eq!(signatures(), before + 1);
    receipt
}

/// `AuthorNotBound`: nothing signed and nothing recorded.
fn not_bound(e: &mut Engine, s: &Session, n: u8, r: &RequestV1<'_>) {
    let before = signatures();
    assert_eq!(
        run_in(e, s, [n; 16], r),
        CommandSettlement::Unrecorded(Code::AuthorNotBound)
    );
    assert_eq!(signatures(), before);
    absent(e, req("K", n), r);
}

/// `SigningRefused:Revoked`, recorded, naming `grants` with their revocations.
fn revoked(
    e: &mut Engine,
    s: &Session,
    n: u8,
    r: &RequestV1<'_>,
    grants: &[(OpId, OpId)],
) -> Receipt {
    let before = signatures();
    let refusal = receipt(run_in(e, s, [n; 16], r));
    assert_eq!(signatures(), before);
    let mut candidates: Vec<_> = grants
        .iter()
        .map(|&(grant, revocation)| Candidate {
            grant,
            expires_at: None,
            revocations: vec![revocation],
        })
        .collect();
    candidates.sort_by_key(|c| c.grant);
    rejected(
        &refusal,
        Code::SigningRefusedRevoked,
        Detail::SigningRefused {
            reason: SigningReason::Revoked,
            candidates,
        },
    );
    persisted(e, &refusal);
    refusal
}

/// A host keeps the value on its I/O thread for a connection's life.
#[test]
fn session_is_a_plain_sendable_value() {
    fn plain<T: Send + Sync + Copy + 'static>(_: &T) {}
    let db = Db::host();
    let mut e = db.engine();
    let s = host_session(&e);
    plain(&s);
    assert_eq!((s.key(), s.author()), (key("K"), Some(actor("P"))));
    let s = std::thread::spawn(move || s).join().unwrap();
    commits(&mut e, &s, 1, &create("one"));
}

/// The only grant is revoked. The bound author gets the recorded reason, not
/// `AuthorNotBound`, and the refusal is terminal even after a new grant.
#[test]
fn only_grant_revoked() {
    let db = Db::host();
    let mut e = db.engine();
    let s = host_session(&e);
    let first = commits(&mut e, &s, 1, &create("one"));
    let gh = id(&fixture("gH"));
    let rv = admit(&mut e, &signed(&revoke(gh), "R"));
    let two = create("two");
    let refusal = revoked(&mut e, &s, 2, &two, &[(gh, rv)]);

    // A session opened now has no author: the same command is unrecorded.
    let late = host_session(&e);
    assert_eq!(late.author(), None);
    not_bound(&mut e, &late, 3, &two);

    admit(&mut e, &grant_to("P", 901, [rv].into()));
    assert_eq!(receipt(run_in(&mut e, &s, [2; 16], &two)), refusal);
    commits(&mut e, &s, 3, &two);
    let mut e = db.reopen(e);
    let s = host_session(&e);
    assert_eq!(receipt(run_in(&mut e, &s, [2; 16], &two)), refusal);
    assert_eq!(receipt(run_in(&mut e, &s, [1; 16], &create("one"))), first);
}

/// A second grant names another author. The bound author goes on working and
/// the new one gets nothing here; the next session has several, so none.
#[test]
fn second_grant_names_another_author() {
    let db = Db::host();
    let mut e = db.engine();
    let s = host_session(&e);
    let q = admit(&mut e, &grant_to("E", 902, [id(&fixture("gH"))].into()));
    commits(&mut e, &s, 1, &create("one"));
    not_bound(&mut e, &s, 2, &by("E", "two"));

    let late = host_session(&e);
    assert_eq!(late.author(), None);
    for author in ["P", "E"] {
        not_bound(&mut e, &late, 2, &by(author, "two"));
    }
    // Back to one author: the session opened with several still has none.
    admit(&mut e, &signed(&revoke(q), "R"));
    not_bound(&mut e, &late, 2, &create("two"));
    commits(&mut e, &s, 2, &create("two"));
    assert_eq!(host_session(&e).author(), Some(actor("P")));
}

/// A second grant for the same author changes only the grant selected.
#[test]
fn second_grant_names_the_same_author() {
    let db = Db::host();
    let mut e = db.engine();
    let s = host_session(&e);
    let gh = id(&fixture("gH"));
    let later = admit(&mut e, &signed(&grant(903, 0, [gh].into()), "R"));
    let one = commits(&mut e, &s, 1, &create("one")).inline_ops[0].id;
    // The older grant revoked: the author still signs, under the later one.
    admit(&mut e, &signed(&revoke(gh), "R"));
    let two = commits(&mut e, &s, 2, &create("two")).inline_ops[0].id;
    assert_eq!(host_session(&e), s);
    e.close().unwrap();
    let store = db.open();
    for op in [one, two] {
        assert_eq!(store.op(&op).unwrap().unwrap().grant, Some(later));
    }
}

/// The author's grant is revoked and another author is granted. The session
/// never takes the new author.
#[test]
fn author_replaced() {
    let db = Db::host();
    let mut e = db.engine();
    let s = host_session(&e);
    let gh = id(&fixture("gH"));
    let rv = admit(&mut e, &signed(&revoke(gh), "R"));
    admit(&mut e, &grant_to("E", 904, [rv].into()));
    revoked(&mut e, &s, 1, &create("one"), &[(gh, rv)]);
    not_bound(&mut e, &s, 2, &by("E", "two"));

    let next = host_session(&e);
    assert_eq!(next.author(), Some(actor("E")));
    not_bound(&mut e, &next, 2, &create("two"));
    commits(&mut e, &next, 2, &by("E", "two"));
}

/// A session opened before the first grant has no author until the client
/// reconnects, on a store with other grants and on an uninitialized one.
#[test]
fn no_author_until_reconnect() {
    for initialized in [true, false] {
        let g1 = fixture("g1");
        let db = Db::new(if initialized {
            std::slice::from_ref(&g1)
        } else {
            &[]
        });
        let mut e = db.engine();
        let s = host_session(&e);
        assert_eq!(s.author(), None);
        let parents = if initialized {
            [id(&g1)].into()
        } else {
            Frontier::root()
        };
        let first = grant_to("P", 905, parents);
        let answer = entry(&mut e, req("K", 7), &[&first]);
        let Settlement::Receipt(r) = answer else {
            panic!("{answer:?}")
        };
        assert_eq!(r.state, ReceiptState::Committed);
        let r = create("one");
        not_bound(&mut e, &s, 1, &r);
        let next = host_session(&e);
        assert_eq!(next.author(), Some(actor("P")));
        let ok = commits(&mut e, &next, 1, &r);
        persisted(&db.reopen(e), &ok);
    }
}

/// A settled request resent after the author's only grant is revoked: the
/// lookup comes first, in the session it was made in, in one opened after the
/// revocation, and after a restart.
#[test]
fn resend_after_only_grant_revoked() {
    let db = Db::host();
    let mut e = db.engine();
    let s = host_session(&e);
    let r = create("one");
    let first = commits(&mut e, &s, 1, &r);
    admit(&mut e, &signed(&revoke(id(&fixture("gH"))), "R"));
    let late = host_session(&e);
    assert_eq!(late.author(), None);
    let before = signatures();
    for s in [&s, &late] {
        assert_eq!(receipt(run_in(&mut e, s, [1; 16], &r)), first);
        assert_eq!(
            run_in(&mut e, s, [1; 16], &create("other")),
            CommandSettlement::Settled {
                settlement: Settlement::RequestConflict,
                commit: None
            }
        );
    }
    let mut e = db.reopen(e);
    let s = host_session(&e);
    assert_eq!(receipt(run_in(&mut e, &s, [1; 16], &r)), first);
    assert_eq!(signatures(), before);
}

/// S2 §1.2: a session bound to another key has no author, whatever that
/// key's grants say, and its commands need the host's session.
#[test]
fn another_key_has_no_author() {
    let mut op = grant(906, 0, Frontier::root());
    let Payload::Grant(g) = &mut op.payload else {
        unreachable!()
    };
    g.grantee = key("D2");
    let db = Db::new(&[fixture("g1"), fixture("gH"), signed(&op, "R")]);
    let mut e = db.engine();
    let s = e.open_session(key("D2")).unwrap();
    assert_eq!((s.key(), s.author()), (key("D2"), None));
    let r = create("one");
    assert_eq!(
        run_in(&mut e, &s, [1; 16], &r),
        CommandSettlement::Unrecorded(Code::CommandNeedsHostSession)
    );
    assert_eq!(signatures(), 0);
    absent(&db.reopen(e), req("D2", 1), &r);
}
