use epoch_model::{
    Kind::*,
    ledger::{Book, Record::*, Refusal::*},
    *,
};

fn setup(keys: u8) -> (Book, Set, Set) {
    let mut b = Book::default();
    for key in 1..=keys {
        b.grant(key, true, 0);
    }
    let x = bit(b
        .add(Op::new(Ins(0, "xλ"), 0).v2().under(0).with(1))
        .unwrap());
    let y = bit(b
        .add(Op::new(Ins(2, "yβ"), x).v2().under(0).by(1, 2))
        .unwrap());
    (b, x, x | y)
}

fn votes(b: &mut Book, a: Id, grants: &[Id]) {
    for &g in grants {
        b.sign(g, b.all(), Promise(a)).unwrap();
    }
}

fn fork(x: Set) -> Op {
    Op::new(Ins(0, "zπ"), x).by(2, 3).v2().under(1).with(2)
}

#[test]
fn check_each_signed_field_and_the_askers_own_vote() {
    let (mut b, x, xy) = setup(2);
    let server = b.grant(3, false, 0);
    assert_eq!(b.ask(server, b.all(), x), Err(Authority));
    assert_eq!(b.ask(0, b.all(), 0), Err(Start));
    assert_eq!(b.sign(0, b.all(), Ask { heads: xy }), Err(Start));
    let a = b.ask(0, b.all(), xy).unwrap();
    assert_eq!(b.ask(1, b.all(), xy), Err(Open));
    assert_eq!(b.sign(1, 2, Promise(a)), Err(Open));
    votes(&mut b, a, &[1, server]);
    assert_eq!(b.end(0, b.all(), a, xy), Err(MissingVotes));
    votes(&mut b, a, &[0]);
    assert_eq!(b.end(1, b.all(), a, xy), Err(Authority));
    assert_eq!(b.end(0, b.all(), a, x), Err(Start));
    assert_eq!(
        b.sign(
            0,
            b.all(),
            Cut {
                ask: a,
                heads: xy ^ x,
                digest: vec![]
            }
        ),
        Err(Digest)
    );
    let before = b.all();
    b.end(0, before, a, xy).unwrap();
    assert_eq!(b.sign(1, b.all(), Promise(a)), Err(Open));
    assert_eq!(b.end(0, b.all(), a, 0), Err(Open));
    b.add(Op::new(Revoke(0), 1).v2()).unwrap();
    let live = bit(b.add(Op::new(Ins(0, "jλ"), xy).v2()).unwrap());
    assert_eq!(b.ask(0, b.all(), xy | live), Err(Body(Error::Unauthorized)));
    // Even a concurrent revocation already in the corpus cannot invalidate
    // a signature whose own dependencies exclude it.
    assert!(b.end(0, before, a, 0).is_ok());
}

#[test]
fn staged_closure_releases_a_waiting_report_but_admitted_only_star_stalls() {
    let (mut b, x, xy) = setup(2);
    let relay = b.grant(3, false, 0);
    let a = b.ask(0, b.all(), xy).unwrap();
    votes(&mut b, a, &[0, relay]);
    let z = bit(b.add(fork(x)).unwrap());
    votes(&mut b, a, &[1]);
    let w = b.all();
    let report = bit(b.log.len() - 1);
    let at_relay = b.display(w, 3).unwrap();
    assert_eq!(at_relay.waiting, z | report);
    assert_eq!(b.display(w, 1).unwrap().admitted, w);
    assert_eq!(b.end(0, at_relay.admitted, a, xy), Err(MissingVotes));
    assert_eq!(b.end(0, w, a, xy), Err(Start));
    assert_eq!(b.greatest(w, xy), Ok(x));
    let c = bit(b.end(0, w, a, x).unwrap());
    assert_eq!(b.display(b.all() ^ z, 3).unwrap().missing, report | c);
    for key in 1..=3 {
        assert_eq!(b.display(b.all(), key).unwrap().admitted, b.all());
    }
    // If the answer cannot travel, the asker can still explicitly cancel.
    b.end(0, at_relay.admitted, a, 0).unwrap();
    assert_eq!(b.display(b.all() ^ c, 3).unwrap().admitted, b.all() ^ c);
}

