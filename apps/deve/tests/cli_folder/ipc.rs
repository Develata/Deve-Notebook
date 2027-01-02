use super::*;
use common::{
    host::hello,
    reads::{Peer, committed},
    streams::read_text,
    writes::{created, listing},
};
use deve_model::{
    BranchId, Frontier, IntentId, NodeId, NodeKind, NodeRef, Op, OpId, Target, TreeMove,
    wire::{At, Call, FolderScan, Reply},
};
use deve_protocol::{
    client::{Client, Response},
    limits::HostLimits,
};

pub(super) async fn connect(f: &Fixture) -> Peer {
    let sock = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
    let mut client = Client::connect(sock, &HostLimits::default(), f.repo, f.instance())
        .await
        .unwrap();
    assert!(matches!(
        client.call(&hello(f.repo, f.instance())).await.unwrap(),
        Response::Result(Reply::Hello(_))
    ));
    client
}
async fn full(peer: &mut Peer) {
    let reply = peer
        .call(&Call::FolderScan(FolderScan { full: true }))
        .await
        .unwrap();
    assert!(
        matches!(reply, Response::Result(Reply::FolderScan(_))),
        "{reply:?}"
    );
}

fn attach_to(f: &Fixture) -> Call<'static> {
    use deve_model::wire::{Bytes, FolderAttach};
    fs::create_dir(notes(f)).unwrap();
    Call::FolderAttach(FolderAttach {
        path: Bytes(
            notes(f)
                .canonicalize()
                .unwrap()
                .as_os_str()
                .as_encoded_bytes()
                .to_vec(),
        ),
        yes: true,
        expected: None,
    })
}

