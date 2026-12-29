use super::*;
use deve_ledger::State;
use deve_model::{IntentId, OpId, Payload, SignerKey, wire::sync::Abort};
mod wire;

fn device(h: &Host) -> DeviceKey {
    DeviceKey::open(&h.dir.path().join("device")).unwrap()
}
fn signed(op: deve_model::Op) -> (OpId, Vec<u8>) {
    let body = deve_ledger::encode(&op);
    (
        deve_ledger::op_id(&body),
        deve_ledger::encode_frame(&body, &deve_ledger::sign_op(&support::seed("R"), &body)),
    )
}
fn grant(key: SignerKey, n: u64, end: u64) -> (OpId, Vec<u8>) {
    let mut op = support::World::build().get("g1").op.clone();
    op.intent = IntentId::from_u64(n);
    let Payload::Grant(g) = &mut op.payload else {
        unreachable!()
    };
    g.grantee = key;
    g.lease_term = end;
    signed(op)
}
fn revoke(id: OpId, past: OpId) -> (OpId, Vec<u8>) {
    let mut op = support::World::build().get("rv1").op.clone();
    op.parents = [past].into();
    let Payload::Revocation(r) = &mut op.payload else {
        unreachable!()
    };
    r.grant = id;
    signed(op)
}
async fn deliver(h: &Host, data: Vec<u8>) {
    h.worker
        .queue
        .visit(&Default::default(), false, move |e| {
            e.deliver_product_slice(&[&data], Default::default(), &|| Some(1))?;
            Ok(())
        })
        .await
        .unwrap()
}

