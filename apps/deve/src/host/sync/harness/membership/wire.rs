use super::*;
use crate::host::lease::Lease;
use std::cell::Cell;

#[test]
fn proof_rejects_the_wrong_name_or_key_before_disclosure() {
    run(async {
        let [a, b] = at_tip().await;
        let root = support::key("R");
        for fault in ["repo", "pin", "root"] {
            let dialled = Cell::new(false);
            let changed = Cell::new(false);
            let pin = if fault == "root" {
                root
            } else {
                device(&b).public_key()
            };
            let answer = exchange(
                &a,
                &b,
                pin,
                [Channel::Direct([1; 32]), Channel::Direct([1; 32])],
                |_, _| panic!(),
                &|_, msg| {
                    match msg {
                        Msg::Challenge { key, .. } if fault != "repo" => {
                            *key = if fault == "root" {
                                root
                            } else {
                                support::key("D1")
                            };
                            changed.set(true);
                        }
                        Msg::Challenge { .. } => (),
                        Msg::DialProof { repo, .. } => {
                            dialled.set(true);
                            // Leave the signature over the real repository alone.
                            repo.0[0] ^= 1;
                            changed.set(true);
                        }
                        _ => panic!("unexpected disclosure: {msg:?}"),
                    }
                    true
                },
            )
            .await;
            assert!(changed.get());
            assert_eq!(answer, Err(Abort::Authority), "{fault}");
            assert_eq!(dialled.get(), fault == "repo", "{fault}");
        }
        a.close();
        b.close();
    })
}

#[test]
fn bad_grant_part_run_or_digest_never_finishes_a_batch() {
    run(async {
        let a = Host::new(&[]);
        let b = Host::new(&[]);
        let (own, ag) = grant(device(&a).public_key(), 1, 0);
        let (other, bg) = grant(device(&b).public_key(), 2, 0);
        a.append(ag).await;
        b.append(bg).await;
        for fault in ["grant", "part", "run", "hash", "count"] {
            let changed = Cell::new(false);
            let wanted = Cell::new(false);
            let answer = traced(&a, &b, 1, |_, _| panic!(), &|listener, msg| {
                match (fault, listener, msg) {
                    ("grant", false, Msg::LiveGrants { bytes })
                    | ("part", true, Msg::RootPart { bytes }) => *bytes.0.last_mut().unwrap() ^= 1,
                    ("run", true, Msg::RootDigest { revocations, .. }) => *revocations = 1,
                    ("hash", true, Msg::RootDigest { digest, .. }) => digest[0] ^= 1,
                    ("count", true, Msg::RootDigest { count, .. }) => *count = 32769,
                    (_, false, Msg::RootWant { .. }) => {
                        wanted.set(true);
                        return true;
                    }
                    _ => return true,
                }
                changed.set(true);
                true
            })
            .await;
            let error = match fault {
                "hash" => Abort::Protocol,
                "count" => Abort::Limit,
                _ => Abort::Copy,
            };
            assert!(changed.get(), "{fault}");
            assert_eq!(answer, Err(error), "{fault}");
            assert_eq!(wanted.get(), matches!(fault, "part" | "run"));
            assert_eq!(state(&a, other), None);
            assert_eq!(state(&b, own), None);
        }
        a.close();
        b.close();
    })
}

#[test]
fn wrong_run_is_rejected_even_for_known_ids() {
    run(async {
        let [a, b] = at_tip().await;
        let mutator = |listener: bool, msg: &mut Msg| {
            if listener && let Msg::RootDigest { revocations, .. } = msg {
                *revocations = 1;
            }
            true
        };
        assert_eq!(
            traced(&a, &b, 1, |_, _| {}, &mutator).await,
            Err(Abort::Copy)
        );
        a.close();
        b.close();
    })
}

