//! Streams through the deployed host: what is delivered, in what order and at
//! what rate.
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture,
    host::{Raw, command, grant::AUTHOR, run},
    reads::{committed, make, node, splice},
    streams::*,
};
use deve_app::host::{Config, Env, Point};
use deve_ledger::store::DeliveryBudget;
use deve_model::{
    BranchId, IntentId, NodeId, NodeKind, OpId,
    json::{self, Encode, Incoming},
    request::{Command, CommandBase, CommandV1, EditInput, RequestForm, RequestV1, Splice},
    wire::*,
};
use deve_protocol::{
    client::{Content, Response},
    limits::HostLimits,
    parts::UploadPlan,
};
use std::{
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

fn watched(watch: &Watch) -> impl FnOnce(&mut Config, &mut Env) {
    let hooks = Arc::new(watch.clone());
    move |config, env| {
        small_windows(config, env);
        env.hooks = hooks;
    }
}

/// What a client holds after an install equals another connection's read at the
/// installed version.
async fn assert_installed(
    scene: &mut Scene<'_>,
    done: &deve_protocol::client::Installable,
    held: &HeldText,
) {
    let heads = done.version.heads.clone().expect("a narrow version");
    let at = At::Frontier(heads.into_iter().collect());
    let (read, version) = scene.read(at).await;
    assert_eq!(*held, read);
    assert_eq!(done.version.fingerprint, version.fingerprint);
    assert_eq!(done.version.heads, version.heads);
    let by_ref = At::FrontierRef(done.version.frontier_ref);
    assert_eq!(*held, scene.read(by_ref).await.0);
}

fn parts(content: &Content) -> usize {
    match content {
        Content::Snapshot(parts) => parts.len(),
        Content::Commit(parts) => parts.len(),
    }
}

#[test]
fn ipc_stream_install() {
    run(async {
        let f = Fixture::initialized();
        // Without resident views every page replays, and shows the same.
        let host = f.start_with(|config, env| {
            small_windows(config, env);
            config.view_budget = 0;
        });
        let mut scene = Scene::new(&f, host.client().await.0).await;
        scene.prepend(&"é𐀀 plain ".repeat(3000)).await;
        let (mut sub, _) = host.client().await;
        subscribe(&mut sub, &open(scene.scope(), SMALL)).await;
        let snapshot = installable(&mut sub).await;
        assert!(parts(&snapshot.content) > 1);
        let mut held = HeldText::default();
        held.apply(&snapshot.content);
        assert_installed(&mut scene, &snapshot, &held).await;
        install(&mut sub, &snapshot).await;
        // A deletion in the middle and a long insert there.
        scene.edit(7, 5, &"zzz\"\n".repeat(6000)).await;
        let commit = installable(&mut sub).await;
        assert!(parts(&commit.content) > 1);
        held.apply(&commit.content);
        assert_eq!(
            commit.message,
            snapshot.message + parts(&commit.content) as u64 + 1
        );
        assert_installed(&mut scene, &commit, &held).await;
        install(&mut sub, &commit).await;
        quiet(&mut sub).await;
    });
}

#[test]
fn ipc_stream_install_tree() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut scene = Scene::new(&f, host.client().await.0).await;
        let (mut sub, _) = host.client().await;
        subscribe(&mut sub, &open(Scope::Tree, WINDOW)).await;
        let snapshot = installable(&mut sub).await;
        let mut held = HeldTree::default();
        held.apply(&snapshot.content);
        assert_eq!(held, read_tree(&mut scene.peer).await);
        install(&mut sub, &snapshot).await;
        let dir = make(
            &f,
            &mut scene.peer,
            300,
            NodeKind::Dir,
            NodeId::ROOT,
            "d",
            &[],
        )
        .await;
        let under = node(dir);
        let base = [dir];
        let inner = make(
            &f,
            &mut scene.peer,
            301,
            NodeKind::Doc,
            under,
            "inner",
            &base,
        )
        .await;
        // A change of a node the stream holds: it starts from where that was.
        let renamed = Command::TreeRename {
            node: node(inner),
            base: CommandBase {
                branch: BranchId::MAIN,
                base: [inner].into(),
                intent: IntentId([7; 16]),
            },
            name: "renamed",
        };
        let mut call = command(&f, 0, renamed);
        call.request_id = [7; 16];
        committed(scene.peer.call(&Call::Command(call)).await.unwrap());
        for _ in 0..3 {
            let commit = installable(&mut sub).await;
            held.apply(&commit.content);
            install(&mut sub, &commit).await;
        }
        assert_eq!(held, read_tree(&mut scene.peer).await);
        assert_eq!(held.nodes.len(), 3);
        quiet(&mut sub).await;
    });
}

#[test]
fn ipc_subscription_credit() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(small_windows);
        let mut scene = Scene::new(&f, host.client().await.0).await;
        scene.prepend(&"a".repeat(60_000)).await;
        let (mut raw, _) = host.connected().await;
        let id = raw_open(&mut raw, "open", scene.scope(), SMALL).await;
        let mut content = String::new();
        let mut rounds = 0;
        loop {
            // With no credit returned, what arrives is at most one window.
            let pushes = burst(&mut raw).await;
            assert!(!pushes.is_empty(), "round {rounds}");
            let sent = wire_bytes(&pushes);
            assert!(sent <= SMALL as usize, "round {rounds}: {sent}");
            content.push_str(&text_of(&pushes));
            let last = pushes.last().unwrap();
            if last.name == "snapshot.end" {
                break;
            }
            raw.call("ack", &ack(id, last.message, None)).await;
            let (text, before) = answer(&mut raw, "ack").await;
            assert!(before.is_empty(), "{before:?}");
            common::host::result(&text, "ack", Method::StreamAck);
            rounds += 1;
            assert!(rounds < 64, "a runaway");
        }
        assert!(rounds >= 3, "{rounds}");
        assert_eq!(content, "a".repeat(60_000));
    });
}