use super::super::resources::early::Contact;
use crate::device::sync::Channel;
use deve_model::wire::sync::Before as Msg;
use std::{future::poll_fn, task::Poll};
async fn meet(
    a: &Host,
    b: &Host,
    channel: u8,
    on_open: impl FnMut(bool, &Progress),
) -> Result<(), Abort> {
    traced(a, b, channel, on_open, &|_, _| true).await
}
async fn traced(
    a: &Host,
    b: &Host,
    channel: u8,
    on_open: impl FnMut(bool, &Progress),
    trace: &dyn Fn(bool, &mut Msg) -> bool,
) -> Result<(), Abort> {
    channels(
        a,
        b,
        [Channel::Direct([1; 32]), Channel::Direct([channel; 32])],
        on_open,
        trace,
    )
    .await
}
async fn channels(
    a: &Host,
    b: &Host,
    channels: [Channel<'_>; 2],
    on_open: impl FnMut(bool, &Progress),
    trace: &dyn Fn(bool, &mut Msg) -> bool,
) -> Result<(), Abort> {
    exchange(a, b, device(b).public_key(), channels, on_open, trace).await
}
async fn exchange(
    a: &Host,
    b: &Host,
    pin: SignerKey,
    [local, remote]: [Channel<'_>; 2],
    mut on_open: impl FnMut(bool, &Progress),
    trace: &dyn Fn(bool, &mut Msg) -> bool,
) -> Result<(), Abort> {
    let [x, y] = Link::pair();
    let ka = device(a);
    let kb = device(b);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut first = std::pin::pin!(a.worker.sync.as_ref().unwrap().connect(
        a.worker.queue.clone(),
        x,
        Contact {
            trace,
            key: &ka,
            expected: Some(pin),
            channel: local
        },
        a.retry.clone(),
        move |out, p| {
            let _ = tx.send((out, p.clone()));
        }
    ));
    let mut second = std::pin::pin!(b.worker.sync.as_ref().unwrap().connect(
        b.worker.queue.clone(),
        y,
        Contact {
            trace,
            key: &kb,
            expected: None,
            channel: remote
        },
        b.retry.clone(),
        |_, _| {}
    ));
    let mut messages = 0;
    let mut done = [false; 2];
    poll_fn(|cx| {
        if let Poll::Ready(r) = first.as_mut().poll(cx) {
            return Poll::Ready(r);
        }
        if let Poll::Ready(r) = second.as_mut().poll(cx) {
            return Poll::Ready(r);
        }
        while let Poll::Ready(Some((out, p))) = rx.poll_recv(cx) {
            messages += 1;
            assert!(messages <= 64);
            on_open(out, &p);
            done[out as usize] |= p.covered.is_some();
            if done == [true, true] {
                return Poll::Ready(Ok(()));
            }
        }
        Poll::Pending
    })
    .await
}

fn state(h: &Host, id: OpId) -> Option<State> {
    h.reader.at_cut(|v| v.record_state(id)).unwrap()
}

#[test]
fn disclosure_table() {
    use deve_model::wire::{
        Bytes,
        sync::{Slot, Verdict},
    };
    use sha2::{Digest, Sha256};
    run(async {
        for level in 0..3 {
            let a = Host::new(&[]);
            let b = Host::new(&[]);
            let (aid, ag) = grant(device(&a).public_key(), 1, 0);
            let (bid, bg) = grant(device(&b).public_key(), 2, 0);
            let (rid, rev) = revoke(aid, aid);
            for side in [&a, &b] {
                side.append(bg.clone()).await;
                if level > 0 {
                    side.append(ag.clone()).await
                }
            }
            if level == 1 {
                b.append(rev.clone()).await
            }
            let log = RefCell::new(Vec::new());
            let r = traced(&a, &b, 1, |_, _| assert_eq!(level, 2), &|listener, m| {
                if listener {
                    log.borrow_mut().push(m.clone())
                }
                true
            })
            .await;
            assert_eq!(r.is_ok(), level == 2);
            let sent = log.into_inner();
            assert!(
                matches!(sent.as_slice(),[Msg::Challenge{key,..},Msg::ListenProof{..},..] if *key==device(&b).public_key())
            );
            let mut want = vec![];
            if level > 0 {
                let slot = |id, frame: &Vec<u8>| Slot {
                    id,
                    length: frame.len() as u32,
                    received: Some(1),
                };
                let mut slots = vec![slot(aid, &ag)];
                if level == 2 {
                    want.push(Msg::LiveGrants { bytes: Bytes(bg) });
                    slots.push(slot(bid, &grant(device(&b).public_key(), 2, 0).1));
                    slots.sort_by_key(|s| s.id);
                } else {
                    slots.insert(0, slot(rid, &rev));
                }
                let mut hash = Sha256::new();
                let mut keys = [slots[0].id, slots[1].id];
                keys.sort();
                for id in keys {
                    hash.update(id.0)
                }
                want.push(Msg::RootDigest {
                    digest: hash.finalize().into(),
                    count: 2,
                    revocations: u64::from(level == 1),
                });
                want.push(Msg::RootIds { slots });
                if level == 1 {
                    want.push(Msg::RootPart { bytes: Bytes(rev) });
                    assert_eq!(state(&a, rid), Some(State::Admitted));
                }
                want.push(Msg::RootWant {
                    mask: Bytes(vec![0]),
                });
                want.push(Msg::Decision {
                    verdict: if level == 2 {
                        Verdict::Yes
                    } else {
                        Verdict::NoPeerGrant
                    },
                });
            }
            assert_eq!(sent[2..], want);
            a.close();
            b.close()
        }
    })
}

#[test]
fn refused_batch_still_accepts_the_missing_grant() {
    use deve_model::wire::sync::Verdict;
    run(async {
        let a = Host::new(&[]);
        let b = Host::new(&[]);
        let me = device(&a).public_key();
        let peer = device(&b).public_key();
        for h in [&a, &b] {
            h.append(grant(me, 1, 0).1).await;
            h.append(grant(peer, 2, 0).1).await;
        }
        // One waiting withdrawal and one batch of the largest legal size.
        let (missing, g) = grant(support::key("D1"), 3, 0);
        let (rev, r) = revoke(missing, missing);
        deliver(&a, r).await;
        assert_eq!(state(&a, rev), Some(State::Parked));
        let auth = a.worker.sync.as_ref().unwrap().authority.as_ref().unwrap();
        let session = a.session(EndPoint::Dialler, 7).0;
        auth.attach(&session.follower.attempt, peer).unwrap();
        assert!(!auth.room(4 << 20));
        assert!(session.follower.attempt.cancelled());
        drop(session);
        // An unrelated transition cannot lift the refusal. The two ends
        // exchange root operations, but step 4 still says Full.
        b.append(grant(support::key("D2"), 4, 0).1).await;
        let full = std::cell::Cell::new(false);
        assert_eq!(
            traced(&a, &b, 1, |_, _| panic!(), &|listener, m| {
                if !listener
                    && matches!(
                        m,
                        Msg::Decision {
                            verdict: Verdict::Full
                        }
                    )
                {
                    full.set(true);
                }
                true
            })
            .await,
            Err(Abort::Authority)
        );
        assert!(full.get());
        b.append(g).await;
        meet(&a, &b, 1, |_, _| {}).await.unwrap();
        assert_eq!(state(&a, rev), Some(State::Admitted));
        a.close();
        b.close()
    })
}
#[test]
fn breaks_and_one_commit() {
    run(async {
        for stop in 0..=18 {
            let a = Host::new(&[]);
            let b = Host::new(&[]);
            let (id, ag) = grant(device(&a).public_key(), 11, 0);
            let (other, bg) = grant(device(&b).public_key(), 12, 0);
            let (third, g) = grant(support::key("D1"), 13, 0);
            a.append(ag).await;
            b.append(bg).await;
            b.append(g).await;
            let sent = std::cell::Cell::new(0);
            let result = traced(&a, &b, 1, |_, _| {}, &|_, _| {
                let n = sent.get();
                sent.set(n + 1);
                n < stop
            })
            .await;
            // Fence a possible last in-flight batch.
            a.worker
                .queue
                .visit(&Default::default(), false, |_| Ok(()))
                .await
                .unwrap();
            let (x, y) = a
                .reader
                .at_cut(|c| Ok((c.record_state(other)?, c.record_state(third)?)))
                .unwrap();
            assert_eq!(x, y);
            assert_eq!(*a.worker.queue.tip.borrow(), 1 + u64::from(x.is_some()));
            if result.is_ok() {
                assert_eq!(state(&b, id), Some(State::Admitted))
            } else {
                meet(&a, &b, 1, |_, _| {}).await.unwrap()
            }
            a.close();
            b.close()
        }
    })
}

#[test]
fn one_ticket_across_batches() {
    run(async {
        let a = Host::new(&[]);
        let b = Host::new(&[]);
        a.append(grant(device(&a).public_key(), 1, 0).1).await;
        b.append(grant(device(&b).public_key(), 2, 0).1).await;
        b.worker
            .queue
            .visit(&Default::default(), true, |e| {
                let mut op = support::World::build().get("g1").op.clone();
                op.parents = (1..=5).map(|n| OpId([n; 32])).collect();
                let raw: Vec<_> = (10..266)
                    .map(|n| {
                        op.intent = IntentId::from_u64(n);
                        signed(op.clone()).1
                    })
                    .collect();
                assert!(raw[0].len() * 255 > 65536);
                let frames: Vec<_> = raw.iter().map(Vec::as_slice).collect();
                let limits = deve_ledger::store::DeliverySliceLimits {
                    time: Duration::MAX,
                    ..Default::default()
                };
                assert_eq!(
                    e.deliver_product_slice(&frames, limits, &|| Some(1))?
                        .consumed,
                    256
                );
                Ok(())
            })
            .await
            .unwrap();
        use super::super::resources::rights::CHECKED;
        CHECKED.set(0);
        let (session, _) = a.session(EndPoint::Dialler, 7);
        let waiter = RefCell::new(None);
        let wants = std::cell::Cell::new(0);
        let stop = |listener: bool, msg: &mut Msg| {
            if !listener && matches!(msg, Msg::RootWant { .. }) {
                wants.set(wants.get() + 1);
                let mut w = waiter.borrow_mut();
                let t = w.get_or_insert_with(|| session.follower.ticket(65537, false).unwrap());
                assert!(t.queued(), "lost both places at want {}", wants.get());
                return wants.get() < 2;
            }
            true
        };
        assert_eq!(traced(&a, &b, 1, |_, _| {}, &stop).await, Err(Abort::Reset));
        assert_eq!(wants.get(), 2);
        // Two pages, 256 parts, no intervening publication at the sender.
        assert!(
            CHECKED.get() <= 257,
            "{} repeated slot checks",
            CHECKED.get()
        );
        assert!(!waiter.into_inner().unwrap().queued());
        drop(session);
        a.close();
        b.close()
    })
}

#[test]
fn reverse_waiters() {
    run(async {
        for reverse in [true, false] {
            let h = Host::new(&[]);
            let key = support::key("D1");
            let (id, g) = grant(key, 9, 0);
            let (rev, r) = revoke(id, id);
            h.append(grant(device(&h).public_key(), 8, 0).1).await;
            let (first, second) = if reverse { (r, g) } else { (g, r) };
            deliver(&h, first).await;
            if reverse {
                assert_eq!(state(&h, rev), Some(State::Parked))
            }
            let Host {
                worker,
                reader,
                dir,
                ..
            } = h;
            drop(reader);
            worker.shutdown().unwrap();
            let h = Host::at(&[], None, Some(dir.path().to_path_buf()), None);
            deliver(&h, second).await;
            assert_eq!(state(&h, rev), Some(State::Admitted));
            let (s, _) = h.session(EndPoint::Dialler, 7);
            assert!(
                h.worker
                    .sync
                    .as_ref()
                    .unwrap()
                    .authority
                    .as_ref()
                    .unwrap()
                    .attach(&s.follower.attempt, key)
                    .is_err()
            );
            drop(s);
            h.close()
        }
    })
}

#[test]
fn queued_loss_and_started_slice() {
    run(async {
        let h = Host::new(&[]);
        let key = support::key("D1");
        let (id, g) = grant(key, 5, 0);
        h.append(grant(device(&h).public_key(), 6, 0).1).await;
        h.append(g).await;
        let (s, _) = h.session(EndPoint::Dialler, 7);
        let a = &s.follower.attempt;
        h.worker
            .sync
            .as_ref()
            .unwrap()
            .authority
            .as_ref()
            .unwrap()
            .attach(a, key)
            .unwrap();
        let (release, wait) = std::sync::mpsc::channel();
        let (begin, begun) = tokio::sync::oneshot::channel();
        let (rev, r) = revoke(id, id);
        let first = h.worker.queue.visit(a, false, move |e| {
            begin.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
            e.deliver_product_slice(&[&r], Default::default(), &|| Some(42))?;
            Ok(())
        });
        begun.await.unwrap();
        let second =
            h.worker
                .queue
                .visit(a, true, |_| -> Result<(), deve_ledger::store::StoreError> {
                    panic!("queued work ran")
                });
        release.send(()).unwrap();
        assert!(first.await.is_err());
        assert!(second.await.is_err());
        assert_eq!(state(&h, rev), Some(State::Admitted));
        drop(s);
        h.close()
    })
}
#[test]
fn clock_renewal_and_idle() {
    use std::sync::atomic::{AtomicU64, Ordering};
    run(async {
        let now = Arc::new(AtomicU64::new(41));
        let tick = now.clone();
        let a = Host::timed(
            &[],
            None,
            None,
            None,
            Default::default(),
            Arc::new(move || Some(tick.load(Ordering::Acquire))),
        );
        let b = Host::new(&[]);
        let me = device(&a).public_key();
        let peer = device(&b).public_key();
        let (id, own) = grant(me, 1, 43);
        let (_, remote) = grant(peer, 2, 0);
        for h in [&a, &b] {
            h.append(own.clone()).await;
            h.append(remote.clone()).await;
        }
        let (session, _) = a.session(EndPoint::Dialler, 3);
        let attempt = &session.follower.attempt;
        let auth = a.worker.sync.as_ref().unwrap().authority.as_ref().unwrap();
        auth.attach(attempt, peer).unwrap();
        let (_, replacement) = grant(me, 3, 45);
        a.append(replacement).await;
        a.append(revoke(id, id).1).await;
        assert!(auth.begin_dial());
        now.store(43, Ordering::Release);
        assert!(attempt.allowed().is_ok());
        now.store(45, Ordering::Release);
        assert!(attempt.allowed().is_err());
        now.store(42, Ordering::Release);
        assert!(attempt.allowed().is_err());
        assert!(!auth.begin_dial());
        a.append(grant(me, 4, 0).1).await;
        assert!(auth.begin_dial());
        drop(session);
        a.close();
        b.close()
    })
}
#[test]
fn root_deadline_and_idle_loss() {
    use std::sync::atomic::{AtomicU64, Ordering};
    run(async {
        for stall in [true, false] {
            let now = Arc::new(AtomicU64::new(42));
            let tick = now.clone();
            let a = Host::timed(
                &[],
                None,
                None,
                None,
                Default::default(),
                Arc::new(move || Some(tick.load(Ordering::Acquire))),
            );
            let b = Host::new(&[]);
            let ka = device(&a);
            let kb = device(&b);
            let (id, g) = grant(kb.public_key(), 100, 50);
            a.append(grant(ka.public_key(), 101, 0).1).await;
            b.append(g).await;
            {
                let [x, y] = Link::pair();
                let gate = y.1.clone();
                let blocked = std::cell::Cell::new(false);
                let stop = |_: bool, m: &mut Msg| {
                    if stall && matches!(m, Msg::RootPart { .. }) {
                        gate.set(0, false);
                        blocked.set(true)
                    }
                    true
                };
                let done = Rc::new(std::cell::Cell::new(0u8));
                let status = done.clone();
                let mut dial = std::pin::pin!(a.worker.sync.as_ref().unwrap().connect(
                    a.worker.queue.clone(),
                    x,
                    Contact {
                        key: &ka,
                        expected: Some(kb.public_key()),
                        channel: Channel::Direct([1; 32]),
                        trace: &|_, _| true
                    },
                    a.retry.clone(),
                    move |out, p| if p.covered.is_some() {
                        status.set(status.get() | 1 << u8::from(out))
                    }
                ));
                let mut listen = std::pin::pin!(b.worker.sync.as_ref().unwrap().connect(
                    b.worker.queue.clone(),
                    y,
                    Contact {
                        key: &kb,
                        expected: None,
                        channel: Channel::Direct([1; 32]),
                        trace: &stop
                    },
                    b.retry.clone(),
                    |_, _| {}
                ));
                let mut polls = 0;
                poll_fn(|cx| {
                    polls += 1;
                    assert!(polls < 10000);
                    assert!(dial.as_mut().poll(cx).is_pending());
                    assert!(listen.as_mut().poll(cx).is_pending());
                    if blocked.get() || done.get() == 3 {
                        Poll::Ready(())
                    } else {
                        Poll::Pending
                    }
                })
                .await;
                tokio::time::pause();
                now.store(50, Ordering::Release);
                tokio::time::advance(Duration::from_secs(if stall { 31 } else { 1 })).await;
                if stall {
                    assert_eq!(dial.as_mut().await, Err(Abort::Timeout));
                    assert_eq!(state(&a, id), None);
                } else {
                    assert_eq!(dial.as_mut().await, Err(Abort::Authority));
                    assert_eq!(state(&a, id), Some(State::Admitted));
                }
                tokio::time::resume()
            }
            a.close();
            b.close()
        }
    })
}

#[test]
fn proof_timeout() {
    run(async {
        let h = Host::new(&[]);
        let k = device(&h);
        let [x, _other] = Link::pair();
        tokio::time::pause();
        let mut proof = std::pin::pin!(h.worker.sync.as_ref().unwrap().connect(
            h.worker.queue.clone(),
            x,
            Contact {
                key: &k,
                expected: None,
                channel: Channel::Direct([0; 32]),
                trace: &|_, _| true
            },
            h.retry.clone(),
            |_, _| {}
        ));
        poll_fn(|cx| {
            assert!(proof.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        tokio::time::advance(Duration::from_secs(5)).await;
        assert_eq!(proof.as_mut().await, Err(Abort::Timeout));
        tokio::time::resume();
    })
}

#[test]
fn kill_root_batch() {
    use deve_ledger::store::{Point, with_point_observer};
    use std::{
        io::{BufRead, Write},
        process::{Command, Stdio},
        sync::atomic::{AtomicBool, Ordering},
    };
    const CHILD: &str = "DEVE_MEMBERSHIP_KILL";
    if let Some(path) = std::env::var_os(CHILD) {
        run(async {
            let stage = std::env::var("DEVE_MEMBERSHIP_STAGE").unwrap();
            let armed = Arc::new(AtomicBool::new(false));
            let flag = armed.clone();
            let scope: crate::host::EngineScope = Box::new(move |run| {
                with_point_observer(
                    move |point, _| {
                        if flag.load(Ordering::Acquire) && format!("{point:?}") == stage {
                            println!("barrier");
                            io::stdout().flush().unwrap();
                            std::thread::park_timeout(Duration::from_secs(30));
                            panic!("missed kill")
                        }
                    },
                    run,
                )
            });
            let a = Host::at(&[], None, Some(path.clone().into()), Some(scope));
            let b = Host::new(&[]);
            let ka = DeviceKey::open(&std::path::Path::new(&path).join("device")).unwrap();
            let kb = device(&b);
            a.append(grant(ka.public_key(), 10, 0).1).await;
            b.append(grant(kb.public_key(), 11, 0).1).await;
            let (id, g) = grant(support::key("D1"), 12, 0);
            b.append(g).await;
            b.append(revoke(id, id).1).await;
            armed.store(true, Ordering::Release);
            let [x, y] = Link::pair();
            let mut first = std::pin::pin!(a.worker.sync.as_ref().unwrap().connect(
                a.worker.queue.clone(),
                x,
                Contact {
                    key: &ka,
                    expected: Some(kb.public_key()),
                    channel: Channel::Direct([1; 32]),
                    trace: &|_, _| true
                },
                a.retry.clone(),
                |_, _| {}
            ));
            let mut second = std::pin::pin!(b.worker.sync.as_ref().unwrap().connect(
                b.worker.queue.clone(),
                y,
                Contact {
                    key: &kb,
                    expected: None,
                    channel: Channel::Direct([1; 32]),
                    trace: &|_, _| true
                },
                b.retry.clone(),
                |_, _| {}
            ));
            poll_fn(|cx| {
                assert!(first.as_mut().poll(cx).is_pending());
                assert!(second.as_mut().poll(cx).is_pending());
                Poll::<()>::Pending
            })
            .await
        });
        panic!("no barrier")
    }
    for stage in [
        Point::DeliveryRowAfter,
        Point::FixpointAfter,
        Point::CommitBefore,
        Point::SyncDataBefore,
        Point::SyncDataAfter,
        Point::CommitAfter,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "host::sync::harness::membership::kill_root_batch",
                "--nocapture",
            ])
            .env(CHILD, dir.path())
            .env("DEVE_MEMBERSHIP_STAGE", format!("{stage:?}"))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let reached = io::BufReader::new(child.stdout.take().unwrap())
            .lines()
            .take(16)
            .any(|s| s.unwrap().ends_with("barrier"));
        if reached {
            child.kill().unwrap()
        }
        child.wait().unwrap();
        assert!(reached, "{stage:?}");
        let h = Host::at(&[], None, Some(dir.path().into()), None);
        let id = grant(support::key("D1"), 12, 0).0;
        let rev = revoke(id, id).0;
        assert_eq!(state(&h, id), state(&h, rev));
        if stage == Point::CommitAfter {
            assert_eq!(state(&h, id), Some(State::Admitted))
        }
        if matches!(stage, Point::CommitBefore | Point::FixpointAfter) {
            assert_eq!(state(&h, id), None)
        }
        h.close()
    }
}
#[test]
fn meetings_against_sets() {
    use std::collections::BTreeSet;
    run(async {
        let mut hosts = [Host::new(&[]), Host::new(&[]), Host::new(&[])];
        let keys = hosts.each_ref().map(|h| device(h).public_key());
        let mut local: [BTreeSet<OpId>; 3] = Default::default();
        let mut grants = vec![];
        let mut revs = vec![];
        for (i, key) in keys.into_iter().enumerate() {
            let (id, g) = grant(key, 300 + i as u64, 0);
            grants.push((i, id));
            for (j, h) in hosts.iter().enumerate() {
                h.append(g.clone()).await;
                local[j].insert(id);
            }
        }
        let base = local[0].clone();
        let mut seed = 43u64;
        for n in 0..36 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let i = (seed >> 32) as usize % 3;
            let j = (i + 1 + ((seed >> 19) as usize & 1)) % 3;
            if n == 18 {
                // Restore the initial cut under the same device identity.
                let dir = tempfile::tempdir().unwrap();
                let dest = dir.path().join("device");
                std::fs::create_dir(&dest).unwrap();
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o700)).unwrap();
                std::fs::copy(
                    hosts[i].dir.path().join("device/device.key"),
                    dest.join("device.key"),
                )
                .unwrap();
                let mut restored = Host::at(&[], None, Some(dir.path().into()), None);
                restored.dir = dir;
                std::mem::replace(&mut hosts[i], restored).close();
                for (k, key) in keys.into_iter().enumerate() {
                    hosts[i].append(grant(key, 300 + k as u64, 0).1).await
                }
                local[i] = base.clone();
            }
            if seed & 1 == 0 {
                let (id, g) = grant(keys[i], 500 + n, 0);
                hosts[i].append(g).await;
                grants.push((i, id));
                local[i].insert(id);
            } else if let Some(&(_, id)) = grants
                .iter()
                .rev()
                .find(|(k, id)| *k == j && local[i].contains(id))
            {
                let (rid, r) = revoke(id, id);
                if local[i].insert(rid) {
                    hosts[i].append(r).await;
                    revs.push((id, rid))
                }
            }
            let live = |set: &BTreeSet<OpId>, k| {
                grants.iter().any(|&(owner, id)| {
                    owner == k
                        && set.contains(&id)
                        && !revs.iter().any(|&(g, r)| g == id && set.contains(&r))
                })
            };
            let union = local[i].union(&local[j]).copied().collect();
            let fresh = |a: usize, b: usize| {
                grants
                    .iter()
                    .filter(|&&(k, id)| {
                        k == a
                            && local[a].contains(&id)
                            && !local[b].contains(&id)
                            && !revs.iter().any(|&(g, r)| g == id && local[a].contains(&r))
                    })
                    .count()
            };
            let budget = fresh(i, j) <= 1 && fresh(j, i) <= 1;
            let must_open = budget
                && live(&local[i], i)
                && live(&local[j], j)
                && live(&union, i)
                && live(&union, j);
            let cut = if seed.is_multiple_of(5) {
                (seed >> 24) % 14
            } else {
                u64::MAX
            };
            let sent = std::cell::Cell::new(0);
            let result = traced(&hosts[i], &hosts[j], 1, |_, _| {}, &|_, _| {
                sent.set(sent.get() + 1);
                sent.get() <= cut
            })
            .await;
            if sent.get() <= cut && must_open {
                assert!(result.is_ok(), "meeting {n}: {result:?}")
            }
            for k in [i, j] {
                hosts[k]
                    .worker
                    .queue
                    .visit(&Default::default(), false, |_| Ok(()))
                    .await
                    .unwrap();
                for &id in &union {
                    if state(&hosts[k], id) == Some(State::Admitted) {
                        local[k].insert(id);
                    }
                }
                if result.is_ok() {
                    assert!(live(&local[k], i) && live(&local[k], j));
                    assert_eq!(local[k], union);
                }
            }
        }
        for h in hosts {
            h.close()
        }
    })
}
#[test]
fn publication_before_tip() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::task::{Context, Wake, Waker};
    struct AtTip(Arc<crate::host::engine::turns::Attempt>, AtomicBool);
    impl Wake for AtTip {
        fn wake(self: Arc<Self>) {
            self.1.store(self.0.cancelled(), Ordering::Release)
        }
    }
    run(async {
        let h = Host::new(&[]);
        let peer = support::key("D1");
        let (id, g) = grant(peer, 1, 0);
        h.append(g).await;
        h.append(grant(device(&h).public_key(), 2, 0).1).await;
        let (s, _) = h.session(EndPoint::Dialler, 4);
        let attempt = &s.follower.attempt;
        h.worker
            .sync
            .as_ref()
            .unwrap()
            .authority
            .as_ref()
            .unwrap()
            .attach(attempt, peer)
            .unwrap();
        let probe = Arc::new(AtTip(attempt.clone(), AtomicBool::new(false)));
        let wake = Waker::from(probe.clone());
        let mut tip = h.worker.queue.tip.clone();
        tip.borrow_and_update();
        let mut changed = std::pin::pin!(tip.changed());
        assert!(
            changed
                .as_mut()
                .poll(&mut Context::from_waker(&wake))
                .is_pending()
        );
        h.append(revoke(id, id).1).await;
        assert!(probe.1.load(Ordering::Acquire));
        drop(s);
        h.close()
    })
}