#[test]
fn serve_repositories() {
    use common::{
        host::{advance, pause, run},
        reads::{make, node},
        streams::{Follower, Scene, Watch, both},
    };
    use deve_app::host::Point;
    use deve_model::{
        code::Code,
        wire::{Error, StartFailure},
    };
    use std::sync::Arc;

    async fn start(f: &Fixture) -> (Scene<'_>, Follower) {
        let mut peer = connect(f).await;
        let head = make(f, &mut peer, 100, NodeKind::Doc, NodeId::ROOT, "a.md", &[]).await;
        let reply = peer.call(&attach_to(f)).await.unwrap();
        assert!(
            matches!(reply, Response::Result(Reply::FolderAttach(ref a)) if a.id.is_some()),
            "{reply:?}"
        );
        let scene = Scene {
            f,
            peer,
            n: 100,
            doc: node(head),
            head,
        };
        let follower = Follower::open(connect(f).await, scene.scope()).await;
        (scene, follower)
    }

    async fn write((mut scene, mut follower): (Scene<'_>, Follower), text: &str) {
        scene.prepend(text).await;
        follower.commit().await;
        assert_eq!(follower.held.string(), text);
        assert_eq!(scene.read(At::Tip).await.0, follower.held);
        full(&mut scene.peer).await;
        assert_eq!(
            fs::read_to_string(notes(scene.f).join("a.md")).unwrap(),
            text
        );
        assert_eq!(
            listing(&mut scene.peer, NodeId::ROOT).await,
            [("a.md".into(), NodeKind::Doc, scene.doc)]
        );
    }

    run(async {
        let a = with_editor();
        let mut b = Fixture::of_another_repository();
        b.device = a.device.clone();
        b.run = a.run.clone();
        b.grant_in(b.open());
        let b = add_editor(b, 0);
        let watch = Watch::default();
        let mut clock = None;
        let host = a.start_with(|cfg, env| {
            cfg.initial = None;
            clock = Some(pause(env));
            env.hooks = Arc::new(watch.clone());
        });
        let clock = clock.unwrap();
        let (left, right) = both(start(&a), start(&b)).await;
        assert_ne!(left.0.doc, right.0.doc);
        both(write(left, "one"), write(right, "two")).await;
        watch.until(Point::Disconnected, 4).await;
        // The attached folders alone fill K. A third store can only wait.
        let c = Fixture::new();
        let mut third = host.raw().await;
        third.call("c", &hello(c.repo, c.instance())).await;
        watch.until(Point::Waiting, 5).await;
        advance(&clock, 4_999).await;
        assert_eq!(watch.count(Point::StoreClosed), 0);
        advance(&clock, 1).await;
        third
            .error(
                Some("c"),
                Error::OpenFailed(StartFailure::new(Code::DeviceBusy)),
            )
            .await;
        assert_eq!(watch.count(Point::Grace), 0);
        assert_eq!(watch.count(Point::Opening), 2);
        drop(host);
        assert_eq!(fs::read_to_string(notes(&a).join("a.md")).unwrap(), "one");
        assert_eq!(fs::read_to_string(notes(&b).join("a.md")).unwrap(), "two");
    })
}

#[test]
fn a_folder_outlives_its_call_and_connection() {
    use common::{host::run, streams::Watch};
    use deve_app::host::Point;
    use deve_model::wire::Empty;
    use std::{sync::Arc, time::Duration};

    run(async {
        let f = with_editor();
        let watch = Watch::default();
        let host = f.start_with(|cfg, env| {
            cfg.initial = None;
            cfg.grace = Duration::ZERO;
            env.hooks = Arc::new(watch.clone());
        });
        let (mut other, _) = host.connected().await;
        let (mut caller, _) = host.connected().await;
        let writer = watch.hold(Point::Status);
        let queued = watch.count(Point::Queued) + 1;
        other.call("s", &Call::RepoStatus(Empty {})).await;
        watch.until(Point::Status, 1).await;
        // The writer can take a job before the other thread has counted it.
        watch.until(Point::Queued, queued).await;
        caller.call("a", &attach_to(&f)).await;
        watch.until(Point::Queued, queued + 1).await;
        drop((caller, other));
        watch.until(Point::Disconnected, 2).await;
        // The writer must retain the attach in the ring after Closed.
        // Then the folder worker itself is the only remaining user.
        let folder = watch.hold(Point::FolderStart);
        drop(writer);
        watch.until(Point::FolderStart, 1).await;
        drop(folder);
        watch.until(Point::FolderReply, 1).await;
        let mut peer = connect(&f).await;
        full(&mut peer).await;
        let reply = peer.call(&Call::FolderStatus(Empty {})).await.unwrap();
        assert!(
            matches!(reply, Response::Result(Reply::FolderStatus(ref s)) if s.path.0 == notes(&f).canonicalize().unwrap().as_os_str().as_encoded_bytes()),
            "{reply:?}"
        );
        assert_eq!(watch.count(Point::Grace), 0);
        assert_eq!(watch.count(Point::Opening), 1);
    })
}

#[test]
fn a_stuck_folder_excludes_only_its_successor() {
    use common::{
        host::{create, result, run},
        streams::Watch,
    };
    use deve_app::host::Hooks;
    use deve_app::host::Point;
    use deve_model::{
        code::Code,
        wire::{Error, Method, StartFailure},
    };
    use std::sync::Arc;

    // A worker can also hang after returning from its main function,
    // while dropping the last thread-local resource.
    struct UntilExit(Watch);

    impl Hooks for UntilExit {
        fn reached(&self, p: Point) {
            self.0.reached(p);
        }
        fn folder_start(&self) {
            struct Last(Watch);
            impl Drop for Last {
                fn drop(&mut self) {
                    self.0.reached(Point::FolderStart);
                }
            }
            thread_local! { static LAST: std::cell::OnceCell<Last> = const { std::cell::OnceCell::new() }; }
            LAST.with(|last| {
                assert!(last.set(Last(self.0.clone())).is_ok());
            });
            self.0.folder_start();
        }
    }

    run(async {
        let a = folder();
        let watch = Watch::default();
        let folder = watch.hold(Point::FolderStart);
        let host = a.start_with(|_, env| {
            env.hooks = Arc::new(UntilExit(watch.clone()));
            env.engine_scope = Some(Box::new(|run| deve_ledger::store::with_commit_failure(run)));
        });
        watch.until(Point::FolderStart, 1).await;
        let mut peer = connect(&a).await;
        let response = peer.call(&Call::Command(create(&a))).await.unwrap();
        assert!(
            matches!(response, Response::Error(Error::StoreIo(_))),
            "{response:?}"
        );
        drop(peer);
        assert!(matches!(
            host.failed_instance(),
            deve_ledger::store::StoreError::Commit(_)
        ));
        let mut again = host.raw().await;
        again.call("a", &hello(a.repo, a.instance())).await;
        again
            .error(
                Some("a"),
                Error::OpenFailed(StartFailure::new(Code::FolderStopping)),
            )
            .await;
        let cleanup = watch.hold(Point::FolderStart);
        drop(folder);
        watch.until(Point::FolderStart, 2).await;
        tokio::time::timeout(WAIT / 3, async {
            let mut blocked = host.raw().await;
            blocked.call("a", &hello(a.repo, a.instance())).await;
            blocked
                .error(
                    Some("a"),
                    Error::OpenFailed(StartFailure::new(Code::FolderStopping)),
                )
                .await;
        })
        .await
        .expect("a folder join blocked the device");
        let mut live = vec![];
        let stores = [Fixture::of_another_repository(), Fixture::new()];
        for f in &stores {
            let mut next = host.raw().await;
            next.call("h", &hello(f.repo, f.instance())).await;
            assert!(
                matches!(result(&next.text().await,"h",Method::Hello), Reply::Hello(h) if h.instance == f.instance())
            );
            live.push(next);
        }
        assert_eq!(watch.count(Point::Opening), 3);
        drop(cleanup);
        watch.until(Point::FolderEnded, 1).await;
        drop(live.pop());
        let mut back = connect(&a).await;
        full(&mut back).await;
        assert_eq!(watch.count(Point::Opening), 4);
        drop((back, live, host));
    })
}

async fn submit(f: &Fixture, peer: &mut Peer, n: u8, key: &[u8; 32], op: &Op) -> OpId {
    let body = deve_ledger::encode(op);
    let frame = deve_ledger::encode_frame(&body, &deve_ledger::sign_op(key, &body));
    let entry = Call::EntrySubmit(f.entry(n, &frame));
    committed(peer.call(&entry).await.unwrap())
}

// Neither creation saw the other one, even when its entry arrived last.
async fn arrival(f: &Fixture, peer: &mut Peer, n: u8, content: &str) -> NodeId {
    let key = [n; 32];
    let signer = deve_ledger::public_key(&key);
    let permission = grant_op(f.repo, signer, n, [f.genesis()].into());
    let grant = submit(f, peer, n, &[9; 32], &permission).await;
    let create = Op {
        rules: deve_ledger::RULES_V1,
        repo: f.repo,
        target: Target::Tree,
        branch: BranchId::MAIN,
        signer,
        author: ActorId([3; 32]),
        grant: Some(grant),
        intent: IntentId([n + 1; 16]),
        parents: Frontier::root(),
        auth_deps: [grant].into(),
        payload: Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: NodeId::ROOT,
            name: "计划.md".to_owned(),
        }),
    };
    let made = submit(f, peer, n + 1, &key, &create).await;
    let doc = NodeId(made.0);
    let edit = Op {
        target: Target::Doc(doc),
        intent: IntentId([n + 2; 16]),
        auth_deps: [made].into(),
        payload: Payload::Insert {
            pos: 0,
            text: content.into(),
        },
        ..create
    };
    submit(f, peer, n + 2, &key, &edit).await;
    doc
}