#[test]
fn ipc_subscriber_queue_bound() {
    run(async {
        let f = Fixture::initialized();
        let watch = Watch::default();
        let host = f.start_with(|config, env| {
            watched(&watch)(config, env);
            config.view_budget = 0;
        });
        let mut scene = Scene::new(&f, host.client().await.0).await;
        let (mut raw, _) = host.connected().await;
        let id = raw_open(&mut raw, "open", scene.scope(), SMALL).await;
        // The answer comes before the snapshot's cut, which must not hold a commit.
        watch.until(Point::Page(0), 1).await;
        // Nothing is read and nothing is acknowledged from here on.
        for _ in 0..20 {
            scene.prepend("x").await;
        }
        let first = watch.settled(Point::Page(0)).await;
        for _ in 0..40 {
            scene.prepend("x").await;
        }
        // Forty more commits ask the engine for nothing more.
        assert_eq!(watch.settled(Point::Page(0)).await, first);
        // At most: two pushes and the empty page at the tip for the snapshot and for each
        // of the first twenty commits, and the push that finds no credit. A run only joins
        // pushes into one turn, so this holds with runs: a turn pushes, finds the tip or
        // finds no credit.
        assert!((2..=3 * 21 + 1).contains(&first), "{first}");
        // Nothing was lost: reading on gets every commit once.
        let (mut commits, mut rounds) = (0, 0);
        while commits < 60 {
            let pushes = burst(&mut raw).await;
            let sent = wire_bytes(&pushes);
            assert!(sent <= SMALL as usize, "{sent}");
            commits += pushes.iter().filter(|p| p.name == "commit.end").count();
            let last = pushes.last().unwrap().message;
            raw.call("ack", &ack(id, last, None)).await;
            let (_, before) = answer(&mut raw, "ack").await;
            assert!(before.is_empty(), "{before:?}");
            rounds += 1;
            assert!(rounds < 64, "a runaway: {commits} commits");
        }
        assert_eq!(commits, 60);
        assert!(drain(&mut raw).await.is_empty());
    });
}

#[test]
fn ipc_slow_subscriber_transactions() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(|config, env| {
            small_windows(config, env);
            // A log that keeps under twenty commits of one op each.
            env.options.delivery = DeliveryBudget {
                total_bytes: 3 << 10,
                ..DeliveryBudget::default()
            };
        });
        let mut scene = Scene::new(&f, host.client().await.0).await;
        let (mut raw, _) = host.connected().await;
        let id = raw_open(&mut raw, "open", scene.scope(), SMALL).await;
        let snapshot = drain(&mut raw).await;
        raw.call("ack", &ack(id, snapshot.last().unwrap().message, None))
            .await;
        answer(&mut raw, "ack").await;
        // Enough commits to fill the window, few enough for the log to keep.
        for _ in 0..10 {
            scene.prepend(&"y".repeat(1000)).await;
        }
        let stalled = burst(&mut raw).await;
        let delivered = stalled.iter().filter(|p| p.name == "commit.end").count();
        assert!((1..10).contains(&delivered), "{delivered}");
        assert!(stalled.iter().all(|p| p.name != "stream.reset"));
        // The subscriber stays at its window, and the writer goes on well past
        // the log.
        for _ in 0..50 {
            scene.prepend(&"y".repeat(1000)).await;
        }
        assert!(drain(&mut raw).await.is_empty());
        // Credit returns. The next commit is gone from the log: a stream that
        // had held a read transaction would still see it.
        raw.call("ack", &ack(id, stalled.last().unwrap().message, None))
            .await;
        let (_, mut after) = answer(&mut raw, "ack").await;
        after.extend(burst(&mut raw).await);
        let reset = after.last().expect("the reset");
        let Push::StreamReset(r) = reset.push() else {
            panic!("{reset:?}")
        };
        assert_eq!(r.code, ErrorCode::CursorInvalidEvicted);
    });
}

#[test]
fn ipc_stream_run_ends_at_a_replay() {
    const BEHIND: usize = 20;
    run(async {
        let f = Fixture::initialized();
        let watch = Watch::default();
        let host = f.start_with(|config, env| {
            watched(&watch)(config, env);
            config.view_budget = 0;
        });
        let mut scene = Scene::new(&f, host.client().await.0).await;
        let (mut raw, _) = host.connected().await;
        let (left, _) = leave(&mut raw, scene.scope()).await;
        for _ in 0..BEHIND {
            scene.prepend("x").await;
        }
        let before = watch.settled(Point::Page(0)).await;
        let got = resumed(&mut raw, &[left], SMALL, BEHIND).await;
        let ends = |p: &&String| p.contains("\"commit.end\"");
        assert_eq!(got[0].iter().filter(ends).count(), BEHIND);
        // Every commit's page replayed the document: each had a turn of its
        // own, between which other connections' jobs go.
        let turns = watch.settled(Point::Page(0)).await - before;
        assert!(turns >= BEHIND, "{turns} turns for {BEHIND} replays");
    });
}

