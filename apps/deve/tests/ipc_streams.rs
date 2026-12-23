//! Streams through the deployed host: what is delivered, in what order and at
//! what rate.
#![cfg(unix)]

#[allow(dead_code)]
mod common;
use common::{
    Fixture,
    host::{Raw, grant::AUTHOR, run},
    reads::{committed, make, node, splice},
    streams::*,
};
use deve_app::host::{Config, Env, Point};
use deve_ledger::store::DeliveryBudget;
use deve_model::{
    BranchId, IntentId, NodeId, NodeKind,
    request::{Command, CommandBase, CommandV1, EditInput, RequestForm, RequestV1, Splice},
    wire::*,
};
use deve_protocol::{
    client::{Content, Response},
    parts::UploadPlan,
};
use std::sync::Arc;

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
        make(
            &f,
            &mut scene.peer,
            301,
            NodeKind::Doc,
            under,
            "inner",
            &base,
        )
        .await;
        for _ in 0..2 {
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
        // of the first twenty commits, and the push that finds no credit.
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
fn ipc_snapshot_handover() {
    run(async {
        let f = Fixture::initialized();
        let watch = Watch::default();
        let host = f.start_with(watched(&watch));
        let mut scene = Scene::new(&f, host.client().await.0).await;
        scene.prepend("before").await;
        let (mut sub, _) = host.client().await;
        // The engine stops once it has handed over snapshot.begin: the cut is
        // taken and no page has been read.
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
        assert_eq!(held.string(), "before");
        install(&mut sub, &snapshot).await;
        let commit = installable(&mut sub).await;
        held.apply(&commit.content);
        assert_eq!(held.string(), "after before");
        assert_eq!(held.scalars[0].1, op);
        assert_installed(&mut scene, &commit, &held).await;
        install(&mut sub, &commit).await;
        quiet(&mut sub).await;
        // The write that waited went before the next page.
        let log = watch.log()[mark..].to_vec();
        let write = log.iter().position(|p| matches!(p, Point::Answer(_)));
        let page = log.iter().position(|p| matches!(p, Point::Page(_)));
        assert!(write.unwrap() < page.unwrap(), "{log:?}");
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
        let held = scene.peer.call(&Call::RepoStatus(Empty {}));
        let (status, after) = both(held, async {
            watch.until(Point::Answer(0), answered + 1).await;
            let queued = watch.count(Point::Queued);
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
    use deve_model::json::{Encode, Outgoing};
    Outgoing::Call(id, call).to_json()
}
