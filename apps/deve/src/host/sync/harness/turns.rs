use super::*;
use deve_core::sync::{Block, Error, MemoryShare, Spill, Tape};
use std::sync::Mutex;
use tokio::sync::oneshot;

type Barrier = (
    oneshot::Sender<std::thread::ThreadId>,
    std::sync::mpsc::Receiver<()>,
);
#[derive(Clone)]
struct Slow(Arc<Mutex<Option<Barrier>>>);
struct Run(Slow, Vec<Block>);
impl Spill for Slow {
    fn open(&self) -> Result<Box<dyn Tape>, Error> {
        Ok(Box::new(Run(self.clone(), Vec::new())))
    }
}
impl Tape for Run {
    fn read(&self, i: usize) -> Result<Block, Error> {
        Ok(self.1[i])
    }
    fn append(&mut self, block: &Block) -> Result<(), Error> {
        if self.1.len() == 1 {
            let gate = self.0.0.lock().unwrap().take();
            if let Some((started, release)) = gate {
                started.send(std::thread::current().id()).unwrap();
                release
                    .recv_timeout(Duration::from_secs(10))
                    .map_err(|_| Error::Reset)?;
            }
        }
        self.1.push(*block);
        Ok(())
    }
}

#[test]
fn stalled_merge_leaves_ping_and_other_follower_live() {
    run(async {
        let a = Host::new(&["g1", "c0", "t0"]);
        let b = Host::new(&[]);
        let (mut x, mut left) = a.session(EndPoint::Dialler, 1);
        let (y, _) = b.session(EndPoint::Acceptor, 1);
        let (started, blocked) = oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        x.witness_pool = Some(
            MemoryShare::new(0)
                .follower(1 << 24, Slow(Arc::new(Mutex::new(Some((started, wait)))))),
        );
        let [tx, rx] = Link::pair();
        let writes = tx.1.clone();
        let first = start(x, tx, false);
        let second = start(y, rx, true);
        assert_ne!(blocked.await.unwrap(), std::thread::current().id());
        let (other, _) = a.session(EndPoint::Dialler, 2);
        tokio::time::pause();
        let (done, mut ready) = oneshot::channel();
        let task = tokio::task::spawn_local(async move {
            other
                .comparison
                .run(&other.queue, &other.follower, || Ok(()))
                .await
                .unwrap();
            done.send(()).unwrap();
        });
        for _ in 0..100_000 {
            if ready.try_recv().is_ok() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(task.is_finished());
        task.await.unwrap();
        let before = writes.0.borrow().0;
        tokio::time::advance(Duration::from_secs(11)).await;
        for _ in 0..64 {
            tokio::task::yield_now().await;
        }
        assert!(writes.0.borrow().0 < before);
        assert!(!first.is_finished());
        tokio::time::resume();
        release.send(()).unwrap();
        observation(&mut left, true, 3).await;
        first.abort();
        let _ = first.await;
        let _ = second.await;
        a.close();
        b.close();
    });
}

use deve_model::wire::sync::Abort;
#[test]
fn panic_is_local() {
    run(async {
        let h = Host::new(&["g1"]);
        let (s, _) = h.session(EndPoint::Dialler, 1);
        let (tx, rx) = oneshot::channel();
        let answer = s
            .comparison
            .run(&s.queue, &s.follower, move || -> Result<(), Error> {
                tx.send(std::thread::current().id()).unwrap();
                panic!("injected worker failure")
            })
            .await;
        assert_eq!(answer, Err(Abort::Reset));
        drop(s);
        let (next, _) = h.session(EndPoint::Dialler, 2);
        let same = tokio::time::timeout(
            Duration::from_secs(3),
            next.comparison.run(&next.queue, &next.follower, || {
                Ok(std::thread::current().id())
            }),
        )
        .await;
        drop(next);
        h.close();
        assert_eq!(same.unwrap().unwrap(), rx.await.unwrap());
    })
}
#[test]
fn store_failure_survives_cancellation() {
    use deve_ledger::store::StoreError;
    run(async {
        let h = Host::new(&[]);
        let (s, _) = h.session(EndPoint::Dialler, 1);
        let attempt = s.follower.attempt.clone();
        let result = s
            .comparison
            .run(&s.queue, &s.follower, move || {
                attempt.cancel();
                Err::<(), _>(Error::Store(StoreError::StoreCorrupt("comparison")))
            })
            .await;
        assert_eq!(result, Err(Abort::Reset));
        drop(s);
        assert!(matches!(
            h.worker.shutdown(),
            Err(StoreError::StoreCorrupt("comparison"))
        ));
    })
}

use deve_model::wire::sync::Push;

#[test]
fn peer_terminal() {
    run(async {
        let a = Host::new(&[]);
        for (push, expected) in [
            (Push::Stop([1; 32]), Ok(())),
            (Push::Abort([1; 32], Abort::Busy), Err(Abort::Busy)),
            (Push::Abort([1; 32], Abort::Reset), Err(Abort::Reset)),
            (Push::Stop([2; 32]), Err(Abort::Protocol)),
        ] {
            let (s, _) = a.session(EndPoint::Dialler, 1);
            let [tx, rx] = Link::pair();
            let task = start(s, tx, false);
            let mut peer = Socket::upgrade(rx, true, "ws://localhost/sync")
                .await
                .unwrap();
            std::future::poll_fn(|cx| peer.poll_read(cx)).await.unwrap();
            peer.start(&push).unwrap();
            std::future::poll_fn(|cx| peer.poll_flush(cx))
                .await
                .unwrap();
            assert_eq!(task.await.unwrap(), expected);
            if expected != Err(Abort::Protocol) {
                assert!(std::future::poll_fn(|cx| peer.poll_read(cx)).await.is_err());
            }
        }
        a.close();
    });
}

#[test]
fn seven_followers() {
    run(async {
        let a = Host::new(&["g1", "c0"]);
        let mut peers = Vec::new();
        for i in 0..7u8 {
            let b = Host::new(&["g1"]);
            let (x, _) = a.session(EndPoint::Acceptor, i);
            let follower = x.follower.clone();
            let (y, mut reports) = b.session(EndPoint::Dialler, i);
            let [tx, rx] = Link::pair();
            let first = start(x, tx, true);
            let second = start(y, rx, false);
            observation(&mut reports, false, 2).await;
            for _ in 0..200_000 {
                if follower.idle() {
                    break;
                }
                tokio::task::yield_now().await;
            }
            assert!(follower.idle());
            peers.push((b, first, second, reports));
        }
        let (old, here, there, _) = peers.remove(0);
        assert_eq!(here.await.unwrap(), Err(Abort::Busy));
        assert_eq!(there.await.unwrap(), Err(Abort::Busy));
        old.close();
        let w = support::World::build();
        a.append(frame(w.get("t0"))).await;
        for (b, first, second, mut reports) in peers {
            observation(&mut reports, false, 3).await;
            assert!(
                b.reader
                    .at_cut(|v| v.record_state(w.id("t0")))
                    .unwrap()
                    .is_some()
            );
            first.abort();
            let _ = first.await;
            let _ = second.await;
            b.close();
        }
        a.close();
    });
}

use deve_model::wire::sync::Body;
use std::cell::Cell;
async fn seconds(n: usize) {
    for _ in 0..n {
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..32 {
            tokio::task::yield_now().await;
        }
    }
}

#[test]
fn last_credit_despite_pings() {
    run(async {
        let a = Host::new(&["g1"]);
        let b = Host::new(&["g1"]);
        let (mut x, mut left) = a.session(EndPoint::Dialler, 1);
        let (y, mut right) = b.session(EndPoint::Acceptor, 1);
        let last = Rc::new(Cell::new(None));
        let target = last.clone();
        x.handoff = Box::new(move |p| {
            if let Push::Data {
                body: Body::Done { .. },
                m,
                ..
            } = p
            {
                target.set(Some(*m));
            }
            true
        });
        let (sent, seen) = oneshot::channel();
        let sent = Cell::new(Some(sent));
        x.ignore = Box::new(move |p| {
            if matches!(p,Push::Credit{lane:EndPoint::Acceptor,through,..} if Some(*through)==last.get())
            {
                if let Some(tx) = sent.take() {
                    tx.send(()).unwrap();
                }
                return true;
            }
            false
        });
        let [tx, rx] = Link::pair();
        let first = start(x, tx, false);
        let second = start(y, rx, true);
        observation(&mut left, true, 1).await;
        observation(&mut right, true, 1).await;
        seen.await.unwrap();
        tokio::time::pause();
        seconds(28).await;
        assert!(!first.is_finished() && !second.is_finished());
        seconds(4).await;
        assert!(first.is_finished(), "last credit never arrived");
        assert_eq!(first.await.unwrap(), Err(Abort::Timeout));
        second.abort();
        let _ = second.await;
        a.close();
        b.close();
    })
}

#[test]
fn ready_or_queue() {
    for queued in [false, true] {
        run(async {
            let a = Host::new(&["g1", "c0"]);
            let b = Host::new(&["g1", "c0"]);
            let w = support::World::build();
            a.append(frame(&insertion(&w, 999, "x".repeat(70_000))))
                .await;
            let (holder, _) = b.session(EndPoint::Acceptor, 2);
            let hold = queued.then(|| holder.follower.ticket(70_000, true).unwrap());
            let (mut x, mut left) = a.session(EndPoint::Dialler, 1);
            let (y, _) = b.session(EndPoint::Acceptor, 1);
            let (sent, seen) = oneshot::channel();
            let sent = Cell::new(Some(sent));
            let ready = Rc::new(Cell::new(false));
            let grant = ready.clone();
            x.ignore = Box::new(move |p| {
                if let Push::Data { body, .. } = p {
                    if matches!(body, Body::Ready { .. }) {
                        grant.set(true);
                    }
                    if matches!(body, Body::Queued { .. } | Body::Ready { .. })
                        && let Some(tx) = sent.take()
                    {
                        tx.send(()).unwrap();
                    }
                }
                !queued
                    && (grant.get()
                        && matches!(
                            p,
                            Push::Data {
                                body: Body::Ready { .. },
                                ..
                            }
                        )
                        || matches!(p, Push::Abort(..)))
            });
            let [tx, rx] = Link::pair();
            let first = start(x, tx, false);
            let second = start(y, rx, true);
            seen.await.unwrap();
            tokio::time::pause();
            seconds(28).await;
            assert!(!first.is_finished());
            seconds(5).await;
            if queued {
                assert!(!ready.get() && !first.is_finished());
                tokio::time::resume();
                drop(hold);
                observation(&mut left, true, 3).await;
                assert!(ready.get());
                first.abort();
                let _ = first.await;
            } else {
                assert!(first.is_finished());
                assert_eq!(first.await.unwrap(), Err(Abort::Timeout));
            }
            second.abort();
            let _ = second.await;
            drop(holder);
            a.close();
            b.close();
        })
    }
}

#[test]
fn clean_pair_resets_backoff() {
    run(async {
        let a = Host::new(&["g1"]);
        let b = Host::new(&["g1"]);
        for delay in [1, 2, 4, 8, 16, 32, 64, 64] {
            assert_eq!(a.retry.next(), Duration::from_secs(delay));
        }
        let (x, _) = a.session(EndPoint::Dialler, 1);
        let follower = x.follower.clone();
        let (y, _) = b.session(EndPoint::Acceptor, 1);
        let [tx, rx] = Link::pair();
        let first = start(x, tx, false);
        let second = start(y, rx, true);
        for _ in 0..200_000 {
            if follower.idle() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(follower.idle());
        assert_eq!(a.retry.next(), Duration::from_secs(1));
        first.abort();
        let _ = first.await;
        let _ = second.await;
        a.close();
        b.close();
    })
}

#[test]
fn reset_after_eviction() {
    use deve_model::{BranchId, NodeId, Target};
    run(async {
        let a = Host::new(&["g1", "c0"]);
        let b = Host::with_delivery(
            &["g1", "c0"],
            None,
            None,
            None,
            deve_ledger::store::DeliveryBudget {
                total_bytes: 0,
                ..Default::default()
            },
        );
        let w = support::World::build();
        let mut ids = Vec::new();
        for n in 100..108 {
            let x = insertion(&w, n, n.to_string());
            ids.push(x.id);
            a.append(frame(&x)).await;
        }
        let missing = || {
            b.reader
                .at_cut(|v| {
                    let mut count = 0;
                    for &id in &ids {
                        if v.record_state(id)? != Some(deve_ledger::State::Admitted) {
                            count += 1;
                        }
                    }
                    Ok(count)
                })
                .unwrap()
        };
        let mut before = missing();
        assert_eq!(before, ids.len());
        let mut resets = 0;
        for nonce in 1..=ids.len() {
            let (x, _) = a.session(EndPoint::Dialler, nonce as u8);
            let (y, _) = b.session(EndPoint::Acceptor, nonce as u8);
            let [tx, rx] = Link::pair();
            let first = start(x, tx, false);
            let second = start(y, rx, true);
            assert_eq!(second.await.unwrap(), Err(Abort::Reset));
            assert_eq!(first.await.unwrap(), Err(Abort::Reset));
            resets += 1;
            let after = missing();
            assert!(after < before);
            before = after;
            if after == 0 {
                break;
            }
        }
        assert!(resets > 1);
        assert_eq!(before, 0);
        super::faults::transfer(&a, &b, 42).await;
        let doc = NodeId(w.id("c0").0);
        let state = |h: &Host| {
            h.reader
                .at_cut(|v| {
                    let heads = v.heads(Target::Doc(doc), BranchId::MAIN)?;
                    let text = v.text_view(doc, &heads, BranchId::MAIN)?.unwrap().0.text();
                    Ok((heads, text))
                })
                .unwrap()
        };
        assert_eq!(state(&a), state(&b));
        a.close();
        b.close();
    })
}