/// A signed grant of exactly `len` bytes, with nothing before it.
fn sized(key: SignerKey, n: u64, len: usize) -> (OpId, Vec<u8>) {
    use deve_model::{BranchId, ProposalScope};
    let build = |branches: usize, pad: usize| {
        let mut op = support::World::build().get("g1").op.clone();
        op.intent = IntentId::from_u64(n);
        let Payload::Grant(g) = &mut op.payload else {
            unreachable!()
        };
        (g.grantee, g.lease_term) = (key, 0);
        g.label = "x".repeat(pad);
        let branch = |i: usize| BranchId((i as u128 + 1).to_be_bytes());
        g.proposals = ProposalScope::List((0..branches).map(branch).collect());
        signed(op)
    };
    let more = len - build(1, 0).1.len();
    let (id, wire) = build(1 + more / 16, more % 16);
    assert_eq!(wire.len(), len);
    (id, wire)
}

async fn deliver_all(h: &Host, frames: Vec<Vec<u8>>) {
    h.worker
        .queue
        .visit(&Default::default(), false, move |e| {
            let input: Vec<_> = frames.iter().map(Vec::as_slice).collect();
            let limits = deve_ledger::store::DeliverySliceLimits {
                time: Duration::MAX,
                ..Default::default()
            };
            let slice = e.deliver_product_slice(&input, limits, &|| Some(1))?;
            assert_eq!(slice.consumed, frames.len());
            Ok(())
        })
        .await
        .unwrap()
}

#[test]
fn a_full_page_of_256_ops_and_4_mib_is_one_commit() {
    run(async {
        let a = Host::new(&[]);
        let b = Host::new(&[]);
        a.append(grant(device(&a).public_key(), 1, 0).1).await;
        let len = (4 << 20) / 256;
        let grants: Vec<_> = (0..257)
            .map(|n| match n {
                0 => sized(device(&b).public_key(), 10, len),
                _ => sized(support::key("D1"), 10 + n, len),
            })
            .collect();
        for some in grants.chunks(128) {
            deliver_all(&b, some.iter().map(|g| g.1.clone()).collect()).await;
        }
        for over in [1, 0] {
            let pages = RefCell::new(Vec::new());
            let before = *a.worker.queue.tip.borrow();
            let answer = traced(&a, &b, 1, |_, _| {}, &|listener, msg| {
                if listener && let Msg::RootIds { slots } = msg {
                    slots[0].length += over;
                    let bytes: u32 = slots.iter().map(|s| s.length).sum();
                    pages.borrow_mut().push((slots.len(), bytes));
                }
                true
            })
            .await;
            let commits = *a.worker.queue.tip.borrow() - before;
            if over == 1 {
                assert_eq!(answer, Err(Abort::Limit));
                assert_eq!(commits, 0);
            } else {
                answer.unwrap();
                assert_eq!(pages.into_inner(), [(256, 4 << 20), (1, len as u32)]);
                assert_eq!(commits, 2);
            }
        }
        let known = |g: &(OpId, _)| state(&a, g.0) == Some(State::Admitted);
        assert!(grants.iter().all(known));
        a.close();
        b.close();
    })
}

#[test]
fn a_former_member_gets_the_whole_past_of_its_revocation() {
    run(async {
        let a = Host::new(&[]);
        let b = Host::new(&[]);
        let (mine, own) = grant(device(&a).public_key(), 1, 0);
        let (_, bg) = grant(device(&b).public_key(), 2, 0);
        let (third, dg) = grant(support::key("D1"), 3, 0);
        let (hidden, hg) = grant(support::key("D2"), 4, 0);
        let mut op = support::World::build().get("rv1").op.clone();
        op.parents = [mine, third].into();
        let Payload::Revocation(r) = &mut op.payload else {
            unreachable!()
        };
        r.grant = mine;
        let (rev, rg) = signed(op);
        // It still knows the listener. A stranger's list it would not take.
        deliver_all(&a, vec![own.clone(), bg.clone()]).await;
        deliver_all(&b, vec![own, bg, dg, hg, rg]).await;
        let offered = RefCell::new(Vec::new());
        let answer = traced(&a, &b, 1, |_, _| panic!(), &|listener, msg| {
            assert!(!listener || !matches!(msg, Msg::LiveGrants { .. }));
            if listener && let Msg::RootIds { slots } = msg {
                offered.borrow_mut().extend(slots.iter().map(|s| s.id));
            }
            true
        })
        .await;
        assert_eq!(answer, Err(Abort::Authority));
        let mut past = [mine, third];
        past.sort();
        assert_eq!(offered.into_inner(), [rev, past[0], past[1]]);
        for id in [rev, third] {
            assert_eq!(state(&a, id), Some(State::Admitted));
        }
        assert_eq!(state(&a, hidden), None);
        a.close();
        b.close();
    })
}