#[test]
fn crossing_reach_dependency_closure_and_signing_duty() {
    let (mut b, x, xy) = setup(2);
    let a = b.ask(0, b.all(), x).unwrap();
    votes(&mut b, a, &[0, 1]);
    let w = b.all();
    let z = bit(b.add(Op::new(Ins(0, "zΩ"), xy).v2()).unwrap());
    let undo = bit(b.add(Op::new(Undo(1, 1), z).v2()).unwrap());
    let stale = bit(b.add(fork(0)).unwrap());
    let child = bit(b.add(Op::new(Ins(2, "ab"), xy).with(stale).v2()).unwrap());
    assert_eq!(b.display(b.all(), 2).unwrap().waiting, undo | stale | child);
    assert_eq!(b.display(b.all(), 1).unwrap().waiting, 0);
    let c = bit(b.end(0, w, a, x).unwrap());
    assert_eq!(
        b.add(Op::new(Ins(0, "aλ"), 0).with(c).v2()),
        Err(BelowStart)
    );
    assert_eq!(b.add(Op::new(Del(9, 1), x).v2()), Err(Body(Error::Range)));
    let u = b.add(Op::new(Undo(1, 1), z).with(c).v2()).unwrap();
    assert_eq!(b.hot.rows[&u].reach, z);
    let d = b.display(b.all(), 2).unwrap();
    assert_eq!(d.late, undo | stale | child);
    assert_eq!(d.waiting, 0);
    assert_eq!(b.hot.view(d.admitted).string(), "xλyβ");
    // An issuer omitting its own tail defeats the exemption in §4.2.
    assert_eq!(b.display(b.all(), 1).unwrap(), d);
}

#[test]
fn proposal_redundant_heads_and_old_revert_are_separate_checks() {
    let (mut b, x, xy) = setup(1);
    let p = bit(b.add(Op::new(Ins(0, "pα"), xy).v2().proposal()).unwrap());
    assert_eq!(b.ask(0, b.all(), xy | p), Err(Start));
    let u = bit(b.add(Op::new(Undo(1, 2), xy).v2()).unwrap());
    assert_eq!(b.ask(0, b.all(), xy), Err(Start));
    assert_eq!(b.greatest(b.all(), xy), Ok(x));
    assert_eq!(b.ask(0, b.all(), xy | u), Err(Start)); // p is concurrent with u
    let a = b.ask(0, b.all() ^ p, xy | u).unwrap();
    let v = b.all() ^ p;
    b.sign(0, v, Promise(a)).unwrap();
    let c = bit(b.end(0, b.all() ^ p, a, xy | u).unwrap());
    let live = bit(b.add(Op::new(Ins(0, "ab"), u).with(c).v2()).unwrap());
    let next = bit(b.add(Op::new(Undo(1, 1), live).v2()).unwrap());
    assert_eq!(b.add(Op::new(Revert(next | u), next).v2()), Err(BelowStart));
    assert!(b.add(Op::new(Revert(next), next).v2()).is_ok());
}

#[test]
fn same_ask_two_advances_or_a_cancel_then_retraction() {
    let (mut b, x, xy) = setup(2);
    let a = b.ask(0, b.all(), xy).unwrap();
    votes(&mut b, a, &[0, 1]);
    let w = b.all();
    let cancel = bit(b.end(0, w, a, 0).unwrap());
    let z = bit(b.add(fork(x)).unwrap());
    let before = b.all();
    assert_ne!(b.display(before, 2).unwrap().admitted & z, 0);
    let large = bit(b.end(0, w, a, xy).unwrap());
    assert_eq!(b.display(b.all(), 2).unwrap().late, z);
    let small = bit(b.end(0, (before ^ cancel) | z, a, x).unwrap());
    let both = b.all() ^ cancel;
    assert_eq!(b.outcome(both).advances, small | large);
    assert_eq!(b.floor(both), Err(Ambiguous));
}