#[test]
fn folder_two_sources() {
    common::writes::with_cli(async {
        for order in [[(31, "先"), (41, "后")], [(41, "后"), (31, "先")]] {
            let f = with_editor();
            let host = root(&f);
            let mut peer = connect(&f).await;
            let mut authors = std::collections::BTreeMap::new();
            for (n, content) in order {
                authors.insert(arrival(&f, &mut peer, n, content).await, content);
            }
            drop(peer);
            stop(host);
            let path = notes(&f);
            fs::create_dir(&path).unwrap();
            bind(&f, &path);
            for _ in 0..2 {
                let host = root(&f);
                let mut peer = connect(&f).await;
                full(&mut peer).await;
                let names = listing(&mut peer, NodeId::ROOT).await;
                assert_eq!(names.len(), 2);
                for (name, kind, id) in names {
                    assert_eq!((name.as_str(), kind), ("计划.md", NodeKind::Doc));
                    assert_eq!(common::writes::text(&mut peer, id).await, authors[&id]);
                }
                failure(
                    &f,
                    &["tree", "resolve"],
                    &["--path", "/计划.md"],
                    "AmbiguousPath",
                );
                let mut files = fs::read_dir(&path)
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .filter(|p| p.extension().is_some_and(|s| s == "md"))
                    .map(|p| fs::read_to_string(p).unwrap())
                    .collect::<Vec<_>>();
                files.sort();
                assert_eq!(files, ["先", "后"]);
                assert_eq!(
                    fs::read_to_string(path.join("计划.md")).unwrap(),
                    *authors.values().next().unwrap()
                );
                drop(peer);
                stop(host);
            }
        }
    });
}

