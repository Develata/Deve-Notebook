//! Streams through the deployed host when something goes wrong: a resume, a
//! reset, a refusal, a restart.
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture, Running, WAIT,
    faults::damage_delivery,
    host::{Host, command, hello, run, status},
    reads::{Peer, committed, invalid, make, node, refused},
    streams::*,
};
use deve_app::{
    device::{DeviceKey, Domain, KeyStore},
    host::{self, Config, Env, Hooks, Point, RunError, VersionLimits, Versions},
};
use deve_ledger::{
    Hold, Response as Delivered, State,
    store::{DeliveryBudget, Options, Store, StoreError},
};
use deve_model::{
    BranchId, IntentId, NodeId, NodeKind, Op, OpId, Payload,
    request::{Command, CommandBase, EditInput, Splice},
    wire::*,
};
use deve_protocol::{
    client::{Client, Response},
    limits::HostLimits,
};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    os::unix::process::ExitStatusExt,
    path::PathBuf,
    process::Command as Process,
    sync::{Arc, mpsc},
    thread,
};
use tokio::{net::UnixStream, sync::oneshot};

async fn peer(host: &Host<'_>) -> Peer {
    host.client().await.0
}

async fn scene<'f>(f: &'f Fixture, host: &Host<'_>) -> Scene<'f> {
    Scene::new(f, peer(host).await).await
}

/// The scene of an earlier host, on a connection to this one.
async fn again<'f>(f: &'f Fixture, host: &Host<'_>, n: u16, doc: NodeId, head: OpId) -> Scene<'f> {
    Scene {
        f,
        peer: peer(host).await,
        n,
        doc,
        head,
    }
}

async fn follow(host: &Host<'_>, scope: Scope) -> Follower {
    Follower::open(peer(host).await, scope).await
}

fn empty() -> Empty {
    Empty {}
}

#[test]
fn ipc_resume_applied_cursor() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut scene = scene(&f, &host).await;
        let mut first = follow(&host, scene.scope()).await;
        scene.prepend("a").await;
        first.commit().await;
        let (cursor, fingerprint) = (first.cursor.clone(), first.fingerprint);
        scene.prepend("b").await;
        scene.prepend("c").await;
        // Received and not applied, then the connection goes.
        let unapplied = installable(&mut first.peer).await;
        let Follower { peer, mut held, .. } = first;
        drop(peer);
        let (mut back, _) = host.client().await;
        subscribe(&mut back, &resume(scene.scope(), cursor, fingerprint)).await;
        for (n, want) in ["ba", "cba"].into_iter().enumerate() {
            let commit = installable(&mut back).await;
            if n == 0 {
                assert_eq!(commit.content, unapplied.content);
                assert_eq!(commit.version.fingerprint, unapplied.version.fingerprint);
            }
            held.apply(&commit.content);
            assert_eq!(held.string(), want);
            install(&mut back, &commit).await;
        }
        assert_eq!(held, scene.read(At::Tip).await.0);
        quiet(&mut back).await;
    });
}

#[test]
fn a_damaged_delivery_row_stops_the_host() {
    run(async {
        let f = Fixture::initialized();
        let (op, cursor, fingerprint, doc) = {
            let host = f.start();
            let mut scene = scene(&f, &host).await;
            let follower = follow(&host, scene.scope()).await;
            let op = scene.prepend("x").await;
            // A later row, so that the open does not read the damaged one.
            scene.prepend("y").await;
            (op, follower.cursor, follower.fingerprint, scene.doc)
        };
        damage_delivery(&f, op);
        let watch = Watch::default();
        let mut config = Config::new(f.store.clone(), f.repo, f.device.clone());
        config.runtime_dir = Some(f.run.clone());
        let mut env = Env::product().unwrap();
        let (stop, stopped) = oneshot::channel();
        env.stop = host::Stop::Channel(stopped);
        env.hooks = Arc::new(watch.clone());
        let host = thread::spawn(move || host::run(config, env));
        watch.until(Point::Ready, 1).await;
        let mut peer = connect(&f).await;
        subscribe(&mut peer, &resume(Scope::Doc(doc), cursor, fingerprint)).await;
        // Nothing of the commit is sent: the connection ends.
        let end = tokio::time::timeout(WAIT, peer.next_event());
        assert!(end.await.expect("the connection ends").is_err());
        let error = host.join().unwrap().unwrap_err();
        let corrupt = matches!(error, RunError::Store(StoreError::StoreCorrupt(_)));
        assert!(corrupt, "{error:?}");
        drop(stop);
    });
}