#[test]
fn fresh_check_budget() {
    run(async {
        let a = Host::new(&[]);
        let b = Host::new(&[]);
        let key = device(&a).public_key();
        let (_, first) = grant(key, 1, 0);
        a.append(first.clone()).await;
        a.append(grant(key, 2, 0).1).await;
        b.append(grant(device(&b).public_key(), 3, 0).1).await;
        assert_eq!(meet(&a, &b, 1, |_, _| panic!()).await, Err(Abort::Limit));
        b.append(first).await;
        meet(&a, &b, 1, |_, _| {}).await.unwrap();
        a.close();
        b.close()
    })
}
#[test]
fn renewed_apart() {
    run(async {
        let a = Host::new(&[]);
        let b = Host::new(&[]);
        for (i, h) in [&a, &b].into_iter().enumerate() {
            let key = device(h).public_key();
            let (id, old) = grant(key, 100 + i as u64, 0);
            for side in [&a, &b] {
                side.append(old.clone()).await;
                side.append(revoke(id, id).1).await;
            }
            h.append(grant(key, 200 + i as u64, 0).1).await;
        }
        assert!(meet(&a, &b, 2, |_, _| panic!()).await.is_err());
        let before = *a.worker.queue.tip.borrow();
        meet(&a, &b, 1, |_, _| {}).await.unwrap();
        assert!(*a.worker.queue.tip.borrow() > before);
        assert_eq!(*a.worker.queue.tip.borrow(), *b.worker.queue.tip.borrow());
        a.close();
        b.close()
    })
}