fn distance(a: &[char], b: &[char]) -> usize {
    let mut cost = (0..=b.len()).collect::<Vec<_>>();
    for (i, x) in a.iter().enumerate() {
        let mut last = cost[0];
        cost[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let d = if x == y {
                last
            } else {
                1 + cost[j + 1].min(cost[j])
            };
            last = cost[j + 1];
            cost[j + 1] = d;
        }
    }
    cost[b.len()]
}

#[test]
fn folder_line_endings() {
    common::writes::with_cli(async {
        let f = folder();
        let host = root(&f);
        let id = created(&commits(&f, &["doc", "create"], &["--path", "/a.md"]));
        edit(&f, "/a.md", 0, 0, "e\u{301}\r\n文\n\ra");
        let mut peer = connect(&f).await;
        full(&mut peer).await;
        let mut state = read_text(&mut peer, id, At::Tip).await.0;
        let same = |x: char| !matches!(x, '\r' | '\n');
        for breaks in [
            ("\n", "\n", "\n"),
            ("\r", "\r", ""),
            ("\r\n", "\r\n", "\r\n"),
            ("\n\r", "\r\n\n\r", ""),
        ] {
            let spelling = format!("e\u{301}{}文{}a{}", breaks.0, breaks.1, breaks.2);
            fs::write(notes(&f).join("a.md"), &spelling).unwrap();
            full(&mut peer).await;
            let next = read_text(&mut peer, id, At::Tip).await.0;
            assert_eq!(next.string(), spelling);
            let old = &state.scalars;
            let new = &next.scalars;
            let kept = new.iter().filter(|x| old.contains(x)).count();
            assert!(
                old.iter()
                    .filter(|s| same(s.0))
                    .eq(new.iter().filter(|s| same(s.0)))
            );
            assert!(
                new.iter()
                    .filter(|x| !old.contains(x))
                    .all(|s| !same(s.0) && s.3 == ActorId([EDITOR; 32]))
            );
            let real = old.len() + new.len() - 2 * kept;
            let mut bound = 0;
            let mut left = state.string().chars().collect::<Vec<_>>();
            let mut right = next.string().chars().collect::<Vec<_>>();
            // Non-breaks retain their IDs and separate the gaps.
            for _ in 0..=old.len() {
                let x = left.iter().position(|c| same(*c)).unwrap_or(left.len());
                let y = right.iter().position(|c| same(*c)).unwrap_or(right.len());
                bound += distance(&left[..x], &right[..y]);
                if x == left.len() {
                    break;
                }
                left.drain(..=x);
                right.drain(..=y);
            }
            assert_eq!(real, bound);
            state = next;
        }
        drop(peer);
        stop(host);
        let host = root(&f);
        let mut peer = connect(&f).await;
        full(&mut peer).await;
        assert_eq!(
            read_text(&mut peer, id, At::Tip).await.0.scalars,
            state.scalars
        );
        both(&f, "a.md", &state.string());
        drop(peer);
        stop(host);
    });
}