#[test]
fn replacement_late_old_end_before_and_after_the_new_end() {
    let (mut b, x, xy) = setup(2);
    let a = b.ask(0, b.all(), xy).unwrap();
    votes(&mut b, a, &[0, 1]);
    let w = b.all();
    b.add(Op::new(Revoke(0), 1).v2()).unwrap();
    let fresh = b.ask(1, b.all(), x).unwrap();
    votes(&mut b, fresh, &[1]);
    let z = bit(b.add(fork(x)).unwrap());
    let prefix = b.all();
    assert_eq!(b.display(prefix, 2).unwrap().admitted & z, z);
    assert_eq!(b.end(0, prefix, a, xy), Err(Open));
    let old = bit(b.end(0, w, a, xy).unwrap());
    assert_eq!(b.display(b.all(), 2).unwrap().late, z);
    // B(V) is no longer contained in X. There is no S(X,V).
    assert_eq!(b.greatest(b.all() ^ z, x), Err(Start));
    let new = bit(b.end(1, prefix, fresh, x).unwrap());
    assert_eq!(b.outcome(b.all()).void, old);
    assert_eq!(b.floor(b.all()), Ok(x));
    assert_eq!(b.floor(b.all() ^ new), Ok(xy));
    assert_eq!(b.floor(b.all() ^ old), Ok(x));
    assert_eq!(b.display(b.all(), 2).unwrap().late, 0);
    // A replica that installed old needs y's original again.
    assert_ne!(xy & !b.floor(b.all()).unwrap(), 0);
    // If the member knew old before promising, its promise carries old.
    let v = (w | old) | b.hot.close(bit(fresh));
    let p = bit(b.sign(1, v, Promise(fresh)).unwrap());
    let end = b.end(1, v | p, fresh, xy).unwrap();
    assert_eq!(b.floor(v | p | bit(end)), Ok(xy)); // only a cancellation
}

#[test]
fn omitted_grant_is_invisible_even_to_an_honest_asker() {
    let (mut b, x, xy) = setup(1);
    let a = b.ask(0, b.all(), xy).unwrap();
    votes(&mut b, a, &[0]);
    let w = b.all();
    let g = b.grant(2, false, 0);
    let z = bit(b
        .add(Op::new(Ins(0, "ab"), x).v2().by(2, 1).with(bit(g)).under(g))
        .unwrap());
    let known = b.all();
    assert_eq!(b.display(known, 2).unwrap().admitted & z, z);
    assert_eq!(b.end(0, known, a, xy), Err(MissingVotes));
    let c = bit(b.end(0, w, a, xy).unwrap());
    assert_eq!(b.display(b.all(), 2).unwrap().late, z);
    b.sign(g, known, Promise(a)).unwrap();
    let v = b.all() ^ c;
    assert_eq!(b.end(0, v, a, xy), Err(Start));
    b.end(0, v, a, x).unwrap();
    assert_eq!(b.display(b.all() ^ c, 2).unwrap().late, 0);
}

#[test]
fn three_askers_yield_in_id_order_after_split_promises() {
    let (mut b, x, xy) = setup(3);
    let v = b.all();
    let a = b.ask(0, v, x).unwrap();
    let c = b.ask(1, v, xy).unwrap();
    let d = b.ask(2, v, x).unwrap();
    for (g, ask) in [(0, a), (1, c), (2, d)] {
        b.sign(g, v | bit(ask), Promise(ask)).unwrap();
    }
    assert_eq!(b.sign(1, b.all(), Promise(a)), Err(Busy));
    assert_eq!(b.end(0, b.all(), a, x), Err(MissingVotes));
    b.end(2, b.all(), d, 0).unwrap();
    b.end(1, b.all(), c, 0).unwrap();
    votes(&mut b, a, &[1, 2]);
    b.end(0, b.all(), a, x).unwrap();
    assert_eq!(b.outcome(b.all()).open, 0);
    assert_eq!(b.floor(b.all()), Ok(x));
}