/// The cursor with `change` made to its bytes, sealed again.
fn altered(cursor: &Token, change: impl FnOnce(&mut Vec<u8>)) -> Token {
    let mut body = cursor.0[..cursor.0.len() - 16].to_vec();
    change(&mut body);
    common::reads::resealed(body)
}

#[test]
fn ipc_invalid_cursor_snapshot() {
    run(async {
        let mut f = Fixture::initialized();
        let elsewhere = tempfile::tempdir_in("/tmp").unwrap();
        let (cursor, fingerprint, doc) = {
            let host = f.start();
            let mut scene = scene(&f, &host).await;
            scene.prepend("text").await;
            let other = make(
                &f,
                &mut scene.peer,
                300,
                NodeKind::Doc,
                NodeId::ROOT,
                "two",
                &[],
            )
            .await;
            let follower = follow(&host, scene.scope()).await;
            let (cursor, fingerprint) = (follower.cursor, follower.fingerprint);
            let mismatch = Error::CursorInvalidScopeMismatch(empty());
            let mut peer = peer(&host).await;
            for scope in [Scope::Doc(node(other)), Scope::Tree] {
                let call = resume(scope, cursor.clone(), fingerprint);
                refused(&mut peer, &call, mismatch.clone()).await;
            }
            let branch = Call::StreamResume(StreamResume {
                branch: BranchId([1; 16]),
                scope: scene.scope(),
                cursor: cursor.clone(),
                frontier_fingerprint: fingerprint,
                window_bytes: WINDOW,
            });
            refused(&mut peer, &branch, mismatch).await;
            // Byte 34 is the first of the delivery generation.
            let older = altered(&cursor, |body| body[34] ^= 1);
            let call = resume(scene.scope(), older, fingerprint);
            let generation = Error::CursorInvalidNewGeneration(empty());
            refused(&mut peer, &call, generation).await;
            (cursor, fingerprint, scene.doc)
        };
        // The same repository at another path is another instance.
        for name in ["ledger.redb", ".ledger.redb.lock"] {
            fs::copy(f.store.join(name), elsewhere.path().join(name)).unwrap();
        }
        f.store = elsewhere.path().to_owned();
        let host = f.start();
        let mut peer = peer(&host).await;
        let call = resume(Scope::Doc(doc), cursor, fingerprint);
        let generation = Error::CursorInvalidNewGeneration(empty());
        refused(&mut peer, &call, generation).await;
        let follower = follow(&host, Scope::Doc(doc)).await;
        assert_eq!(follower.held, read_text(&mut peer, doc, At::Tip).await.0);
        assert_eq!(follower.held.string(), "text");
    });
}

#[test]
fn ipc_restore_reused_number() {
    run(async {
        let f = Fixture::initialized();
        let ledger = f.store.join("ledger.redb");
        let (doc, made) = {
            let host = f.start();
            let scene = scene(&f, &host).await;
            (scene.doc, scene.head)
        };
        let backup = fs::read(&ledger).unwrap();
        let (cursor, fingerprint) = {
            let host = f.start();
            let mut scene = again(&f, &host, 100, doc, made).await;
            let mut follower = follow(&host, scene.scope()).await;
            scene.prepend("lost").await;
            follower.commit().await;
            (follower.cursor, follower.fingerprint)
        };
        // Written over in place: the same file, the same generation.
        fs::write(&ledger, backup).unwrap();
        let host = f.start();
        let call = resume(Scope::Doc(doc), cursor, fingerprint);
        let mut peer = peer(&host).await;
        let ahead = Error::CursorInvalidAheadOfHead(empty());
        refused(&mut peer, &call, ahead).await;
        // Another commit takes the number.
        let mut scene = again(&f, &host, 200, doc, made).await;
        scene.prepend("kept").await;
        let prefix = Error::CursorInvalidPrefixMismatch(empty());
        refused(&mut peer, &call, prefix).await;
        let follower = follow(&host, Scope::Doc(doc)).await;
        assert_eq!(follower.held, scene.read(At::Tip).await.0);
        assert_eq!(follower.held.string(), "kept");
    });
}