#[test]
fn inclusive_search_budget_and_the_size_of_a_gap_on_the_product_wire() {
    // Five independent ledgers, each read on the wire before and
    // after a restart. Budget one ordinary IPC deadline per case.
    deve();
    common::host::run_within(std::time::Duration::from_secs(300), async {
        // Each gap exchanges two blocks of equal length. There are
        // two shortest scripts, both keeping half the original gap.
        // Change just one final block to cross the total limit.
        for (k, reps, last) in [
            (500, 100, 499),
            (500, 100, 500),
            (500, 100, 501),
            (5000, 1, 5000),
            (5001, 1, 5001),
        ] {
            let (cr, lf) = ("\r".repeat(k), "\n".repeat(k));
            let before = format!("a\nb{}", format!("{cr}{lf}字").repeat(reps));
            let after = format!(
                "a{}\nb{}{}{cr}字",
                "\r".repeat(257),
                format!("{lf}{cr}字").repeat(reps - 1),
                "\n".repeat(last)
            );
            let f = folder();
            let host = root(&f);
            let id = created(&commits(&f, &["doc", "create"], &["--path", "/a.md"]));
            edit(&f, "/a.md", 0, 0, &before);
            let mut peer = connect(&f).await;
            full(&mut peer).await;
            let old = read_text(&mut peer, id, At::Tip).await.0;
            assert_eq!(old.string(), before);
            fs::write(notes(&f).join("a.md"), &after).unwrap();
            full(&mut peer).await;
            let next = read_text(&mut peer, id, At::Tip).await.0;
            let sum = 2 * k * (reps - 1) + k + last;
            let paused = sum > 100_000;
            eprintln!("gap={k} total={sum}");
            if paused {
                assert!(status(&f).contains("TooManyChanges"));
                assert_eq!(old.scalars, next.scalars);
            } else {
                assert_eq!(next.string(), after);
                let ids: std::collections::BTreeSet<_> =
                    old.scalars.iter().map(|s| (s.1, s.2)).collect();
                let mut kept = 0;
                for s in &next.scalars {
                    if ids.contains(&(s.1, s.2)) {
                        kept += 1;
                    } else {
                        assert!(matches!(s.0, '\r' | '\n'));
                        assert_eq!(s.3, ActorId([EDITOR; 32]));
                    }
                }
                let distance = old.scalars.len() + next.scalars.len() - 2 * kept;
                let wanted = if k > 5000 { 4 * k } else { sum };
                assert_eq!(distance, 257 + wanted);
                let fixed = |s: &&(char, OpId, u32, ActorId)| !matches!(s.0, '\r' | '\n');
                assert!(
                    old.scalars
                        .iter()
                        .filter(fixed)
                        .eq(next.scalars.iter().filter(fixed))
                );
            }
            drop(peer);
            stop(host);
            let host = root(&f);
            let mut peer = connect(&f).await;
            full(&mut peer).await;
            assert_eq!(
                read_text(&mut peer, id, At::Tip).await.0.scalars,
                next.scalars
            );
            assert_eq!(fs::read(notes(&f).join("a.md")).unwrap(), after.as_bytes());
            drop(peer);
            stop(host);
        }
    });
}

#[test]
fn a_detached_export_releases_the_worker_after_the_last_block_or_disconnect() {
    use deve_model::wire::{FOLDER_BYTES, FolderExport, FolderOffset};
    common::host::run_within(std::time::Duration::from_secs(150), async {
        let f = super::restarts::prepared();
        let mut host = super::child::Child::start(&f, "lifetime");
        host.hear("worker started");
        scan(&f);
        let original = vec![0xff; 2 * FOLDER_BYTES + 9];
        fs::write(notes(&f).join("a.md"), &original).unwrap();
        scan(&f);
        let key = super::invalid::copies(&f).pop().unwrap();
        command(&f, "detach");
        host.hear("worker exited");
        for interrupted in [true, false] {
            let mut peer = connect(&f).await;
            let Response::Result(Reply::FolderKept(page)) = peer
                .call(&Call::FolderKept(FolderOffset { offset: 0 }))
                .await
                .unwrap()
            else {
                panic!("missing kept version")
            };
            let copy = page.copies[0].id.clone();
            host.hear("worker started");
            host.hear("worker exited");
            let mut received = Vec::new();
            for block in 0..3 {
                let request = Call::FolderExport(FolderExport {
                    copy: copy.clone(),
                    offset: received.len() as u64,
                });
                let Response::Result(Reply::FolderExport(part)) =
                    peer.call(&request).await.unwrap()
                else {
                    panic!("missing block {block}")
                };
                if block == 0 {
                    host.hear("worker started");
                }
                received.extend_from_slice(&part.data.0);
                assert_eq!(part.next, (block < 2).then_some(received.len() as u64));
                if interrupted {
                    break;
                }
            }
            if !interrupted {
                assert_eq!(received, original);
            }
            drop(peer);
            // A block boundary alone must not have started a new worker.
            host.hear("worker exited");
            host.expect_barrier();
        }
        host.terminate();
        let host = root(&f);
        assert_eq!(super::invalid::export(&f, &key, "after-restart"), original);
        stop(host);
    });
}