#[test]
fn full_pool_still_takes_root() {
    use deve_ledger::store::{PeerFrame, Pending};
    run(async {
        let h = Host::new(&[]);
        let peer = support::key("D1");
        let (id, g) = grant(peer, 2, 0);
        h.append(grant(device(&h).public_key(), 1, 0).1).await;
        h.append(g).await;
        let (s, _) = h.session(EndPoint::Dialler, 1);
        let attempt = &s.follower.attempt;
        let auth = h.worker.sync.as_ref().unwrap().authority.as_ref().unwrap();
        auth.attach(attempt, peer).unwrap();
        let (rev, r) = revoke(id, OpId([111; 32]));
        let check = attempt.clone();
        let answer = h.worker.queue.visit(attempt, true, move |e| {
            let world = support::World::build();
            let ordinary = frame(world.get("t0"));
            let raw = [r.as_slice(), ordinary.as_slice()].map(|wire| PeerFrame {
                wire,
                received: Some(0),
            });
            let (cap, frames) = check.intake_limits(&raw, Pending::default()).unwrap();
            assert_eq!(frames, 1);
            let answer = e.deliver_peer_slice(
                &raw,
                cap,
                deve_ledger::store::DeliverySliceLimits {
                    frames,
                    ..Default::default()
                },
            )?;
            assert_eq!(answer.consumed, 1);
            Ok(())
        });
        assert!(answer.await.is_err());
        assert_eq!(state(&h, rev), Some(State::Parked));
        assert_eq!(
            h.reader.at_cut(|cut| cut.original_received(rev)).unwrap(),
            Some(0)
        );
        assert!(attempt.cancelled());
        drop(s);
        h.close()
    })
}