#[test]
fn ipc_stream_keeps_up() {
    const BEHIND: usize = 40;
    // Far more than the writer makes before the stream has caught up.
    const MOST_WRITES: usize = 400;
    run(async {
        let f = Fixture::initialized();
        let watch = Watch::default();
        let host = f.start_with(watched(&watch));
        let mut scene = Scene::new(&f, host.client().await.0).await;
        let (mut raw, _) = host.connected().await;
        let (left, _) = leave(&mut raw, scene.scope()).await;
        // Each write's last op: the version of the commit it makes.
        let mut ops = Vec::new();
        for _ in 0..BEHIND {
            ops.push(scene.prepend("x").await);
        }
        let ends = |pushes: &[Pushed]| -> Vec<Vec<OpId>> {
            let ended = pushes.iter().filter(|p| p.name == "commit.end");
            ended
                .map(|p| match p.push() {
                    Push::CommitEnd(end) => end.version.heads.clone().expect("a narrow version"),
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        // The stream comes back that far behind, while the writer goes on.
        let caught_up = Cell::new(false);
        let before = watch.count(Point::Page(0));
        let ((written, turns_at_stop), mut got) = both(
            async {
                let mut written = Vec::new();
                while !caught_up.get() {
                    assert!(written.len() < MOST_WRITES, "the stream does not catch up");
                    written.push(scene.prepend("y").await);
                }
                (written, watch.count(Point::Page(0)))
            },
            async {
                let call = resume(left.scope.clone(), left.cursor.clone(), left.fingerprint);
                raw.call("resume", &call).await;
                let (_, pushes) = answer(&mut raw, "resume").await;
                let mut got = ends(&pushes);
                while got.len() < BEHIND {
                    got.extend(ends(&[push(&mut raw).await]));
                }
                // What it was behind came in a few turns, of up to 16 pushes
                // each where a commit is a part and an end: far fewer than its
                // 80 pushes.
                let turns = watch.count(Point::Page(0)) - before;
                assert!(turns <= 10, "{turns} turns for {BEHIND} commits");
                caught_up.set(true);
                got
            },
        )
        .await;
        // The writer has stopped, and the tip is a few turns away.
        ops.extend(written);
        for _ in 0..2 * (BEHIND + MOST_WRITES) {
            if got.len() == ops.len() {
                break;
            }
            got.extend(ends(&[push(&mut raw).await]));
        }
        let turns = watch.count(Point::Page(0)) - turns_at_stop;
        let expected: Vec<_> = ops.iter().map(|&op| vec![op]).collect();
        assert_eq!(got, expected);
        let writes = ops.len() - BEHIND;
        // The writer went on meanwhile: over a still log the checks above
        // would show nothing of a moving tip.
        assert!(writes >= 3, "{writes} writes while the stream caught up");
        assert!(
            turns <= 4,
            "{turns} turns after the last of {writes} writes"
        );
    });
}

#[test]
fn ipc_snapshot_handover() {
    run(async {
        let f = Fixture::initialized();
        let watch = Watch::default();
        // One push a turn, so that a turn ends between the cut and the first
        // page.
        let host = f.start_with(|config, env| {
            watched(&watch)(config, env);
            config.limits.run_pushes = 1;
        });
        let mut scene = Scene::new(&f, host.client().await.0).await;
        // More than one part at this window.
        let before = "before ".repeat(6_000);
        let cut = scene.prepend(&before).await;
        let (mut sub, _) = host.client().await;
        // The engine stops once it has handed over snapshot.begin: the cut is
        // taken and no page is kept.
        let release = watch.hold(Point::Page(0));
        subscribe(&mut sub, &open(scene.scope(), SMALL)).await;
        watch.until(Point::Page(0), 1).await;
        // The stream's next pull is queued; what comes after it is the write.
        let queued = watch.settled(Point::Queued).await;
        let mark = watch.log().len();
        let (op, ()) = both(scene.prepend("after "), async {
            watch.until(Point::Queued, queued + 1).await;
            release.send(()).unwrap();
        })
        .await;
        let snapshot = installable(&mut sub).await;
        let mut held = HeldText::default();
        held.apply(&snapshot.content);
        assert!(parts(&snapshot.content) > 1, "{}", parts(&snapshot.content));
        assert_eq!(held.string(), before);
        // At the version of the cut, not of the write that came between.
        assert_eq!(snapshot.version.heads, Some(vec![cut]));
        assert_installed(&mut scene, &snapshot, &held).await;
        install(&mut sub, &snapshot).await;
        let commit = installable(&mut sub).await;
        held.apply(&commit.content);
        assert_eq!(held.string(), format!("after {before}"));
        assert_eq!(held.scalars[0].1, op);
        assert_installed(&mut scene, &commit, &held).await;
        install(&mut sub, &commit).await;
        quiet(&mut sub).await;
        // The write that waited went before the next page.
        let log = watch.log()[mark..].to_vec();
        let write = log.iter().position(|p| matches!(p, Point::Answer(_)));
        let page = log.iter().position(|p| matches!(p, Point::Page(_)));
        assert!(write.unwrap() < page.unwrap(), "{log:?}");
        // The snapshot's cursor gives that commit and nothing else.
        let (mut again, _) = host.client().await;
        let call = resume(
            scene.scope(),
            snapshot.cursor.clone(),
            snapshot.version.fingerprint,
        );
        subscribe(&mut again, &call).await;
        let resumed = installable(&mut again).await;
        let mut other = HeldText::default();
        other.apply(&snapshot.content);
        other.apply(&resumed.content);
        assert_eq!(other, held);
        assert_eq!(resumed.version.fingerprint, commit.version.fingerprint);
        install(&mut again, &resumed).await;
        quiet(&mut again).await;
    });
}

#[test]
fn ipc_snapshot_before_cut() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(small_windows);
        let mut scene = Scene::new(&f, host.client().await.0).await;
        let (mut sub, _) = host.client().await;
        scene.prepend("in the cut").await;
        subscribe(&mut sub, &open(scene.scope(), SMALL)).await;
        let snapshot = installable(&mut sub).await;
        let mut held = HeldText::default();
        held.apply(&snapshot.content);
        assert_eq!(held.string(), "in the cut");
        install(&mut sub, &snapshot).await;
        quiet(&mut sub).await;
        scene.prepend("next ").await;
        let commit = installable(&mut sub).await;
        held.apply(&commit.content);
        assert_eq!(held.string(), "next in the cut");
        install(&mut sub, &commit).await;
        quiet(&mut sub).await;
    });
}