#[test]
fn ipc_delivery_budget_reset() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|_, env| {
            // A commit of one op fits a row; one of twenty does not.
            env.options.delivery = DeliveryBudget {
                row_bytes: 512,
                ..DeliveryBudget::default()
            };
        });
        let mut scene = scene(&f, &host).await;
        let mut live = follow(&host, scene.scope()).await;
        let mut behind = follow(&host, scene.scope()).await;
        scene.prepend(&"a".repeat(100)).await;
        live.commit().await;
        behind.commit().await;
        let (cursor, fingerprint) = (behind.cursor.clone(), behind.fingerprint);
        drop(behind);
        let spans: Vec<(u32, u32, &str)> = (0..20).map(|i| (i * 2, 0, "b")).collect();
        scene.splice_all(&spans).await;
        let evicted = ErrorCode::CursorInvalidEvicted;
        assert_eq!(
            reset(&mut live.peer).await,
            (live.subscription, evicted, None)
        );
        let mut peer = peer(&host).await;
        let call = resume(scene.scope(), cursor, fingerprint);
        let gone = Error::CursorInvalidEvicted(empty());
        refused(&mut peer, &call, gone).await;
        let new = follow(&host, scene.scope()).await;
        assert_eq!(new.held, scene.read(At::Tip).await.0);
        assert_eq!(new.held.scalars.len(), 120);
    });
}

#[test]
fn ipc_resume_state_mismatch() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut scene = scene(&f, &host).await;
        let mut follower = follow(&host, scene.scope()).await;
        let older = follower.fingerprint;
        scene.prepend("a").await;
        follower.commit().await;
        let mut peer = peer(&host).await;
        let mismatch = Error::CursorInvalidStateMismatch(empty());
        for fingerprint in [older, [0; 32]] {
            let call = resume(scene.scope(), follower.cursor.clone(), fingerprint);
            refused(&mut peer, &call, mismatch.clone()).await;
        }
        let call = resume(scene.scope(), follower.cursor, follower.fingerprint);
        subscribe(&mut peer, &call).await;
        scene.prepend("b").await;
        let commit = installable(&mut peer).await;
        follower.held.apply(&commit.content);
        assert_eq!(follower.held.string(), "ba");
    });
}

const HOST_DIR: &str = "DEVE_STREAM_HOST";

/// Kills its own process on the engine thread, at the first answer after the
/// test has armed it.
struct Dies(PathBuf);

impl Hooks for Dies {
    fn reached(&self, point: Point) {
        if point == Point::Ready {
            println!("@ready");
            std::io::stdout().flush().unwrap();
        }
        if matches!(point, Point::Answer(_)) && self.0.exists() {
            // SAFETY: the signal ends this process, which the test owns.
            #[allow(unsafe_code)]
            unsafe {
                libc::raise(libc::SIGKILL);
            }
        }
    }
}

#[test]
#[ignore = "the host process of ipc_stream_kill_before_send"]
fn stream_host_child() {
    let Some(dir) = env::var_os(HOST_DIR).map(PathBuf::from) else {
        return;
    };
    println!(); // end libtest's own line
    let repo = deve_ledger::repo_id(&common::descriptor().root_key, &common::descriptor().nonce);
    let mut config = Config::new(dir.join("store"), repo, dir.join("device"));
    config.runtime_dir = Some(dir.join("run"));
    let mut env = Env::product().unwrap();
    env.hooks = Arc::new(Dies(dir.join("die")));
    host::run(config, env).unwrap();
}

/// The fixture's host in its own process, once it is ready.
fn spawn_host(f: &Fixture) -> Running {
    let mut command = Process::new(env::current_exe().unwrap());
    command
        .args(["--ignored", "--exact", "stream_host_child", "--nocapture"])
        .env(HOST_DIR, f.base.path());
    let mut running = Running::spawn(command);
    let out = running.child().stdout.take().unwrap();
    let (ready, said) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if line.ends_with("@ready") {
                let _ = ready.send(());
            }
        }
    });
    said.recv_timeout(WAIT).expect("the host is ready");
    running
}