#[test]
fn cloned_key_closes_before_dial_proof() {
    run(async {
        let h = Host::new(&[]);
        let log = RefCell::new(Vec::new());
        let result = traced(&h, &h, 1, |_, _| panic!(), &|_, m| {
            log.borrow_mut().push(m.clone());
            true
        })
        .await;
        assert_eq!(result, Err(Abort::Authority));
        assert!(matches!(log.borrow().as_slice(), [Msg::Challenge { .. }]));
        h.close()
    })
}
#[test]
fn waiting_withdrawal() {
    run(async {
        let h = Host::new(&[]);
        let me = device(&h).public_key();
        let peer = support::key("D1");
        let (id, data) = grant(peer, 2, 0);
        h.append(grant(me, 1, 0).1).await;
        h.append(data).await;
        let (s, _) = h.session(EndPoint::Dialler, 1);
        let a = &s.follower.attempt;
        let auth = h.worker.sync.as_ref().unwrap().authority.as_ref().unwrap();
        auth.attach(a, peer).unwrap();
        assert!(a.allowed().is_ok());
        let tip = *h.worker.queue.tip.borrow();
        let (rev, data) = revoke(id, OpId([77; 32]));
        let mut bad = data.clone();
        bad[10] ^= 1;
        deliver(&h, bad).await;
        assert!(a.allowed().is_ok());
        deliver(&h, data).await;
        assert_eq!(
            h.reader.at_cut(|v| v.record_state(rev)).unwrap(),
            Some(State::Parked)
        );
        assert_eq!(*h.worker.queue.tip.borrow(), tip);
        assert!(a.cancelled());
        assert_eq!(a.allowed(), Err(Abort::Authority));
        drop(s);
        h.close()
    })
}