#[test]
fn ipc_snapshot_before_ack() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(small_windows);
        let mut scene = Scene::new(&f, host.client().await.0).await;
        scene.prepend("one").await;
        let (mut sub, _) = host.client().await;
        subscribe(&mut sub, &open(scene.scope(), SMALL)).await;
        let snapshot = installable(&mut sub).await;
        // The snapshot has ended and is not acknowledged.
        scene.prepend("two ").await;
        install(&mut sub, &snapshot).await;
        let mut held = HeldText::default();
        held.apply(&snapshot.content);
        let commit = installable(&mut sub).await;
        held.apply(&commit.content);
        assert_eq!(held.string(), "two one");
        install(&mut sub, &commit).await;
        quiet(&mut sub).await;
    });
}

#[test]
fn ipc_stream_multipart_window() {
    const SCALARS: usize = 1_048_000;
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut scene = Scene::new(&f, host.client().await.0).await;
        let (mut sub, _) = host.client().await;
        subscribe(&mut sub, &open(scene.scope(), WINDOW)).await;
        let snapshot = installable(&mut sub).await;
        assert_eq!(parts(&snapshot.content), 0);
        install(&mut sub, &snapshot).await;
        let text = String::leak("\0".repeat(SCALARS));
        let edit = Command::DocEdit {
            doc: scene.doc,
            base: CommandBase {
                branch: BranchId::MAIN,
                base: [scene.head].into(),
                intent: IntentId([9; 16]),
            },
            merge: false,
            input: EditInput::Splices(vec![Splice {
                pos: 0,
                len: 0,
                text,
            }]),
        };
        let request = RequestV1 {
            repo: f.repo,
            form: RequestForm::Command(CommandV1::new(AUTHOR, edit).unwrap()),
        };
        let plan = UploadPlan::write(f.key(), [9; 16], &request).unwrap();
        let op = committed(scene.peer.upload(&plan).await.unwrap());
        let commit = installable(&mut sub).await;
        let Content::Commit(sent) = &commit.content else {
            panic!("a commit")
        };
        assert_eq!(sent.len(), 3);
        let mut held = HeldText::default();
        held.apply(&commit.content);
        assert_eq!(held.scalars.len(), SCALARS);
        let whole = held.scalars.iter().enumerate();
        let mut wrong = whole.filter(|(i, s)| **s != ('\0', op, *i as u32, AUTHOR));
        assert_eq!(wrong.next(), None);
        // One commit, so one cursor: acknowledged once, and nothing follows.
        install(&mut sub, &commit).await;
        quiet(&mut sub).await;
    });
}

/// A client may acknowledge nothing before the first part, `snapshot.begin`
/// included: the host builds that part no larger than what the begin leaves of
/// the window.
#[test]
fn ipc_snapshot_first_part_fits_beside_begin() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(small_windows);
        let mut scene = Scene::new(&f, host.client().await.0).await;
        // A page of the view as it is, six bytes a scalar on the wire.
        scene.prepend(&"\u{1}".repeat(16 << 10)).await;
        // How long the begin and the first part are in a wide window.
        let (mut wide, _) = host.connected().await;
        raw_open(&mut wide, "open", scene.scope(), WINDOW).await;
        let first = [push(&mut wide).await, push(&mut wide).await];
        // One byte too narrow for the two.
        let window = wire_bytes(&first) - 1;
        let (mut raw, _) = host.connected().await;
        raw_open(&mut raw, "open", scene.scope(), window as u32).await;
        let sent = [push(&mut raw).await, push(&mut raw).await];
        assert_eq!(
            sent.each_ref().map(|p| p.name),
            ["snapshot.begin", "snapshot.part"]
        );
        assert!(wire_bytes(&sent) <= window);
    });
}