async fn connect(f: &Fixture) -> Peer {
    let io = UnixStream::connect(f.socket()).await.unwrap();
    let mut client = Client::connect(io, &HostLimits::default(), f.repo, f.instance())
        .await
        .unwrap();
    client.call(&common::host::hello()).await.unwrap();
    client
}

#[test]
fn ipc_stream_kill_before_send() {
    run(async {
        let f = Fixture::initialized();
        let mut running = spawn_host(&f);
        let mut scene = Scene::new(&f, connect(&f).await).await;
        let mut follower = Follower::open(connect(&f).await, scene.scope()).await;
        let call = scene.splices(&[(0, 0, "written")]);
        let Call::Command(command) = &call else {
            unreachable!("a command")
        };
        let (id, digest) = (command.request_id, command.digest);
        fs::write(f.base.path().join("die"), []).unwrap();
        // The answer may or may not leave before the process dies.
        let _ = scene.peer.call(&call).await;
        // The subscriber sees its connection end, and nothing of the commit.
        let end = tokio::time::timeout(WAIT, follower.peer.next_event());
        assert!(end.await.expect("the connection ends").is_err());
        let killed = running.child().wait().unwrap();
        assert_eq!(killed.signal(), Some(libc::SIGKILL));
        let host = f.start();
        assert!(matches!(
            status(&host, id, digest).await,
            StatusOutcome::Receipt(r) if r.state == ReceiptState::Committed
        ));
        let mut back = peer(&host).await;
        let call = resume(scene.scope(), follower.cursor, follower.fingerprint);
        subscribe(&mut back, &call).await;
        let commit = installable(&mut back).await;
        follower.held.apply(&commit.content);
        assert_eq!(follower.held.string(), "written");
        install(&mut back, &commit).await;
        quiet(&mut back).await;
    });
}

/// An insert at the front of the document on top of `parent`, signed by the
/// granted device like the write that made `like`.
fn insert(f: &Fixture, like: &Op, parent: OpId, n: u8, text: &str) -> Vec<u8> {
    let op = Op {
        intent: IntentId([n; 16]),
        parents: [parent].into(),
        payload: Payload::Insert {
            pos: 0,
            text: text.into(),
        },
        ..like.clone()
    };
    let body = deve_ledger::encode(&op);
    let key = DeviceKey::open(&f.device).unwrap();
    let signature = key.sign(Domain::OpSig, &body).unwrap();
    deve_ledger::encode_frame(&body, &signature)
}

#[test]
fn ipc_resume_across_raise() {
    fn low() -> Options<'static> {
        let mut options = Options::default();
        options.limits.chars = 10;
        options
    }
    run(async {
        let f = Fixture::empty();
        f.create(low());
        let open = || Store::open(&f.store, f.repo, low(), &|| Some(2)).unwrap();
        f.grant_in(open());
        let (doc, head, cursor, fingerprint, mut held) = {
            let host = f.start_with(|_, env| env.options = low());
            let mut scene = scene(&f, &host).await;
            let mut follower = follow(&host, scene.scope()).await;
            scene.prepend("abc").await;
            follower.commit().await;
            (
                scene.doc,
                scene.head,
                follower.cursor,
                follower.fingerprint,
                follower.held,
            )
        };
        // Two ops the host's limit holds, delivered as a peer's would be.
        let mut store = open();
        let like = store.test_read().unwrap().op(&head).unwrap().unwrap();
        let mut parent = head;
        for (n, text) in [(1, "0123456789ABCDEF"), (2, "GHIJKLMNOPQRSTUV")] {
            let frame = insert(&f, &like, parent, n, text);
            parent = deve_ledger::op_id(deve_ledger::parse_frame(&frame).unwrap().body);
            let delivered = store.deliver(&frame, &|| Some(2)).unwrap();
            let held = matches!(
                delivered,
                Delivered::New(State::Held(Hold::CapacityExceeded | Hold::DependsOnHeld))
            );
            assert!(held, "{delivered:?}");
        }
        store.close().unwrap();
        // The raise admits both.
        let host = f.start();
        let mut back = peer(&host).await;
        subscribe(&mut back, &resume(Scope::Doc(doc), cursor, fingerprint)).await;
        let mut commits = 0;
        while held.scalars.len() < 35 {
            let commit = installable(&mut back).await;
            held.apply(&commit.content);
            install(&mut back, &commit).await;
            commits += 1;
            assert!(commits <= 2, "{}", held.string());
        }
        quiet(&mut back).await;
        let (read, _) = read_text(&mut peer(&host).await, doc, At::Tip).await;
        assert_eq!(held, read);
        assert_eq!(held.string().len(), 35);
    });
}