#[test]
fn more_than_64_kib_of_own_grants_show_the_longest() {
    run(async {
        let [a, b] = at_tip().await;
        let me = device(&a).public_key();
        let grants: Vec<_> = (0..200).map(|n| grant(me, 10 + n, 1000 + n)).collect();
        for h in [&a, &b] {
            deliver_all(h, grants.iter().map(|g| g.1.clone()).collect()).await;
        }
        let len = grants[0].1.len();
        let shown = Cell::new(0);
        traced(&a, &b, 1, |_, _| {}, &|listener, msg| {
            if !listener && let Msg::LiveGrants { bytes } = msg {
                let ids: Vec<_> = bytes
                    .0
                    .chunks(len)
                    .map(|raw| deve_ledger::decode_frame(raw).unwrap().0.id)
                    .collect();
                // The one without an end, then those that end last.
                let latest = grants.iter().rev().map(|g| g.0);
                let want: Vec<_> = std::iter::once(grant(me, 1, 0).0).chain(latest).collect();
                assert_eq!(ids, want[..ids.len()]);
                shown.set(ids.len());
            }
            true
        })
        .await
        .unwrap();
        assert_eq!(shown.get(), 65536 / len);
        assert!(shown.get() < 201);
        a.close();
        b.close();
    })
}

#[test]
fn a_rejected_revocation_ends_nothing_and_is_not_offered() {
    run(async {
        let [a, b] = at_tip().await;
        let me = device(&a).public_key();
        let peer = device(&b).public_key();
        let (session, _) = a.session(EndPoint::Dialler, 7);
        let attempt = &session.follower.attempt;
        authority(&a).attach(attempt, peer).unwrap();
        // It names the peer's grant, which is not in its past.
        let (rev, wire) = revoke(grant(peer, 2, 0).0, grant(me, 1, 0).0);
        deliver(&a, wire).await;
        assert!(matches!(state(&a, rev), Some(State::Rejected(_))));
        assert_eq!(attempt.allowed(), Ok(()));
        drop(session);
        traced(&a, &b, 1, |_, _| {}, &|_, msg| {
            if let Msg::RootIds { slots } = msg {
                assert!(slots.iter().all(|s| s.id != rev));
            }
            true
        })
        .await
        .unwrap();
        assert_eq!(state(&b, rev), None);
        a.close();
        b.close();
    })
}

/// One end of a connection between two hosts.
fn end<'a>(
    host: &'a Host,
    key: &'a DeviceKey,
    link: Link,
    expected: Option<SignerKey>,
    trace: &'a dyn Fn(bool, &mut Msg) -> bool,
) -> Pin<Box<dyn Future<Output = Result<(), Abort>> + 'a>> {
    let contact = Contact {
        trace,
        key,
        expected,
        channel: Channel::Direct([1; 32]),
    };
    Box::pin(host.connect(link, contact, |_, _| {}))
}