#[test]
fn disjoint_pasts_allow_incomparable_cuts_and_a_surviving_orphan() {
    let (mut b, x, xy) = setup(2);
    let z = bit(b.add(fork(x)).unwrap());
    // A's grant alone is visible through x. B cannot omit that grant,
    // but can see its revocation and never see A's ask.
    let a = b.ask(0, 1 | xy, xy).unwrap();
    let pa = bit(b.sign(0, bit(a), Promise(a)).unwrap());
    let old = bit(b.end(0, pa, a, xy).unwrap());
    let r = bit(b.add(Op::new(Revoke(0), 1).v2()).unwrap());
    let other = b.ask(1, r | z, x | z).unwrap();
    let pb = bit(b.sign(1, bit(other), Promise(other)).unwrap());
    let new = bit(b.end(1, pb, other, x | z).unwrap());
    assert_eq!(b.outcome(b.all()).advances, old | new);
    assert_eq!(b.floor(b.all()), Err(Ambiguous));

    // Another history. A continues from old before anyone sees the replacement.
    let base = b.hot.close(old);
    let y2 = bit(b.add(Op::new(Ins(0, "vw"), xy).with(old).v2()).unwrap());
    let next = b.ask(0, base | y2, xy | y2).unwrap();
    let p = bit(b.sign(0, bit(next), Promise(next)).unwrap());
    let child = bit(b.end(0, p, next, xy | y2).unwrap());
    let replacement = b.ask(1, r | bit(a) | 2, x).unwrap();
    let cancel = bit(b.end(1, bit(replacement), replacement, 0).unwrap());
    let both = b.hot.close(child | cancel);
    assert_eq!(b.outcome(both).void, old);
    assert_eq!(b.outcome(both).advances, child);
    assert_eq!(b.floor(both), Err(Ambiguous));
}

#[test]
fn old_restore_and_a_promise_with_an_omitted_head_lose_the_same_edit() {
    let (mut b, x, xy) = setup(2);
    let a = b.ask(0, b.all(), xy).unwrap();
    let backup = b.all();
    votes(&mut b, a, &[0, 1]);
    let promised = b.all();
    let z = bit(b.add(fork(x)).unwrap());
    assert_eq!(b.display(backup | z, 2).unwrap().admitted & z, z);
    assert_eq!(b.display(promised | z, 2).unwrap().waiting, z);
    b.end(0, promised, a, xy).unwrap();
    assert_eq!(b.display(b.all(), 2).unwrap().late, z);
}

#[test]
fn expired_is_local_and_revoking_one_generation_is_not_enough() {
    let (mut b, _, xy) = setup(1);
    let old = b.server(2);
    let other = b.server(2);
    let tries = Op::new(Ins(0, "xx"), xy)
        .v2()
        .by(2, 1)
        .with(bit(old))
        .under(old);
    assert_eq!(b.add(tries), Err(Authority));
    let a = b.ask(0, b.all(), xy).unwrap();
    votes(&mut b, a, &[0]);
    let w = b.all();
    assert!(b.live(w, 2, bit(old)));
    let ended = bit(old) | bit(other);
    assert!(!b.live(w, 2, ended));
    assert_eq!(b.end(0, w, a, xy), Err(MissingVotes));
    // An already collected signature works even if a lease ends later.
    let p = bit(b.sign(old, w, Promise(a)).unwrap());
    assert!(b.end(0, w | p, a, xy).is_ok());
    let r = bit(b.add(Op::new(Revoke(old), bit(old)).v2()).unwrap());
    assert_eq!(
        b.sign(old, w | r, Promise(a)),
        Err(Body(Error::Unauthorized))
    );
    assert_eq!(b.end(0, w | r, a, xy), Err(MissingVotes));
    let both = r | bit(b.add(Op::new(Revoke(other), bit(other)).v2()).unwrap());
    assert!(b.end(0, w | both, a, xy).is_ok());
}