/// The `bytes` and cursor of the snapshot of `doc`, over a raw connection.
async fn measure_snapshot(host: &Host<'_>, doc: Scope) -> (u64, Token, Digest) {
    let (mut raw, _) = host.connected().await;
    raw_open(&mut raw, "open", doc, WINDOW).await;
    let pushes = until_push(&mut raw, "snapshot.end").await;
    let Push::SnapshotEnd(end) = pushes.last().unwrap().push() else {
        panic!("{pushes:?}")
    };
    (end.bytes, end.cursor.clone(), end.fingerprint)
}

#[test]
fn ipc_snapshot_too_large() {
    fn limited(bytes: u64) -> impl FnOnce(&mut Config, &mut Env) {
        move |config, _| config.limits.wire.snapshot_bytes = bytes
    }
    run(async {
        let f = Fixture::initialized();
        // The staged charge of one commit and of the snapshot that follows it.
        let (commit, snapshot, doc, cursor, fingerprint) = {
            let host = f.start();
            let mut scene = scene(&f, &host).await;
            scene.prepend(&"b".repeat(200)).await;
            let (_, cursor, fingerprint) = measure_snapshot(&host, scene.scope()).await;
            scene.prepend(&"a".repeat(10_000)).await;
            let (mut raw, _) = host.connected().await;
            let call = resume(scene.scope(), cursor.clone(), fingerprint);
            raw.call("resume", &call).await;
            answer(&mut raw, "resume").await;
            let pushes = until_push(&mut raw, "commit.end").await;
            let commit: u64 = pushes.iter().map(|p| p.staged).sum();
            let (snapshot, ..) = measure_snapshot(&host, scene.scope()).await;
            (commit, snapshot, scene.doc, cursor, fingerprint)
        };
        let replay = || resume(Scope::Doc(doc), cursor.clone(), fingerprint);
        // A commit of exactly the limit passes, and one byte less resets it.
        {
            let host = f.start_with(limited(commit));
            let mut at = peer(&host).await;
            subscribe(&mut at, &replay()).await;
            installable(&mut at).await;
        }
        {
            let host = f.start_with(limited(commit - 1));
            let mut under = peer(&host).await;
            let id = subscribe(&mut under, &replay()).await;
            let evicted = ErrorCode::CursorInvalidEvicted;
            assert_eq!(reset(&mut under).await, (id, evicted, None));
        }
        // Text over the limit is refused by the engine, before a part is built.
        {
            let host = f.start_with(limited(9_000));
            let mut under = peer(&host).await;
            let id = subscribe(&mut under, &replay()).await;
            let evicted = ErrorCode::CursorInvalidEvicted;
            assert_eq!(reset(&mut under).await, (id, evicted, None));
        }
        assert!(commit < snapshot);
        {
            let host = f.start_with(limited(snapshot));
            follow(&host, Scope::Doc(doc)).await;
        }
        let host = f.start_with(limited(snapshot - 1));
        let mut sub = peer(&host).await;
        let tree = subscribe(&mut sub, &open(Scope::Tree, WINDOW)).await;
        let first = installable(&mut sub).await;
        install(&mut sub, &first).await;
        let large = subscribe(&mut sub, &open(Scope::Doc(doc), WINDOW)).await;
        // Nothing of it is installed: the reset is all the client sees.
        let too_large = (large, ErrorCode::SnapshotTooLarge, Some(snapshot - 1));
        assert_eq!(reset(&mut sub).await, too_large);
        let mut scene = again(&f, &host, 300, doc, OpId([0; 32])).await;
        make(
            &f,
            &mut scene.peer,
            301,
            NodeKind::Dir,
            NodeId::ROOT,
            "d",
            &[],
        )
        .await;
        let next = installable(&mut sub).await;
        assert_eq!(next.subscription, tree);
        accepted(&mut sub, &Call::RepoStatus(Empty {})).await;
    });
}