#[test]
fn ipc_close_snapshot() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(small_windows);
        let mut scene = Scene::new(&f, host.client().await.0).await;
        scene.prepend(&"a".repeat(60_000)).await;
        let other = make(
            &f,
            &mut scene.peer,
            200,
            NodeKind::Doc,
            NodeId::ROOT,
            "two",
            &[],
        )
        .await;
        let (mut raw, _) = host.connected().await;
        let large = raw_open(&mut raw, "large", scene.scope(), SMALL).await;
        let small = raw_open_after(&mut raw, "small", Scope::Doc(node(other)), SMALL).await;
        assert!(small.1.iter().all(|p| p.subscription == large));
        let small = small.0;
        // The first snapshot stalls at its window and the second waits.
        let stalled = drain(&mut raw).await;
        assert!(stalled.iter().all(|p| p.subscription == large));
        assert!(stalled.iter().all(|p| p.name != "snapshot.end"));
        let (f, doc, head) = (scene.f, node(other), other);
        let text = splice(f, &mut scene.peer, 201, doc, head, (0, 0), "while waiting").await;
        assert!(drain(&mut raw).await.is_empty());
        raw.call("close", &close(large)).await;
        let (reply, before) = answer(&mut raw, "close").await;
        common::host::result(&reply, "close", Method::StreamClose);
        assert!(before.iter().all(|p| p.subscription == large));
        let second = until_push(&mut raw, "snapshot.end").await;
        assert!(second.iter().all(|p| p.subscription == small), "{second:?}");
        assert_eq!(second.first().unwrap().name, "snapshot.begin");
        let Push::SnapshotEnd(end) = second.last().unwrap().push() else {
            panic!("{second:?}")
        };
        // Its cut was taken after the close: it holds the commit made while it
        // waited.
        let (read, version) = read_text(&mut scene.peer, doc, At::Tip).await;
        assert_eq!(text_of(&second), "while waiting");
        assert_eq!(read.string(), "while waiting");
        assert_eq!(read.scalars[0].1, text);
        assert_eq!(end.fingerprint, version.fingerprint);
    });
}

/// Open while another stream's pushes may be arriving.
async fn raw_open_after(raw: &mut Raw, id: &str, scope: Scope, window: u32) -> (u32, Vec<Pushed>) {
    raw.call(id, &open(scope, window)).await;
    let (text, before) = answer(raw, id).await;
    let Reply::StreamOpen(s) = common::host::result(&text, id, Method::StreamOpen) else {
        panic!("{text}")
    };
    (s.subscription, before)
}

/// Pseudo-random numbers for a generated history, the same on every run.
struct Draws(u64);

impl Draws {
    fn below(&mut self, n: u64) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        u32::try_from(self.0 % n).unwrap()
    }
}

/// Where a stream was left: what `stream.resume` asks for.
struct Left {
    scope: Scope,
    cursor: Token,
    fingerprint: Digest,
}

/// Open a stream, take its snapshot and close it again.
async fn leave(raw: &mut Raw, scope: Scope) -> (Left, Vec<Pushed>) {
    let subscription = raw_open(raw, "open", scope.clone(), WINDOW).await;
    let snapshot = until_push(raw, "snapshot.end").await;
    let Push::SnapshotEnd(end) = snapshot.last().unwrap().push() else {
        panic!("{snapshot:?}")
    };
    let left = Left {
        scope,
        cursor: end.cursor.clone(),
        fingerprint: end.fingerprint,
    };
    raw.call("close", &close(subscription)).await;
    answer(raw, "close").await;
    (left, snapshot)
}