#[test]
fn a_shared_host_must_count_each_key_and_guard_each_display() {
    let (mut b, x, xy) = setup(2);
    let agent = b.grant(3, false, 0);
    let a = b.ask(0, b.all(), xy).unwrap();
    votes(&mut b, a, &[0, 1]);
    assert_eq!(b.end(0, b.all(), a, xy), Err(MissingVotes));
    let z = bit(b.add(fork(x)).unwrap());
    // Publishing the unpromised key's view on the shared display
    // bypasses the first key's guard. Intersect them or keep views apart.
    let guarded = b.display(b.all(), 2).unwrap().admitted;
    let free = b.display(b.all(), 3).unwrap().admitted;
    assert_eq!((guarded & z, free & z), (0, z));
    votes(&mut b, a, &[agent]);
    assert_eq!(b.end(0, b.all(), a, xy), Err(Start));
    b.end(0, b.all(), a, x).unwrap();
    assert_eq!(b.display(b.all(), 2).unwrap().admitted & z, z);
}

#[test]
fn remote_settlement_can_itself_wait_on_a_promised_host() {
    let (mut b, x, xy) = setup(2);
    let host = b.grant(3, false, 0);
    let a = b.ask(0, b.all(), xy).unwrap();
    votes(&mut b, a, &[0, host]);
    let at_host = b.all();
    let q = bit(b.add(fork(x)).unwrap()); // durable at key 2 alone
    assert_eq!(b.display(b.all(), 2).unwrap().admitted & q, q);
    assert_eq!(b.display(b.all(), 3).unwrap().waiting & q, q);
    assert_eq!(b.end(0, at_host, a, xy), Err(MissingVotes));
    // Waiting for host admission before promising prevents a final cut.
    // If the remote lies about settlement, the displayed ID disappears.
    let lies = bit(b.sign(1, at_host, Promise(a)).unwrap());
    let bad = bit(b.end(0, at_host | lies, a, xy).unwrap());
    assert_eq!(b.display(b.all(), 2).unwrap().late, q);
    let cancel = bit(b.end(0, at_host, a, 0).unwrap());
    assert_eq!(b.display(at_host | q | cancel, 3).unwrap().waiting, 0);
    assert_eq!(b.outcome(at_host | q | cancel).open, 0);
    assert_ne!(bad, cancel);
}

#[test]
fn regrant_transport_retries_the_original_or_returns_it_unsent() {
    let (mut b, x, xy) = setup(2);
    let a = b.ask(0, b.all(), xy).unwrap();
    votes(&mut b, a, &[0]);
    b.add(Op::new(Revoke(1), 2).v2()).unwrap();
    b.end(0, b.all(), a, xy).unwrap();
    let host = b.all();
    let portable = bit(b.add(fork(xy)).unwrap());
    let stale = bit(b.add(fork(x)).unwrap());
    let mut outbox = portable | stale;
    let mut receipts = 0;
    let renewal = bit(b.grant(2, false, 0));
    for v in [host, host | renewal, host | renewal] {
        if !b.live(v, 2, 0) {
            assert_eq!((outbox, receipts), (portable | stale, 0));
            continue;
        }
        // D163 checks the original signer even through a different relay.
        let d = b.display(v | outbox | receipts, 1).unwrap();
        assert_eq!(d.late, stale);
        let applied = d.admitted & outbox;
        if receipts == 0 {
            receipts |= applied; // lose the first ACK
        } else {
            assert_eq!(applied & !receipts, 0);
            outbox &= !receipts;
        }
    }
    assert_eq!((receipts, outbox), (portable, stale));
}