/// A peer whose own number of subscriptions is `most`.
async fn holding(f: &Fixture, host: &Host<'_>, most: u32) -> Peer {
    let limits = HostLimits {
        subscriptions: most,
        ..host.limits.clone()
    };
    let io = host.stream().await;
    let mut c = Client::connect(io, &limits, f.repo, f.instance())
        .await
        .unwrap();
    accepted(&mut c, &hello()).await;
    c
}

#[test]
fn the_default_windows_fill_a_connection_before_the_subscription_count() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut sub = peer(&host).await;
        let minimum = host.limits.wire.window_min_bytes;
        assert_eq!(minimum, WINDOW);
        assert_eq!(host.limits.subscriptions, 8);
        let call = open(Scope::Tree, minimum);
        let first = subscribe(&mut sub, &call).await;
        for _ in 1..4 {
            subscribe(&mut sub, &call).await;
        }
        refused(
            &mut sub,
            &call,
            Error::ResourceExhaustedSubscriptions(Empty {}),
        )
        .await;
        accepted(&mut sub, &close(first)).await;
        subscribe(&mut sub, &call).await;
    });
}

#[test]
fn ipc_subscription_limits() {
    let full = Error::ResourceExhaustedSubscriptions(Empty {});
    let (by_count, by_total) = (full.clone(), full);
    // By the number of streams.
    run(async {
        let f = Fixture::initialized();
        {
            let host = f.start_with(|config, env| {
                small_windows(config, env);
                config.limits.subscriptions = 2;
            });
            let mut scene = scene(&f, &host).await;
            let follower = follow(&host, scene.scope()).await;
            let (cursor, fingerprint) = (follower.cursor, follower.fingerprint);
            // A peer that would hold more than the host admits, so that the
            // refusal is the host's.
            let mut sub = holding(&f, &host, 8).await;
            let first = subscribe(&mut sub, &open(Scope::Tree, SMALL)).await;
            let second = subscribe(&mut sub, &open(scene.scope(), SMALL)).await;
            for _ in 0..2 {
                let snapshot = installable(&mut sub).await;
                install(&mut sub, &snapshot).await;
            }
            let third = open(scene.scope(), SMALL);
            refused(&mut sub, &third, by_count.clone()).await;
            let call = resume(scene.scope(), cursor, fingerprint);
            refused(&mut sub, &call, by_count).await;
            // Those open go on.
            let base = [scene.head];
            make(
                &f,
                &mut scene.peer,
                300,
                NodeKind::Dir,
                NodeId::ROOT,
                "d",
                &base,
            )
            .await;
            let mut got = Vec::new();
            for _ in 0..2 {
                let commit = installable(&mut sub).await;
                got.push(commit.subscription);
                install(&mut sub, &commit).await;
            }
            got.sort();
            assert_eq!(got, [first, second]);
            accepted(&mut sub, &close(first)).await;
            subscribe(&mut sub, &third).await;
        }
        // By the windows together.
        let host = f.start_with(|config, _| {
            config.limits.window_total_bytes = 2 * u64::from(WINDOW);
        });
        let mut sub = peer(&host).await;
        let first = subscribe(&mut sub, &open(Scope::Tree, WINDOW)).await;
        let second = subscribe(&mut sub, &open(Scope::Tree, WINDOW)).await;
        let third = open(Scope::Tree, WINDOW);
        // Two of the eight streams allowed: only the windows together refuse
        // this open, and the resume below.
        refused(&mut sub, &third, by_total.clone()).await;
        let (mut other, _) = host.client().await;
        subscribe(&mut other, &open(Scope::Tree, WINDOW)).await;
        let held = installable(&mut other).await;
        let fingerprint = held.version.fingerprint;
        let call = resume(Scope::Tree, held.cursor, fingerprint);
        refused(&mut sub, &call, by_total).await;
        // Those open go on.
        for _ in 0..2 {
            let snapshot = installable(&mut sub).await;
            install(&mut sub, &snapshot).await;
        }
        let (mut writer, _) = host.client().await;
        let kind = NodeKind::Dir;
        make(&f, &mut writer, 301, kind, NodeId::ROOT, "e", &[]).await;
        let mut got = Vec::new();
        for _ in 0..2 {
            let commit = installable(&mut sub).await;
            got.push(commit.subscription);
            install(&mut sub, &commit).await;
        }
        got.sort();
        assert_eq!(got, [first, second]);
        accepted(&mut sub, &close(first)).await;
        subscribe(&mut sub, &third).await;
    });
}