/// A batch of grants waits for the engine. Its connection runs out of time,
/// or leaves. It is not stored, and holds the store until the writer let go.
#[test]
fn a_batch_that_waited_too_long_is_not_stored() {
    for leaves in [false, true] {
        run(async move {
            let a = Host::new(&[]);
            let b = Host::new(&[]);
            let (ka, kb) = (device(&a), device(&b));
            a.append(grant(ka.public_key(), 1, 0).1).await;
            let (id, bg) = grant(kb.public_key(), 2, 0);
            b.append(bg).await;
            let (release, wait) = std::sync::mpsc::channel();
            let (begin, begun) = tokio::sync::oneshot::channel();
            // The writer is busy, by a lease of another count than the queue's.
            let other = a.worker.port.attach(Lease::isolated());
            let busy = other.visit(&Default::default(), false, move |_| {
                begin.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(30)).unwrap();
                Ok(())
            });
            // Of two jobs in the queue either can be the first.
            begun.await.unwrap();
            let sent = Cell::new(false);
            let trace = |listener: bool, msg: &mut Msg| {
                sent.set(sent.get() || listener && matches!(msg, Msg::RootPart { .. }));
                true
            };
            let [x, y] = Link::pair();
            let mut dial = end(&a, &ka, x, Some(kb.public_key()), &trace);
            let mut listen = end(&b, &kb, y, None, &trace);
            let mut after = 0;
            while after < 2000 {
                poll_fn(|cx| {
                    assert!(dial.as_mut().poll(cx).is_pending());
                    assert!(listen.as_mut().poll(cx).is_pending());
                    Poll::Ready(())
                })
                .await;
                after += usize::from(sent.get());
                tokio::task::yield_now().await;
            }
            // Only the batch can hold the store now, if anything does.
            if leaves {
                drop(dial);
                assert!(!a.worker.queue.alone());
                release.send(()).unwrap();
                busy.await.unwrap();
            } else {
                // The writer comes to it before this end's own clock is asked.
                tokio::time::pause();
                tokio::time::advance(Duration::from_secs(31)).await;
                tokio::time::resume();
                release.send(()).unwrap();
                busy.await.unwrap();
                other
                    .visit(&Default::default(), false, |_| Ok(()))
                    .await
                    .unwrap();
                assert_eq!(dial.as_mut().await, Err(Abort::Timeout));
                drop(dial);
            }
            for _ in 0..20_000 {
                tokio::task::yield_now().await;
            }
            assert!(a.worker.queue.alone());
            assert_eq!(state(&a, id), None);
            drop(listen);
            a.close();
            b.close();
        })
    }
}

/// The second dial starts after `late` messages of the first one. The first
/// takes 14, and its two ends hand over at different moments.
#[test]
fn two_dials_at_once_leave_at_most_one_connection() {
    run(async {
        let [a, b] = at_tip().await;
        let (ka, kb) = (device(&a), device(&b));
        let mut hosts = [(&a, &ka), (&b, &kb)];
        hosts.sort_by_key(|h| h.1.public_key());
        for (late, smaller_first) in (0..=13).flat_map(|n| [(n, true), (n, false)]) {
            let sent = Cell::new(0);
            let count = |_: bool, _: &mut Msg| {
                sent.set(sent.get() + 1);
                true
            };
            let quiet = |_: bool, _: &mut Msg| true;
            let ([x, y], [z, w]) = (Link::pair(), Link::pair());
            let [one, two] = if smaller_first {
                hosts
            } else {
                [hosts[1], hosts[0]]
            };
            let mut ends = [
                end(one.0, one.1, x, Some(two.1.public_key()), &count),
                end(two.0, two.1, y, None, &count),
                end(two.0, two.1, z, Some(one.1.public_key()), &quiet),
                end(one.0, one.1, w, None, &quiet),
            ];
            let mut open = [true; 4];
            let mut settled = 0;
            let start = std::time::Instant::now();
            while settled < 500 && start.elapsed() < Duration::from_secs(30) {
                poll_fn(|cx| {
                    for (i, e) in ends.iter_mut().enumerate() {
                        if open[i] && (i < 2 || sent.get() >= late) {
                            open[i] = e.as_mut().poll(cx).is_pending();
                        }
                    }
                    Poll::Ready(())
                })
                .await;
                // One end can close later than the other: it may wait for the writer.
                let left = open[0] != open[1] || open[2] != open[3] || open[0] && open[2];
                settled = if left { 0 } else { settled + 1 };
                tokio::task::yield_now().await;
            }
            let case = format!("{late} {smaller_first}: {open:?}");
            assert!(open[0] == open[1] && open[2] == open[3], "{case}");
            // Both started before either handed over: the smaller key's wins.
            // In the last moment one end can take the new one while the other
            // keeps the old. Then both close, and the next dial is alone.
            assert!(open[0] != open[2] || late == 13 && !open[0], "{case}");
            assert!(late == 13 || open[0] == smaller_first, "{case}");
            // Work in a queue keeps the place of its connection, and six are all.
            drop(ends);
            while !(a.worker.queue.alone() && b.worker.queue.alone()) {
                tokio::task::yield_now().await;
            }
        }
        a.close();
        b.close();
    })
}