/// Gives `take` the parts among `pushes`: the pushes that hold content.
fn parts_of(pushes: &[String], mut take: impl FnMut(&Push<'_>)) {
    for text in pushes {
        let Ok(Incoming::Push(push)) = json::incoming(text) else {
            continue;
        };
        if matches!(push, Push::SnapshotPart(_) | Push::StreamPart(_)) {
            take(&push);
        }
    }
}

/// One command of these splices, which makes one commit. A replacement makes a
/// deletion and an insert that are concurrent, so the edit is based on all the
/// heads of the document as it stands.
async fn write(scene: &mut Scene<'_>, splices: &[(u32, u32, &str)]) {
    let (_, version) = scene.read(At::Tip).await;
    let heads = version.heads.expect("a narrow version");
    scene.n += 1;
    let call = splice_on(scene.f, scene.n, scene.doc, &heads, splices);
    scene.head = committed_many(scene.peer.call(&call).await.unwrap());
}

/// The last op of a committed write.
fn committed_many(response: Response<'_>) -> OpId {
    let Response::Result(Reply::Command(answer)) = response else {
        panic!("an answer: {response:?}")
    };
    let WriteOutcome::Receipt(receipt) = answer.outcome else {
        panic!("a receipt")
    };
    assert_eq!(receipt.state, ReceiptState::Committed);
    receipt.ops.last().expect("an op").op
}

/// Twelve commits: edits of every size at any place, two places at once, an
/// insert of several messages' length, and new nodes.
async fn history(scene: &mut Scene<'_>, seed: u64) -> Vec<String> {
    let mut draws = Draws(seed);
    let mut len = 0;
    // The fingerprint a read of the document gives after each commit.
    let mut read = Vec::new();
    for step in 0..12u32 {
        match draws.below(5) {
            0 => {
                let name = String::leak(format!("n{seed}-{step}"));
                scene.n += 1;
                let (f, n) = (scene.f, scene.n);
                make(
                    f,
                    &mut scene.peer,
                    n,
                    NodeKind::Doc,
                    NodeId::ROOT,
                    name,
                    &[],
                )
                .await;
            }
            1 => {
                let text = worded(step, 9_000 + draws.below(9_000) as usize);
                let pos = draws.below(u64::from(len) + 1);
                write(scene, &[(pos, 0, &text)]).await;
                len += text.chars().count() as u32;
            }
            2 => {
                let ends = (worded(step, 1), worded(step, 2) + "\u{1}");
                write(scene, &[(0, 0, &ends.0), (len, 0, &ends.1)]).await;
                len += 4;
            }
            _ => {
                let pos = draws.below(u64::from(len) + 1);
                let delete = draws.below(u64::from((len - pos).min(300)) + 1);
                let text = worded(step, draws.below(200) as usize + 1);
                write(scene, &[(pos, delete, &text)]).await;
                len = len - delete + text.chars().count() as u32;
            }
        }
        read.push(scene.read(At::Tip).await.1.fingerprint.to_json());
    }
    read
}

/// `n` scalars that say where they are: a part put in the wrong place, or of
/// another step, shows.
fn worded(step: u32, n: usize) -> String {
    let words = (0..).map(|i| format!("é{step}.{i} "));
    let scalars = words.flat_map(|w| w.chars().collect::<Vec<_>>());
    scalars.take(n).collect()
}

/// The fingerprint of each `commit.end`, as it was sent.
fn committed_at(pushes: &[String]) -> Vec<String> {
    let ends = pushes.iter().filter_map(|text| {
        let push: serde_json::Value = serde_json::from_str(text).unwrap();
        (push["method"] == "commit.end")
            .then(|| push["params"]["version"]["fingerprint"].to_string())
    });
    ends.collect()
}

/// The push without the one thing a restarted host does not repeat: the
/// handle it registers a version under.
fn without_handle(text: String) -> String {
    const HANDLE: &str = "\"frontier_ref\":\"";
    let Some(at) = text.find(HANDLE) else {
        return text;
    };
    let from = at + HANDLE.len();
    let to = from + text[from..].find('"').expect("a closing quote");
    format!("{}{}", &text[..from], &text[to..])
}

/// Every push of the streams resumed from `left`, each stream's apart, until
/// each has `commits` commits.
async fn resumed(raw: &mut Raw, left: &[Left], window: u32, commits: usize) -> Vec<Vec<String>> {
    let mut ids = Vec::new();
    let mut pushes = Vec::new();
    for l in left {
        let call = Call::StreamResume(StreamResume {
            branch: BranchId::MAIN,
            scope: l.scope.clone(),
            cursor: l.cursor.clone(),
            frontier_fingerprint: l.fingerprint,
            window_bytes: window,
        });
        raw.call("resume", &call).await;
        let (text, before) = answer(raw, "resume").await;
        pushes.extend(before);
        match common::host::result(&text, "resume", Method::StreamResume) {
            Reply::StreamResume(s) => ids.push(s.subscription),
            other => panic!("{other:?}"),
        }
    }
    let ends = vec![("commit.end", commits); ids.len()];
    to_the_end(raw, &ids, &ends, pushes).await
}

/// What a snapshot's stream ends with.
const SNAPSHOT: (&str, usize) = ("snapshot.end", 1);

/// Every push of the streams `ids`, `pushes` among them, each stream's apart,
/// acknowledged as they come. A stream is done when it has as many of the push
/// `ends` names as it says: by content, since a page may take long on a slow
/// machine. No push may follow.
async fn to_the_end(
    raw: &mut Raw,
    ids: &[u32],
    ends: &[(&str, usize)],
    mut pushes: Vec<Pushed>,
) -> Vec<Vec<String>> {
    assert_eq!(ids.len(), ends.len());
    let mut got = vec![Vec::new(); ids.len()];
    let mut owed: Vec<usize> = ends.iter().map(|&(_, count)| count).collect();
    while owed.iter().any(|&n| n > 0) {
        // The long wait is for one push; what follows at once goes with it.
        if pushes.is_empty() {
            pushes.push(push(raw).await);
        }
        pushes.extend(drain(raw).await);
        let mut last = vec![0; ids.len()];
        for push in pushes.drain(..) {
            let i = ids.iter().position(|&id| id == push.subscription).unwrap();
            if push.name == ends[i].0 {
                owed[i] = owed[i].checked_sub(1).expect("an end too many");
            }
            last[i] = push.message;
            got[i].push(without_handle(push.text));
        }
        for (i, message) in last.into_iter().enumerate() {
            if message > 0 {
                raw.call("ack", &ack(ids[i], message, None)).await;
                let (text, before) = answer(raw, "ack").await;
                common::host::result(&text, "ack", Method::StreamAck);
                pushes.extend(before);
            }
        }
        // Each turn takes a push or fails, so this ends the loop.
        assert!(got.iter().map(Vec::len).sum::<usize>() < 4096, "a runaway");
    }
    pushes.extend(drain(raw).await);
    assert!(pushes.is_empty(), "a push too many: {pushes:?}");
    got
}

#[test]
fn ipc_stream_run_differential() {
    run(async {
        for seed in [0x9e37_79b9, 0x1234_5678_9abc] {
            let f = Fixture::initialized();
            let (left, held, read) = {
                let host = f.start();
                let mut scene = Scene::new(&f, host.client().await.0).await;
                let (mut raw, _) = host.connected().await;
                let (doc, text) = leave(&mut raw, scene.scope()).await;
                let (tree, nodes) = leave(&mut raw, Scope::Tree).await;
                let mut held = (HeldText::default(), HeldTree::default());
                text.iter().for_each(|p| held.0.push(&p.push()));
                nodes.iter().for_each(|p| held.1.push(&p.push()));
                let read = history(&mut scene, seed).await;
                ([doc, tree], held, read)
            };
            // The pushes after `left` through a host of this run length.
            let at = async |pushes, window, views: Option<u64>| {
                let host = f.start_with(|config, env| {
                    small_windows(config, env);
                    config.limits.run_pushes = pushes;
                    if let Some(bytes) = views {
                        config.view_budget = bytes;
                    }
                });
                let (mut raw, _) = host.connected().await;
                let mut got = resumed(&mut raw, &left, window, 12).await;
                // And what is there now, as snapshots.
                let (mut raw, _) = host.connected().await;
                let text = raw_open(&mut raw, "text", left[0].scope.clone(), window).await;
                let (tree, before) =
                    raw_open_after(&mut raw, "tree", left[1].scope.clone(), window).await;
                got.extend(to_the_end(&mut raw, &[text, tree], &[SNAPSHOT; 2], before).await);
                got
            };
            // A window cuts the parts of a large commit, so each has its own.
            for window in [SMALL, WINDOW] {
                let one = at(1, window, None).await;
                for stream in &one[..2] {
                    let ends = |p: &&String| p.contains("\"commit.end\"");
                    assert_eq!(stream.iter().filter(ends).count(), 12);
                }
                for snapshot in &one[2..] {
                    assert!(snapshot.iter().any(|p| p.contains("\"snapshot.end\"")));
                }
                assert_eq!(committed_at(&one[0]), read);
                // What was left, taken on by the commits, is what a snapshot
                // of its own shows: the text and the tree, not only their
                // versions.
                let (mut text, mut tree) = (held.0.clone(), held.1.clone());
                parts_of(&one[0], |p| text.push(p));
                parts_of(&one[1], |p| tree.push(p));
                let (mut shown, mut nodes) = (HeldText::default(), HeldTree::default());
                parts_of(&one[2], |p| shown.push(p));
                parts_of(&one[3], |p| nodes.push(p));
                assert_eq!(text, shown, "a window of {window}");
                assert_eq!(tree, nodes, "a window of {window}");
                assert!(tree.nodes.len() > held.1.nodes.len(), "no node was made");
                let default = HostLimits::default().run_pushes;
                for (pushes, views) in [
                    (2, Some(0)),
                    (5, Some(64 << 10)),
                    (default, None),
                    (64, None),
                ] {
                    let got = at(pushes, window, views).await;
                    assert_eq!(one, got, "{pushes} a run, a window of {window}");
                }
            }
        }
    });
}

/// Small windows, and `rows` told at the host's end how many history rows its
/// engine thread walked to find versions.
fn counting(rows: &Arc<AtomicU64>) -> impl FnOnce(&mut Config, &mut Env) {
    let rows = rows.clone();
    move |config, env| {
        small_windows(config, env);
        env.engine_scope = Some(Box::new(move |run| {
            run();
            rows.store(deve_core::test_history_rows(), Ordering::SeqCst);
        }));
    }
}

#[test]
fn ipc_stream_no_history_walk() {
    run(async {
        let f = Fixture::initialized();
        let doc = {
            let host = f.start();
            let mut scene = Scene::new(&f, host.client().await.0).await;
            history(&mut scene, 0x9e37_79b9).await;
            scene.doc
        };
        // A host that only streams: two snapshots of several pages.
        let rows = Arc::new(AtomicU64::new(0));
        {
            let host = f.start_with(counting(&rows));
            let (mut raw, _) = host.connected().await;
            let text = raw_open(&mut raw, "doc", Scope::Doc(doc), SMALL).await;
            let (tree, before) = raw_open_after(&mut raw, "tree", Scope::Tree, SMALL).await;
            let got = to_the_end(&mut raw, &[text, tree], &[SNAPSHOT; 2], before).await;
            let parts = |p: &&String| p.contains("\"snapshot.part\"");
            assert!(got[0].iter().filter(parts).count() > 2, "{}", got[0].len());
            assert!(got[1].iter().any(|p| p.contains("\"snapshot.end\"")));
        }
        assert_eq!(rows.load(Ordering::SeqCst), 0);
        // The counter counts: a read that names its version does walk.
        let host = f.start_with(counting(&rows));
        let (mut peer, _) = host.client().await;
        let (_, version) = read_text(&mut peer, doc, At::Tip).await;
        let heads = version.heads.expect("a narrow version");
        read_text(&mut peer, doc, At::Frontier(heads.into_iter().collect())).await;
        drop(host);
        assert!(rows.load(Ordering::SeqCst) > 0);
    });
}

#[test]
fn ipc_ack_range() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start_with(small_windows);
        let mut scene = Scene::new(&f, host.client().await.0).await;
        scene.prepend(&"a".repeat(40_000)).await;
        let (mut raw, _) = host.connected().await;
        let id = raw_open(&mut raw, "open", scene.scope(), SMALL).await;
        let mut pushes = burst(&mut raw).await;
        let sent = pushes.last().unwrap().message;
        // An unsent message is not consumed: no credit returns.
        raw.call("unsent", &ack(id, sent + 1, None)).await;
        assert_eq!(invalid_ack(&mut raw, "unsent").await, sent);
        assert!(drain(&mut raw).await.is_empty());
        // Every valid ack brings more, to the end of the snapshot.
        let mut rounds = 0;
        while pushes.last().unwrap().name != "snapshot.end" {
            let last = pushes.last().unwrap().message;
            raw.call("ack", &ack(id, last, None)).await;
            let (_, before) = answer(&mut raw, "ack").await;
            assert!(before.is_empty());
            pushes.extend(burst(&mut raw).await);
            rounds += 1;
            assert!(rounds < 64, "a runaway");
        }
        let end = pushes.last().unwrap();
        let message = end.message;
        let Push::SnapshotEnd(snapshot) = end.push() else {
            panic!("{end:?}")
        };
        // A cursor of this stream's scope at a commit it was never sent.
        let early = ack(id, message - 1, Some(snapshot.cursor.clone()));
        raw.call("early", &early).await;
        invalid_ack(&mut raw, "early").await;
        let ahead = moved(&snapshot.cursor, 1);
        raw.call("ahead", &ack(id, message, Some(ahead))).await;
        invalid_ack(&mut raw, "ahead").await;
        raw.call(
            "installed",
            &ack(id, message, Some(snapshot.cursor.clone())),
        )
        .await;
        let (text, _) = answer(&mut raw, "installed").await;
        common::host::result(&text, "installed", Method::StreamAck);
        scene.prepend("then ").await;
        let commit = until_push(&mut raw, "commit.end").await;
        let Push::CommitEnd(done) = commit.last().unwrap().push() else {
            panic!("{commit:?}")
        };
        let (read, version) = scene.read(At::Tip).await;
        let mut held = HeldText::default();
        for pushed in pushes.iter().chain(&commit) {
            held.push(&pushed.push());
        }
        assert_eq!(held, read);
        assert!(read.string().starts_with("then aaaa"));
        assert_eq!(done.version.fingerprint, version.fingerprint);
    });
}