#[test]
fn ipc_wide_scope_stream_refused() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut scene = scene(&f, &host).await;
        let (mut raw, _) = host.connected().await;
        let tree = raw_open(&mut raw, "open", Scope::Tree, WINDOW).await;
        until_push(&mut raw, "snapshot.end").await;
        let follower = follow(&host, scene.scope()).await;
        let unsupported = invalid("scope", ParamRule::Unsupported);
        for (i, scope) in [Scope::Repository, Scope::Docs(vec![scene.doc])]
            .into_iter()
            .enumerate()
        {
            let wide = [
                open(scope.clone(), WINDOW),
                resume(scope, follower.cursor.clone(), follower.fingerprint),
            ];
            for (j, call) in wide.iter().enumerate() {
                let id = format!("w{i}{j}");
                raw.call(&id, call).await;
                raw.error(Some(&id), unsupported.clone()).await;
            }
        }
        // The stream that was open goes on.
        make(
            &f,
            &mut scene.peer,
            300,
            NodeKind::Dir,
            NodeId::ROOT,
            "d",
            &[],
        )
        .await;
        let pushes = until_push(&mut raw, "commit.end").await;
        assert!(pushes.iter().all(|p| p.subscription == tree));
    });
}

#[test]
fn ipc_token_damaged() {
    fn flipped(token: &Token) -> Token {
        let mut bytes = token.0.clone();
        *bytes.last_mut().unwrap() ^= 1;
        Bytes(bytes)
    }
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|config, _| config.reads.units.view = 1);
        let mut scene = scene(&f, &host).await;
        make(
            &f,
            &mut scene.peer,
            300,
            NodeKind::Doc,
            NodeId::ROOT,
            "two",
            &[],
        )
        .await;
        let mut follower = follow(&host, scene.scope()).await;
        let cursor = follower.cursor.clone();
        let view = |scope: Scope, at: At, page: Option<Token>| {
            Call::ViewGet(ViewGet {
                branch: BranchId::MAIN,
                at,
                scope,
                page,
            })
        };
        let mut peer = peer(&host).await;
        let response = peer.call(&view(Scope::Tree, At::Tip, None)).await.unwrap();
        let Response::Result(Reply::ViewGet(first)) = response else {
            panic!("{response:?}")
        };
        let at = At::FrontierRef(first.version.frontier_ref);
        let page = first.next.expect("a second page");
        // A cursor: damaged, of another kind, of an unknown version.
        let versioned = altered(&cursor, |body| body[0] += 1);
        let token = invalid("cursor", ParamRule::Token);
        for wrong in [flipped(&cursor), page.clone(), versioned] {
            let call = resume(scene.scope(), wrong, follower.fingerprint);
            refused(&mut peer, &call, token.clone()).await;
        }
        // The applied cursor of an ack: damaged, or of another scope.
        let (mut tree, _) = host.client().await;
        subscribe(&mut tree, &open(Scope::Tree, WINDOW)).await;
        let tree = installable(&mut tree).await.cursor;
        let token = invalid("applied_cursor", ParamRule::Token);
        for wrong in [flipped(&cursor), page.clone(), tree] {
            let call = ack(follower.subscription, 0, Some(wrong));
            refused(&mut follower.peer, &call, token.clone()).await;
        }
        // A page token: damaged, of another kind, of another query.
        let token = invalid("page", ParamRule::Token);
        for wrong in [flipped(&page), cursor.clone()] {
            let call = view(Scope::Tree, at.clone(), Some(wrong));
            refused(&mut peer, &call, token.clone()).await;
        }
        let other = view(scene.scope(), at.clone(), Some(page.clone()));
        refused(&mut peer, &other, token.clone()).await;
        // A third node moves the tree to another version.
        let kind = NodeKind::Dir;
        make(&f, &mut scene.peer, 301, kind, NodeId::ROOT, "d", &[]).await;
        let response = peer.call(&view(Scope::Tree, At::Tip, None)).await.unwrap();
        let Response::Result(Reply::ViewGet(moved)) = response else {
            panic!("{response:?}")
        };
        let moved = At::FrontierRef(moved.version.frontier_ref);
        assert_ne!(moved, at);
        let other = view(Scope::Tree, moved, Some(page.clone()));
        refused(&mut peer, &other, token).await;
        // Each undamaged one still works.
        accepted(&mut peer, &view(Scope::Tree, at, Some(page))).await;
        let call = ack(follower.subscription, 0, Some(cursor.clone()));
        accepted(&mut follower.peer, &call).await;
        let call = resume(scene.scope(), cursor, follower.fingerprint);
        subscribe(&mut peer, &call).await;
    });
}