#[test]
fn both_ends_see_busy_before_hello() {
    run(async {
        let a = Host::new(&[]);
        let b = Host::new(&[]);
        let ka = device(&a);
        let kb = device(&b);
        for h in [&a, &b] {
            h.append(grant(ka.public_key(), 1, 0).1).await;
            h.append(grant(kb.public_key(), 2, 0).1).await;
        }
        for exhausted in [&a, &b] {
            let _active: Vec<_> = (0..6)
                .map(|n| exhausted.session(EndPoint::Dialler, n))
                .collect();
            let [x, y] = Link::pair();
            let mut left = std::pin::pin!(a.worker.sync.as_ref().unwrap().connect(
                a.worker.queue.clone(),
                x,
                Contact {
                    trace: &|_, _| true,
                    key: &ka,
                    expected: Some(kb.public_key()),
                    channel: Channel::Direct([1; 32])
                },
                a.retry.clone(),
                |_, _| panic!()
            ));
            let mut right = std::pin::pin!(b.worker.sync.as_ref().unwrap().connect(
                b.worker.queue.clone(),
                y,
                Contact {
                    trace: &|_, _| true,
                    key: &kb,
                    expected: None,
                    channel: Channel::Direct([1; 32])
                },
                b.retry.clone(),
                |_, _| panic!()
            ));
            let mut ends = [None, None];
            poll_fn(|cx| {
                if ends[0].is_none()
                    && let Poll::Ready(r) = left.as_mut().poll(cx)
                {
                    ends[0] = Some(r);
                }
                if ends[1].is_none()
                    && let Poll::Ready(r) = right.as_mut().poll(cx)
                {
                    ends[1] = Some(r);
                }
                if ends.iter().all(Option::is_some) {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            assert_eq!(ends, [Some(Err(Abort::Busy)), Some(Err(Abort::Busy))]);
        }
        a.close();
        b.close()
    })
}

fn authority(h: &Host) -> &Arc<super::super::resources::Authority> {
    h.worker.sync.as_ref().unwrap().authority.as_ref().unwrap()
}
async fn at_tip() -> [Host; 2] {
    let a = Host::new(&[]);
    let b = Host::new(&[]);
    let (_, left) = grant(device(&a).public_key(), 1, 0);
    let (_, right) = grant(device(&b).public_key(), 2, 0);
    for h in [&a, &b] {
        h.append(left.clone()).await;
        h.append(right.clone()).await;
    }
    [a, b]
}

#[test]
fn proof_callbacks_run_outside_publication() {
    run(async {
        let [a, b] = at_tip().await;
        let origin = || Channel::Origin("https://a.test");
        channels(&a, &b, [origin(), origin()], |_, _| {}, &|listener, _| {
            authority(if listener { &b } else { &a }).check_callback();
            true
        })
        .await
        .unwrap();
        for remote in [Channel::Origin("https://b.test"), Channel::Direct([1; 32])] {
            assert_eq!(
                channels(&a, &b, [origin(), remote], |_, _| panic!(), &|_, _| true).await,
                Err(Abort::Authority)
            );
        }
        a.close();
        b.close();
    })
}
#[test]
fn open_io_runs_outside_publication() {
    run(async {
        let [a, b] = at_tip().await;
        {
            let (x, mut reports) = a.session(EndPoint::Dialler, 2);
            let (y, _) = b.session(EndPoint::Acceptor, 2);
            let [mut tx, rx] = Link::pair();
            authority(&a)
                .attach(&x.follower.attempt, device(&b).public_key())
                .unwrap();
            tx.1.2 = Some(authority(&a).clone());
            let mut left = std::pin::pin!(x.run(tx));
            let mut right = std::pin::pin!(y.run(rx));
            let mut done = std::pin::pin!(observation(&mut reports, true, 2));
            poll_fn(|cx| {
                assert!(left.as_mut().poll(cx).is_pending());
                assert!(right.as_mut().poll(cx).is_pending());
                done.as_mut().poll(cx)
            })
            .await;
        }
        a.close();
        b.close();
    })
}
#[test]
fn waiting_text_only_costs_its_header() {
    let h = Host::new(&["t0"]);
    let w = support::World::build();
    assert!(state(&h, w.id("t0")).unwrap().is_pending());
    Reader::take_sync_row_reads();
    let auth = authority(&h);
    auth.changed();
    auth.publish().unwrap();
    // One pending index entry and its primary row. No frame read.
    assert_eq!(Reader::take_sync_row_reads(), 2);
    h.close();
}
