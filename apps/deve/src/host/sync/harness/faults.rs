//! A child inherits only the connected endpoint as stdin for this test.
use super::*;
use deve_ledger::store::{Point, with_point_observer};
use std::{
    io::{BufRead, Write},
    os::fd::{AsFd, OwnedFd},
    os::unix::net::UnixStream as StdStream,
    process::{Command, Stdio},
};
const CHILD: &str = "DEVE_TURN_KILL";
fn link(io: StdStream) -> Link {
    io.set_nonblocking(true).unwrap();
    let gate = Gate::default();
    gate.set(usize::MAX, false);
    Link(UnixStream::from_std(io).unwrap(), gate)
}

#[test]
fn kill_writer_at_commit() {
    run(async {
        if let Some(root) = std::env::var_os(CHILD) {
            let stage = std::env::var("DEVE_TURN_POINT").unwrap();
            let accept = std::env::var("DEVE_TURN_ROLE").unwrap() == "accept";
            let side = if accept {
                EndPoint::Acceptor
            } else {
                EndPoint::Dialler
            };
            let scope: crate::host::EngineScope = Box::new(move |run| {
                with_point_observer(
                    move |p, _| {
                        if format!("{p:?}") == stage {
                            println!("barrier");
                            io::stdout().flush().unwrap();
                            std::thread::park_timeout(Duration::from_secs(30));
                            panic!("missed kill")
                        }
                    },
                    run,
                )
            });
            let child = Host::at(&[], None, Some(root.into()), Some(scope));
            let (session, _) = child.session(side, 1);
            let io = StdStream::from(io::stdin().as_fd().try_clone_to_owned().unwrap());
            let _ = session.run(link(io)).await;
            panic!("missed barrier")
        }
        let source = Host::new(&["g1", "c0", "t0"]);
        let w = support::World::build();
        for accept in [true, false] {
            for point in [
                Point::CommitBefore,
                Point::SyncDataBefore,
                Point::SyncDataAfter,
                Point::CommitAfter,
            ] {
                let root = tempfile::tempdir().unwrap();
                let (a, b) = StdStream::pair().unwrap();
                let mut child = Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "host::sync::harness::faults::kill_writer_at_commit",
                        "--nocapture",
                    ])
                    .env(CHILD, root.path())
                    .env("DEVE_TURN_POINT", format!("{point:?}"))
                    .env("DEVE_TURN_ROLE", if accept { "accept" } else { "dial" })
                    .stdin(Stdio::from(OwnedFd::from(b)))
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap();
                let killer = tokio::task::spawn_blocking(move || {
                    let hit = io::BufReader::new(child.stdout.take().unwrap())
                        .lines()
                        .take(16)
                        .any(|l| l.unwrap().ends_with("barrier"));
                    if hit {
                        child.kill().unwrap()
                    }
                    child.wait().unwrap();
                    assert!(hit, "{point:?}")
                });
                let (session, mut reports) = source.session(
                    if accept {
                        EndPoint::Dialler
                    } else {
                        EndPoint::Acceptor
                    },
                    1,
                );
                assert!(session.run(link(a)).await.is_err());
                killer.await.unwrap();
                for _ in 0..16 {
                    let Ok((out, p)) = reports.try_recv() else {
                        break;
                    };
                    assert!(!out || p.covered.is_none());
                }
                let reopened = Host::at(&[], None, Some(root.path().to_path_buf()), None);
                transfer(&source, &reopened, 2).await;
                for name in ["g1", "c0", "t0"] {
                    assert_eq!(
                        reopened
                            .reader
                            .at_cut(|v| v.record_state(w.id(name)))
                            .unwrap(),
                        Some(deve_ledger::State::Admitted)
                    );
                }
                reopened.close();
            }
        }
        source.close();
    })
}

async fn transfer(a: &Host, b: &Host, nonce: u8) {
    let (mut x, mut left) = a.session(EndPoint::Dialler, nonce);
    let (mut y, mut right) = b.session(EndPoint::Acceptor, nonce);
    x.slots = 1 + usize::from(nonce % 4);
    y.slots = 1 + usize::from(nonce % 3);
    let target = [*a.worker.tip.borrow(), *b.worker.tip.borrow()];
    let [tx, rx] = Link::pair();
    let first = start(x, tx, false);
    let second = start(y, rx, true);
    for (reports, n) in [(&mut left, target[0]), (&mut right, target[1])] {
        let p = observation(reports, true, n).await;
        assert_eq!(p.covered, p.scan);
        assert!(!p.gap);
    }
    first.abort();
    let _ = first.await;
    let _ = second.await;
}