/// The least bytes a registry of one slot accepts.
fn one_slot() -> usize {
    let limits = |bytes| VersionLimits { entries: 1, bytes };
    let fits = (0..4096).find(|&bytes| Versions::new(limits(bytes)).is_ok());
    fits.expect("a slot under 4 KiB")
}

/// Insert `text` at the front, on `base`.
async fn send(
    f: &Fixture,
    scene: &mut Scene<'_>,
    n: u16,
    base: CommandBase,
    merge: bool,
    text: &'static str,
) -> OpId {
    let mut id = [0; 16];
    id[..2].copy_from_slice(&n.to_be_bytes());
    let edit = Command::DocEdit {
        doc: scene.doc,
        base,
        merge,
        input: EditInput::Splices(vec![Splice {
            pos: 0,
            len: 0,
            text,
        }]),
    };
    let mut call = command(f, 0, edit);
    call.request_id = id;
    committed(scene.peer.call(&Call::Command(call)).await.unwrap())
}

/// An edit that stays concurrent with what was written since `base`.
async fn merged(
    f: &Fixture,
    scene: &mut Scene<'_>,
    n: u16,
    base: OpId,
    text: &'static str,
) -> OpId {
    let mut intent = [0; 16];
    intent[..2].copy_from_slice(&n.to_be_bytes());
    let base = CommandBase {
        branch: BranchId::MAIN,
        base: [base].into(),
        intent: IntentId(intent),
    };
    send(f, scene, n, base, true, text).await
}

#[test]
fn ipc_stream_version_reset() {
    run(async {
        let f = Fixture::initialized();
        // One slot, with room for the IDs of two heads.
        let host = f.start_with(|config, _| {
            config.reads.versions = VersionLimits {
                entries: 1,
                bytes: one_slot() + 2 * 32,
            };
        });
        let mut scene = scene(&f, &host).await;
        let made = scene.head;
        let mut sub = peer(&host).await;
        let id = subscribe(&mut sub, &open(scene.scope(), WINDOW)).await;
        let snapshot = installable(&mut sub).await;
        let mut held = HeldText::default();
        held.apply(&snapshot.content);
        install(&mut sub, &snapshot).await;
        // Two edits merged from the first version leave three heads. Each commit
        // is taken before the next edit: a reset drops what was not taken.
        scene.edit(0, 0, "a").await;
        let mut heads = vec![scene.head];
        for (n, name) in [(300, "b"), (301, "c")] {
            let commit = installable(&mut sub).await;
            held.apply(&commit.content);
            install(&mut sub, &commit).await;
            heads.push(merged(&f, &mut scene, n, made, name).await);
        }
        let versions = ErrorCode::ResourceExhaustedVersions;
        assert_eq!(reset(&mut sub).await, (id, versions, None));
        // The last installed state stands: the reset brought nothing.
        assert_eq!(held.scalars.len(), 2);
        // A write on all of them leaves one head.
        let all = CommandBase {
            branch: BranchId::MAIN,
            base: heads.into_iter().collect(),
            intent: IntentId([7; 16]),
        };
        send(&f, &mut scene, 302, all, false, "d").await;
        subscribe(&mut sub, &open(scene.scope(), WINDOW)).await;
        let snapshot = installable(&mut sub).await;
        held.apply(&snapshot.content);
        assert_eq!(held, scene.read(At::Tip).await.0);
        assert_eq!(held.scalars.len(), 4);
    });
}