/// The cursor `n` commits on: the offsets are the wire document's.
fn moved(cursor: &Token, n: u64) -> Token {
    let mut body = cursor.0[..cursor.0.len() - 16].to_vec();
    let at = &mut body[131..139];
    let number = u64::from_be_bytes(at.try_into().unwrap()) + n;
    at.copy_from_slice(&number.to_be_bytes());
    common::reads::resealed(body)
}

/// The `sent` of the `InvalidAck` that answers call `id`.
async fn invalid_ack(raw: &mut Raw, id: &str) -> u64 {
    let (text, before) = answer(raw, id).await;
    assert!(before.is_empty(), "{before:?}");
    match deve_model::json::incoming(&text).unwrap() {
        deve_model::json::Incoming::Error(_, Error::InvalidAck(detail)) => detail.sent,
        _ => panic!("expected InvalidAck, got {text}"),
    }
}

#[test]
fn ipc_ack_behind_calls() {
    run(async {
        let f = Fixture::initialized();
        let watch = Watch::default();
        let host = f.start_with(watched(&watch));
        let mut scene = Scene::new(&f, host.client().await.0).await;
        scene.prepend(&"a".repeat(40_000)).await;
        let (mut raw, _) = host.connected().await;
        let id = raw_open(&mut raw, "open", scene.scope(), SMALL).await;
        let pushes = burst(&mut raw).await;
        let last = pushes.last().unwrap().message;
        // The engine stops, so that every call slot stays taken.
        let release = watch.hold(Point::Answer(0));
        let answered = watch.count(Point::Answer(0));
        let calls = host.limits.calls;
        let queued = watch.count(Point::Queued) + 1;
        let held = scene.peer.call(&Call::RepoStatus(Empty {}));
        let (status, after) = both(held, async {
            watch.until(Point::Answer(0), answered + 1).await;
            // The writer can take a job before the other thread has counted it.
            watch.until(Point::Queued, queued).await;
            let mut messages: Vec<String> = (0..calls)
                .map(|i| json_call(&format!("s{i}"), &Call::RepoStatus(Empty {})))
                .collect();
            messages.push(json_call("ack", &ack(id, last, None)));
            let messages: Vec<&str> = messages.iter().map(String::as_str).collect();
            raw.pipeline(&messages).await;
            // Every slot of the subscriber is taken; the ack is behind them.
            watch.until(Point::Queued, queued + calls as usize).await;
            release.send(()).unwrap();
            // The ack is answered once a slot is free, among the others; what
            // its credit lets through comes too.
            let (mut answers, mut pushes) = (0, Vec::new());
            while answers <= calls {
                let (text, before) = any_answer(&mut raw).await;
                assert!(!matches!(
                    deve_model::json::incoming(&text).unwrap(),
                    deve_model::json::Incoming::Error(..)
                ));
                answers += 1;
                pushes.extend(before);
            }
            if pushes.is_empty() {
                pushes.push(push(&mut raw).await);
            }
            pushes.extend(drain(&mut raw).await);
            pushes
        })
        .await;
        assert!(matches!(status.unwrap(), Response::Result(_)));
        assert!(!after.is_empty(), "the credit came back");
    });
}

fn json_call(id: &str, call: &Call<'_>) -> String {
    use deve_model::json::Outgoing;
    Outgoing::Call(id, call).to_json()
}