#[test]
fn mixed_histories_and_text() {
    run(async {
        use deve_model::{NodeId, Target};
        let w = support::World::build();
        let mut seed = 777_u64;
        for n in 1..=6 {
            let mut names = ["g1", "g2", "c0", "t0", "k1", "u", "m1", "tm", "m2", "tX"];
            names.sort_by_cached_key(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                seed
            });
            let a = Host::new(&names);
            let b = Host::new(&["g1", "c0"]);
            let mut ids = names.map(|name| w.id(name)).to_vec();
            for i in 0..6 {
                let data = insertion(&w, 3000 + i, format!("{seed}-{i}"));
                ids.push(data.id);
                if seed >> i & 1 == 0 {
                    a.append(frame(&data)).await
                } else {
                    b.append(frame(&data)).await
                }
            }
            transfer(&a, &b, n).await;
            for id in ids {
                let state = |h: &Host| h.reader.at_cut(|v| v.record_state(id)).unwrap();
                assert_eq!(state(&a), Some(deve_ledger::State::Admitted));
                assert_eq!(state(&a), state(&b));
            }
            for branch in ["MAIN", "B"] {
                let branch = support::branch(branch);
                let doc = NodeId(w.id("c0").0);
                let text = |h: &Host| {
                    h.reader
                        .at_cut(|v| {
                            let heads = v.heads(Target::Doc(doc), branch)?;
                            let (text, _) = v.text_view(doc, &heads, branch)?.unwrap();
                            Ok((heads, text.text()))
                        })
                        .unwrap()
                };
                assert_eq!(text(&a), text(&b));
            }
            a.close();
            b.close();
        }
    })
}
#[test]
fn duplex_large_pages_release_before_receipt() {
    run(async {
        use deve_model::wire::sync::{Body, Push};
        let a = Host::new(&["g1", "c0"]);
        let b = Host::new(&["g1", "c0"]);
        let w = support::World::build();
        for (h, n) in [(&a, 6000), (&b, 7000)] {
            for i in 0..2 {
                h.append(frame(&insertion(&w, n + i, "w".repeat(820_000))))
                    .await;
            }
        }
        let (mut x, mut left) = a.session(EndPoint::Dialler, 1);
        let (mut y, mut right) = b.session(EndPoint::Acceptor, 1);
        for session in [&mut x, &mut y] {
            session.slots = 256;
            let check = session.follower.clone();
            session.handoff = Box::new(move |p| {
                if matches!(
                    p,
                    Push::Data {
                        body: Body::Recorded { .. } | Body::Deferred { .. },
                        ..
                    }
                ) {
                    assert!(!check.has_page())
                }
                true
            });
        }
        let [tx, rx] = Link::pair();
        let first = start(x, tx, false);
        let second = start(y, rx, true);
        observation(&mut left, true, 4).await;
        observation(&mut right, true, 4).await;
        for h in [&a, &b] {
            for n in [6000, 6001, 7000, 7001] {
                let x = insertion(&w, n, "w".repeat(820_000));
                assert_eq!(
                    h.reader.at_cut(|v| v.record_state(x.id)).unwrap(),
                    Some(deve_ledger::State::Admitted)
                );
            }
        }
        first.abort();
        let _ = first.await;
        let _ = second.await;
        a.close();
        b.close();
    })
}

#[test]
fn cut_each_handoff() {
    run(async {
        use deve_model::wire::sync::{Body, Push};
        let w = support::World::build();
        for reverse in [false, true] {
            let mut finished = false;
            for index in 1..=80 {
                let a = Host::new(&["g1", "c0", "t0"]);
                let b = Host::new(&["g1", "c0", "m1"]);
                let (mut x, _) = a.session(EndPoint::Dialler, 1);
                let (mut y, _) = b.session(EndPoint::Acceptor, 1);
                let last = Rc::new(std::cell::Cell::new(false));
                let end = last.clone();
                let count = std::cell::Cell::new(0);
                let peer = if reverse { &mut y } else { &mut x };
                peer.handoff = Box::new(move |p| {
                    count.set(count.get() + 1);
                    if matches!(
                        p,
                        Push::Data {
                            body: Body::Done { .. },
                            ..
                        }
                    ) {
                        end.set(true)
                    }
                    count.get() < index && !end.get()
                });
                let [tx, rx] = Link::pair();
                let first = start(x, tx, false);
                let second = start(y, rx, true);
                assert!(first.await.unwrap().is_err());
                assert!(second.await.unwrap().is_err());
                transfer(&a, &b, 2).await;
                for (host, name) in [(&a, "m1"), (&b, "t0")] {
                    assert_eq!(
                        host.reader.at_cut(|v| v.record_state(w.id(name))).unwrap(),
                        Some(deve_ledger::State::Admitted)
                    );
                }
                a.close();
                b.close();
                if last.get() {
                    finished = true;
                    break;
                }
            }
            assert!(finished)
        }
    })
}
