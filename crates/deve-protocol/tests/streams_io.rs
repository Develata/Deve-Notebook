//! The server driver and the client over a duplex: a made-up host answers each
//! pull with a real push, so the client's staging and credit are under test.
use deve_model::{
    ActorId, BranchId, DocId, NodeId, NodeKind, OpId, RepoId, SignerKey,
    json::{Encode, Outgoing},
    wire::*,
};
use deve_protocol::{
    client::{Client, Content, Event, Failure, Installable, Response, Session},
    limits::HostLimits,
    server::*,
};
use std::{
    borrow::Cow,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context as TaskContext, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    sync::watch,
    time,
};

fn run(test: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap()
        .block_on(test)
}

const REPO: RepoId = RepoId([9; 32]);
const HOST: SignerKey = SignerKey([1; 32]);
const BRANCH: BranchId = BranchId([0; 16]);
const AUTHOR: ActorId = ActorId([4; 32]);
const DOC: DocId = deve_model::NodeId([6; 32]);

fn instance() -> Bytes {
    Bytes(vec![0xff])
}

/// A version of one head, or of 65, whose heads are not listed.
fn version(head: u8, wide: bool) -> Version {
    let id = OpId([head; 32]);
    let mut bytes = 1u32.to_be_bytes().to_vec();
    bytes.extend(id.0);
    Version {
        count: if wide { 65 } else { 1 },
        fingerprint: deve_model::request::record_checksum(&bytes),
        frontier_ref: [head; 16],
        heads: (!wide).then(|| vec![id]),
    }
}

fn insert(subscription: u32, message: u64, part: u32, text: &str) -> Push<'static> {
    Push::StreamPart(StreamPart {
        subscription,
        message,
        part,
        content: ChangeContent::Text(vec![TextChange::Insert(InsertChange {
            pos: 0,
            op: OpId([5; 32]),
            offset: 0,
            len: text.chars().count() as u32,
            author: AUTHOR,
            text: Cow::Owned(text.to_string()),
        })]),
    })
}

fn snapshot_text(subscription: u32, message: u64, text: &str) -> Push<'static> {
    Push::SnapshotPart(SnapshotPart {
        subscription,
        message,
        part: 0,
        content: SnapshotContent::Text(TextSlice {
            text: Cow::Owned(text.to_string()),
            runs: vec![Run {
                op: OpId([5; 32]),
                offset: 0,
                len: text.chars().count() as u32,
                author: AUTHOR,
            }],
        }),
    })
}

/// The host: a snapshot at commit 1, then one insert per commit, in `parts`
/// parts, up to what the watch says.
struct Made {
    tx: Sender,
    tip: watch::Receiver<u64>,
    parts: u32,
    /// The versions of commits over this number list no heads.
    wide_after: u64,
    /// What each part of a commit inserts.
    text: String,
    /// The snapshot's part is one byte more than the window leaves beside
    /// `snapshot.begin`.
    crowded: bool,
    /// The bytes of the `snapshot.begin` sent.
    begin: usize,
}

impl Made {
    fn answer(&self, completion: Completion) {
        self.tx.send(completion).unwrap();
    }
    fn page(&mut self, pull: Pull) -> Page {
        let (subscription, message) = (pull.subscription, pull.message);
        let installs = |at: Position| Some(at.number);
        let encoded = |push: &Push<'_>| Outgoing::Push(push).to_json();
        let made = |push: Push<'_>, next, installs| Page::Push {
            text: encoded(&push),
            next,
            installs,
        };
        match pull.cursor {
            Cursor::Open => {
                let push = Push::SnapshotBegin(SnapshotBegin {
                    subscription,
                    message,
                    version: version(1, false),
                });
                let at = Position {
                    generation: [0; 16],
                    number: 1,
                    prefix: [0; 32],
                };
                let staged = push.staged_bytes();
                self.begin = encoded(&push).len();
                let next = Cursor::Snapshot {
                    at,
                    next: SnapshotNext::Start,
                    part: 0,
                    staged,
                };
                made(push, next, None)
            }
            Cursor::Snapshot {
                at,
                next: SnapshotNext::Start,
                staged,
                ..
            } => {
                let mut push = snapshot_text(subscription, message, "ab");
                if self.crowded {
                    let short = encoded(&snapshot_text(subscription, message, "a")).len();
                    // One byte a scalar, and the run's `len` grows by a digit
                    // a power of ten.
                    let want = WINDOW as usize - self.begin + 1;
                    let mut scalars = want - short;
                    loop {
                        push = snapshot_text(subscription, message, &"a".repeat(scalars));
                        let long = encoded(&push).len();
                        if long <= want {
                            break;
                        }
                        scalars -= long - want;
                    }
                    assert_eq!(encoded(&push).len(), want);
                }
                let next = Cursor::Snapshot {
                    at,
                    next: SnapshotNext::End,
                    part: 1,
                    staged: staged + push.staged_bytes(),
                };
                made(push, next, None)
            }
            Cursor::Snapshot {
                at, part, staged, ..
            } => {
                let push = Push::SnapshotEnd(SnapshotEnd {
                    subscription,
                    message,
                    parts: part,
                    bytes: staged,
                    cursor: Bytes(vec![at.number as u8]),
                    fingerprint: version(1, false).fingerprint,
                });
                made(push, live(at), installs(at))
            }
            Cursor::Live { at, .. } if at.number >= *self.tip.borrow() => Page::Tip(at.number),
            Cursor::Live {
                at, part, staged, ..
            } => {
                let push = insert(subscription, message, part, &self.text);
                let after = Position {
                    number: at.number + 1,
                    ..at
                };
                let staged = staged + push.staged_bytes();
                let next = if part + 1 < self.parts {
                    Cursor::Live {
                        at,
                        change: u64::from(part) + 1,
                        scalars: 0,
                        part: part + 1,
                        staged,
                    }
                } else {
                    Cursor::CommitEnd {
                        next: after,
                        parts: part + 1,
                        staged,
                    }
                };
                made(push, next, None)
            }
            Cursor::CommitEnd { next, parts, .. } => {
                let push = Push::CommitEnd(CommitEnd {
                    subscription,
                    message,
                    parts,
                    cursor: Bytes(vec![next.number as u8]),
                    version: version(next.number as u8, next.number > self.wide_after),
                });
                made(push, live(next), installs(next))
            }
        }
    }
}

fn live(at: Position) -> Cursor {
    Cursor::Live {
        at,
        change: 0,
        scalars: 0,
        part: 0,
        staged: 0,
    }
}

impl Host for Made {
    fn verify(&mut self, _: SignerKey, _: &[u8; 99], _: &Signature) -> bool {
        false
    }
    fn open(&mut self, t: Ticket) {
        self.answer(Completion::Opened(t, Some(AUTHOR)));
    }
    fn bind(&mut self, _: Ticket, _: SignerKey) {
        unreachable!("no session is switched")
    }
    fn call(&mut self, _: Ticket, _: &str, _: Call<'_>) {
        unreachable!("only the session's own calls are made")
    }
    fn pull(&mut self, pull: Pull) {
        let subscription = pull.subscription;
        let page = self.page(pull);
        self.answer(Completion::Pages(subscription, vec![page]));
    }
    fn applied(&mut self, cursor: &Token, _: BranchId, _: StreamScope) -> Option<u64> {
        cursor.0.first().copied().map(u64::from)
    }
    fn finish(&mut self, _: Ticket, _: deve_protocol::parts::Payload) {
        unreachable!("nothing is uploaded")
    }
    fn reply_free(&mut self) {}
    fn closed(&mut self) {}
}

async fn connected(
    parts: u32,
    wide_after: u64,
) -> (Client<tokio::io::DuplexStream>, watch::Sender<u64>) {
    connected_with(parts, wide_after, "c".into()).await
}

async fn connected_with(
    parts: u32,
    wide_after: u64,
    text: String,
) -> (Client<tokio::io::DuplexStream>, watch::Sender<u64>) {
    connected_to(parts, wide_after, text, false).await
}

async fn connected_to(
    parts: u32,
    wide_after: u64,
    text: String,
    crowded: bool,
) -> (Client<tokio::io::DuplexStream>, watch::Sender<u64>) {
    connected_over(parts, wide_after, text, crowded, |io| io).await
}

/// `wrap` sets the client's end of the transport.
async fn connected_over<S: AsyncRead + AsyncWrite + Unpin>(
    parts: u32,
    wide_after: u64,
    text: String,
    crowded: bool,
    wrap: impl FnOnce(tokio::io::DuplexStream) -> S,
) -> (Client<S>, watch::Sender<u64>) {
    let limits = HostLimits::default();
    let (near, far) = tokio::io::duplex(64 * 1024);
    let admission = Admission::new(limits.clone()).unwrap();
    let (tx, rx) = channel();
    let (tip, seen) = watch::channel(1);
    let host = Made {
        tx,
        tip: seen.clone(),
        parts,
        wide_after,
        text,
        crowded,
        begin: 0,
    };
    let context = Context {
        repo: REPO,
        instance: instance(),
        host_key: HOST,
        root_key: SignerKey([2; 32]),
        challenge: Bytes32([7; 32]),
    };
    let reservation = admission.reserve().unwrap();
    tokio::spawn(serve(far, reservation, context, host, rx.with_tip(seen)));
    let mut client = Client::connect(wrap(near), &limits, REPO, instance())
        .await
        .unwrap();
    assert!(matches!(
        client.call(&hello()).await.unwrap(),
        Response::Result(Reply::Hello(_))
    ));
    (client, tip)
}

fn open() -> Call<'static> {
    Call::StreamOpen(StreamOpen {
        branch: BRANCH,
        scope: Scope::Doc(DOC),
        window_bytes: WINDOW,
    })
}

const WINDOW: u32 = 2 << 20;

async fn event(client: &mut Client<tokio::io::DuplexStream>) -> Event {
    time::timeout(Duration::from_secs(5), client.next_event())
        .await
        .expect("an event")
        .unwrap()
}

async fn installable(client: &mut Client<tokio::io::DuplexStream>) -> Installable {
    match event(client).await {
        Event::Installable(i) => i,
        other => panic!("{other:?}"),
    }
}

async fn install(client: &mut Client<tokio::io::DuplexStream>, done: &Installable) {
    let reply = client.installed(done).await.unwrap();
    assert!(
        matches!(reply, Response::Result(Reply::StreamAck(_))),
        "{reply:?}"
    );
}

async fn quiet(client: &mut Client<tokio::io::DuplexStream>) {
    let waited = client.event_or(time::sleep(Duration::from_secs(5))).await;
    assert!(matches!(waited, Ok(None)), "{waited:?}");
}

/// The begin's credit comes back once it is staged, as a part's does: a part
/// too long to lie beside it follows.
#[test]
fn a_first_part_longer_than_the_begin_leaves_follows_the_begin_ack() {
    run(async {
        let (mut client, _tip) = connected_to(1, u64::MAX, "c".into(), true).await;
        client.call(&open()).await.unwrap();
        let snapshot = installable(&mut client).await;
        assert_eq!(snapshot.message, 3);
    });
}

#[test]
fn a_snapshot_and_each_commit_come_whole_and_in_order() {
    run(async {
        let (mut client, tip) = connected(3, u64::MAX).await;
        client.call(&open()).await.unwrap();
        let snapshot = installable(&mut client).await;
        assert_eq!((snapshot.subscription, snapshot.message), (1, 3));
        assert_eq!(snapshot.version, version(1, false));
        let Content::Snapshot(parts) = &snapshot.content else {
            panic!("{snapshot:?}")
        };
        assert!(matches!(&parts[..], [SnapshotContent::Text(t)] if t.text == "ab"));
        install(&mut client, &snapshot).await;
        quiet(&mut client).await;
        tip.send(3).unwrap();
        for (number, message) in [(2u8, 7), (3, 11)] {
            let commit = installable(&mut client).await;
            assert_eq!((commit.message, commit.cursor.0[0]), (message, number));
            let Content::Commit(parts) = &commit.content else {
                panic!("{commit:?}")
            };
            assert_eq!(parts.len(), 3);
            install(&mut client, &commit).await;
        }
        // Nothing comes after the close.
        let close = Call::StreamClose(StreamClose { subscription: 1 });
        client.call(&close).await.unwrap();
        tip.send(4).unwrap();
        quiet(&mut client).await;
        client.call(&open()).await.unwrap();
        assert_eq!(installable(&mut client).await.subscription, 2);
    });
}

#[test]
fn a_version_without_heads_holds_credit_until_it_is_installed() {
    run(async {
        // Commits of one part each, two of which fill the window. Versions of
        // commit 3 and later list no heads.
        let (mut client, tip) = connected_with(1, 2, "x".repeat(900 << 10)).await;
        client.call(&open()).await.unwrap();
        let snapshot = installable(&mut client).await;
        install(&mut client, &snapshot).await;
        tip.send(10).unwrap();
        let two = installable(&mut client).await;
        assert_eq!(two.cursor.0[0], 2);
        let three = installable(&mut client).await;
        assert_eq!(three.cursor.0[0], 3);
        // Nothing past a version without heads is offered.
        still(&mut client).await;
        // An ack built by hand may name an older cursor than what it consumes:
        // it lifts no hold.
        let by_hand = Call::StreamAck(StreamAck {
            subscription: 1,
            consumed_message: three.message,
            applied_cursor: Some(two.cursor.clone()),
        });
        let reply = client.call(&by_hand).await.unwrap();
        assert!(matches!(reply, Response::Result(Reply::StreamAck(_))));
        still(&mut client).await;
        // Installing an end before the held one lifts nothing either.
        install(&mut client, &two).await;
        still(&mut client).await;
        // Each install brings the next commit, which holds in its turn.
        let mut held = three;
        for number in 4u8..=7 {
            install(&mut client, &held).await;
            held = installable(&mut client).await;
            assert_eq!(held.cursor.0[0], number);
            let Content::Commit(parts) = &held.content else {
                panic!("{held:?}")
            };
            assert_eq!(parts.len(), 1);
            still(&mut client).await;
        }
    });
}

/// The next installable end, waited for in waits that are over at once.
async fn given_up(client: &mut Client<tokio::io::DuplexStream>) -> Installable {
    for _ in 0..10_000 {
        let waited = client.event_or(tokio::task::yield_now()).await;
        match waited.expect("the connection stays usable") {
            Some(Event::Installable(i)) => return i,
            Some(other) => panic!("{other:?}"),
            None => {}
        }
    }
    panic!("no end in 10,000 waits");
}

#[test]
fn a_wait_that_is_given_up_loses_nothing() {
    run(async {
        // Commits of 900 KiB in a window of 2 MiB: the server goes on only as
        // the client's acknowledgements arrive, so waits are given up while
        // one is owed.
        let (mut client, tip) = connected_with(3, u64::MAX, "x".repeat(300 << 10)).await;
        client.call(&open()).await.unwrap();
        let snapshot = given_up(&mut client).await;
        install(&mut client, &snapshot).await;
        tip.send(5).unwrap();
        for number in 2u8..=5 {
            let commit = given_up(&mut client).await;
            assert_eq!(commit.cursor.0[0], number);
            install(&mut client, &commit).await;
        }
        // Nothing is left: the wait ends with `stop`, and calls still go out.
        let stop = time::sleep(Duration::from_secs(5));
        assert!(client.event_or(stop).await.unwrap().is_none());
        let close = Call::StreamClose(StreamClose { subscription: 1 });
        let reply = client.call(&close).await.unwrap();
        assert!(matches!(reply, Response::Result(Reply::StreamClose(_))));
    });
}

/// Nothing more for a while.
async fn still(client: &mut Client<tokio::io::DuplexStream>) {
    let waited = client.event_or(time::sleep(Duration::from_secs(1))).await;
    assert!(matches!(waited, Ok(None)), "another event");
}

#[test]
fn a_part_is_never_empty_and_is_of_its_streams_kind() {
    let node = SnapshotContent::Tree(vec![Node {
        id: NodeId([1; 32]),
        parent: NodeId::ROOT,
        name: "n".into(),
        kind: NodeKind::Dir,
    }]);
    let empty = SnapshotContent::Text(TextSlice {
        text: "".into(),
        runs: Vec::new(),
    });
    // The stream is of a document.
    for content in [node, empty] {
        let mut s = subscribed();
        let begin = Push::SnapshotBegin(SnapshotBegin {
            subscription: 1,
            message: 1,
            version: version(1, false),
        });
        feed(&mut s, &begin).unwrap();
        let part = Push::SnapshotPart(SnapshotPart {
            subscription: 1,
            message: 2,
            part: 0,
            content,
        });
        assert!(feed(&mut s, &part).is_err() && s.closed());
    }
    // The same of a commit's part.
    let tree = ChangeContent::Tree(vec![TreeChange {
        id: NodeId([1; 32]),
        kind: NodeKind::Dir,
        before: None,
        after: Some(Placement {
            parent: NodeId::ROOT,
            name: "n".into(),
        }),
    }]);
    for content in [tree, ChangeContent::Text(Vec::new())] {
        let mut s = subscribed();
        let begin = Push::SnapshotBegin(SnapshotBegin {
            subscription: 1,
            message: 1,
            version: version(1, false),
        });
        feed(&mut s, &begin).unwrap();
        let end = Push::SnapshotEnd(SnapshotEnd {
            subscription: 1,
            message: 2,
            parts: 0,
            bytes: begin.staged_bytes(),
            cursor: Bytes(vec![1]),
            fingerprint: version(1, false).fingerprint,
        });
        feed(&mut s, &end).unwrap();
        let part = Push::StreamPart(StreamPart {
            subscription: 1,
            message: 3,
            part: 0,
            content,
        });
        assert!(feed(&mut s, &part).is_err() && s.closed());
    }
}

#[test]
fn installing_in_order_is_accepted_when_heads_are_not_listed() {
    run(async {
        // Versions of commit 3 and later list no heads.
        let (mut client, tip) = connected(1, 2).await;
        client.call(&open()).await.unwrap();
        let snapshot = installable(&mut client).await;
        // Not installed yet, and the next commits still arrive.
        tip.send(4).unwrap();
        let second = installable(&mut client).await;
        let third = installable(&mut client).await;
        assert_eq!(third.version, version(3, true));
        // Installing in order is accepted: each cursor is still installable.
        for done in [&snapshot, &second, &third] {
            install(&mut client, done).await;
        }
        let fourth = installable(&mut client).await;
        install(&mut client, &fourth).await;
    });
}

/// A client session that has opened subscription 1.
/// The message a `stream.ack` names, which the wire writes as text or a number.
fn consumed(call: &serde_json::Value) -> u64 {
    let value = &call["params"]["consumed_message"];
    let text = value.as_str().and_then(|text| text.parse().ok());
    value.as_u64().or(text).expect("a message number")
}

/// What a host that pushes on its own says before each of its answers, in the
/// order of the calls.
async fn scripted(far: tokio::io::DuplexStream, mut answers: impl FnMut(&str) -> Vec<String>) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{
        Message,
        handshake::server::{Request, Response as HttpResponse},
    };
    let mut ws = tokio_tungstenite::accept_hdr_async(far, |_: &Request, mut r: HttpResponse| {
        r.headers_mut()
            .insert("Sec-WebSocket-Protocol", "deve.v1".parse().unwrap());
        Ok(r)
    })
    .await
    .unwrap();
    while let Some(Ok(Message::Text(call))) = ws.next().await {
        for said in answers(&call) {
            ws.send(Message::text(said)).await.unwrap();
        }
    }
}

/// The host's side of three resumed streams: one whose commits come one after
/// another, and two others. `owing` names those of the two that get a part of a
/// commit before the first of the first's.
fn three_streams(
    owing: &'static [u32],
    said: Arc<Mutex<Vec<(u64, u32)>>>,
) -> impl FnMut(&str) -> Vec<String> {
    let mut resumed = 0;
    let mut ends = 0;
    move |call: &str| {
        let value: serde_json::Value = serde_json::from_str(call).unwrap();
        let id = value["id"].as_str().unwrap().to_string();
        let result = |reply: &Reply<'_>| Outgoing::Result(&id, reply).to_json();
        let mut commit = || {
            ends += 1;
            Outgoing::Push(&end(ends, 0)).to_json()
        };
        match value["method"].as_str().unwrap() {
            "hello" => vec![result(&greeting())],
            "stream.resume" => {
                resumed += 1;
                vec![result(&Reply::StreamResume(Subscription {
                    subscription: resumed,
                    window_bytes: WINDOW,
                }))]
            }
            "repo.status" => {
                let mut pushes: Vec<String> = owing
                    .iter()
                    .map(|&subscription| {
                        Outgoing::Push(&insert(subscription, 1, 0, "ab")).to_json()
                    })
                    .collect();
                pushes.push(commit());
                pushes.push(result(&Reply::RepoStatus(RepoStatusResult {
                    repo: REPO,
                    instance: instance(),
                    state: RepoState::Initialized,
                    readable_versions: vec![1],
                })));
                pushes
            }
            "stream.ack" => {
                let subscription = value["params"]["subscription"].as_u64().unwrap() as u32;
                let message = consumed(&value);
                said.lock().unwrap().push((message, subscription));
                let answer = result(&Reply::StreamAck(Empty {}));
                // The next commit is there before the answer to an install.
                if subscription == 1 {
                    vec![commit(), answer]
                } else {
                    vec![answer]
                }
            }
            other => panic!("{other}"),
        }
    }
}

/// A stream whose events never stop does not keep another's credit back: what
/// is owed goes out before an event is offered, one acknowledgement for each
/// subscription.
#[test]
fn an_owed_ack_goes_out_before_the_next_event() {
    run(async {
        for owing in [&[2][..], &[2, 3]] {
            let said = Arc::new(Mutex::new(Vec::new()));
            let (near, far) = tokio::io::duplex(64 * 1024);
            let server = tokio::spawn(scripted(far, three_streams(owing, said.clone())));
            let limits = HostLimits::default();
            let mut client = Client::connect(near, &limits, REPO, instance())
                .await
                .unwrap();
            client.call(&hello()).await.unwrap();
            let resume = Call::StreamResume(StreamResume {
                branch: BRANCH,
                scope: Scope::Doc(DOC),
                cursor: Bytes(vec![1]),
                frontier_fingerprint: version(1, false).fingerprint,
                window_bytes: WINDOW,
            });
            for _ in 0..3 {
                client.call(&resume).await.unwrap();
            }
            let status = Call::RepoStatus(Empty {});
            client.call(&status).await.unwrap();
            for round in 0..3 {
                let done = installable(&mut client).await;
                assert_eq!(done.subscription, 1);
                // Both parts were acknowledged before the first event was
                // given, and nothing is owed after that.
                let parts: Vec<(u64, u32)> = said
                    .lock()
                    .unwrap()
                    .iter()
                    .copied()
                    .filter(|&(_, subscription)| subscription != 1)
                    .collect();
                let expected: Vec<(u64, u32)> = owing.iter().map(|&s| (1, s)).collect();
                assert_eq!(parts, expected, "round {round}");
                install(&mut client, &done).await;
            }
            server.abort();
        }
    });
}

/// Nor does a subscription whose parts keep coming keep the others' credit
/// back: each has one acknowledgement in turn.
#[test]
fn an_owed_ack_goes_to_each_subscription_in_turn() {
    run(async {
        let said = Arc::new(Mutex::new(Vec::new()));
        let seen = said.clone();
        let (near, far) = tokio::io::duplex(64 * 1024);
        let (mut resumed, mut parts) = (0, 1);
        let answers = move |call: &str| {
            let value: serde_json::Value = serde_json::from_str(call).unwrap();
            let id = value["id"].as_str().unwrap().to_string();
            let result = |reply: &Reply<'_>| Outgoing::Result(&id, reply).to_json();
            match value["method"].as_str().unwrap() {
                "hello" => vec![result(&greeting())],
                "stream.resume" => {
                    resumed += 1;
                    vec![result(&Reply::StreamResume(Subscription {
                        subscription: resumed,
                        window_bytes: WINDOW,
                    }))]
                }
                "repo.status" => {
                    let status = RepoStatusResult {
                        repo: REPO,
                        instance: instance(),
                        state: RepoState::Initialized,
                        readable_versions: vec![1],
                    };
                    vec![
                        Outgoing::Push(&insert(1, 1, 0, "ab")).to_json(),
                        Outgoing::Push(&insert(2, 1, 0, "ab")).to_json(),
                        Outgoing::Push(&Push::CommitEnd(CommitEnd {
                            subscription: 3,
                            message: 1,
                            parts: 0,
                            cursor: Bytes(vec![1]),
                            version: version(1, false),
                        }))
                        .to_json(),
                        result(&Reply::RepoStatus(status)),
                    ]
                }
                "stream.ack" => {
                    let subscription = value["params"]["subscription"].as_u64().unwrap() as u32;
                    let message = consumed(&value);
                    seen.lock().unwrap().push((message, subscription));
                    let answer = result(&Reply::StreamAck(Empty {}));
                    // The first's next part is there before the answer, so it
                    // is owed again at once: forty times, then no more.
                    if subscription == 1 && parts < 40 {
                        parts += 1;
                        let next = insert(1, parts, parts as u32 - 1, "ab");
                        vec![Outgoing::Push(&next).to_json(), answer]
                    } else {
                        vec![answer]
                    }
                }
                other => panic!("{other}"),
            }
        };
        let server = tokio::spawn(scripted(far, answers));
        let limits = HostLimits::default();
        let mut client = Client::connect(near, &limits, REPO, instance())
            .await
            .unwrap();
        client.call(&hello()).await.unwrap();
        let resume = Call::StreamResume(StreamResume {
            branch: BRANCH,
            scope: Scope::Doc(DOC),
            cursor: Bytes(vec![1]),
            frontier_fingerprint: version(1, false).fingerprint,
            window_bytes: WINDOW,
        });
        for _ in 0..3 {
            client.call(&resume).await.unwrap();
        }
        client.call(&Call::RepoStatus(Empty {})).await.unwrap();
        assert_eq!(installable(&mut client).await.subscription, 3);
        assert_eq!(*said.lock().unwrap(), [(1, 1), (1, 2)]);
        server.abort();
    });
}

/// Credit past an event that was not taken is not owed yet: the event is given,
/// and the part after it is acknowledged when it has been.
#[test]
fn an_owed_ack_does_not_pass_an_event_that_was_not_taken() {
    run(async {
        let said = Arc::new(Mutex::new(Vec::new()));
        let seen = said.clone();
        let (near, far) = tokio::io::duplex(64 * 1024);
        let answers = move |call: &str| {
            let value: serde_json::Value = serde_json::from_str(call).unwrap();
            let id = value["id"].as_str().unwrap().to_string();
            let result = |reply: &Reply<'_>| Outgoing::Result(&id, reply).to_json();
            let granted = Subscription {
                subscription: 1,
                window_bytes: WINDOW,
            };
            match value["method"].as_str().unwrap() {
                "hello" => vec![result(&greeting())],
                "stream.resume" => vec![result(&Reply::StreamResume(granted))],
                "repo.status" => {
                    let status = RepoStatusResult {
                        repo: REPO,
                        instance: instance(),
                        state: RepoState::Initialized,
                        readable_versions: vec![1],
                    };
                    vec![
                        Outgoing::Push(&end(1, 0)).to_json(),
                        Outgoing::Push(&insert(1, 2, 0, "ab")).to_json(),
                        result(&Reply::RepoStatus(status)),
                    ]
                }
                "stream.ack" => {
                    let message = consumed(&value);
                    seen.lock().unwrap().push(message);
                    vec![result(&Reply::StreamAck(Empty {}))]
                }
                other => panic!("{other}"),
            }
        };
        let server = tokio::spawn(scripted(far, answers));
        let limits = HostLimits::default();
        let mut client = Client::connect(near, &limits, REPO, instance())
            .await
            .unwrap();
        client.call(&hello()).await.unwrap();
        let resume = Call::StreamResume(StreamResume {
            branch: BRANCH,
            scope: Scope::Doc(DOC),
            cursor: Bytes(vec![1]),
            frontier_fingerprint: version(1, false).fingerprint,
            window_bytes: WINDOW,
        });
        client.call(&resume).await.unwrap();
        client.call(&Call::RepoStatus(Empty {})).await.unwrap();
        let done = installable(&mut client).await;
        assert_eq!(done.message, 1);
        assert!(said.lock().unwrap().is_empty());
        quiet(&mut client).await;
        assert_eq!(*said.lock().unwrap(), [2]);
        server.abort();
    });
}

fn hello() -> Call<'static> {
    Call::Hello(Hello {
        version: 1,
        client: ClientInfo {
            name: "t".into(),
            version: "1".into(),
        },
        required_capabilities: Default::default(),
        repo: REPO,
        instance: instance(),
        descriptor: None,
    })
}

fn greeting() -> Reply<'static> {
    Reply::Hello(HelloResult {
        repo: REPO,
        instance: instance(),
        host_key: HOST,
        author: None,
        challenge: Bytes32([7; 32]),
        version: 1,
        capabilities: Default::default(),
        limits: HostLimits::default().wire,
    })
}

fn subscribed() -> Session {
    let mut s = Session::new(REPO, instance());
    s.start(&hello()).unwrap();
    s.receive(&Outgoing::Result("1", &greeting()).to_json())
        .unwrap();
    s.start(&open()).unwrap();
    let granted = Reply::StreamOpen(Subscription {
        subscription: 1,
        window_bytes: 2 << 20,
    });
    s.receive(&Outgoing::Result("2", &granted).to_json())
        .unwrap();
    s
}

fn feed(s: &mut Session, push: &Push<'_>) -> Result<(), Failure> {
    s.receive(&Outgoing::Push(push).to_json())
        .map(|reply| assert!(reply.is_none()))
}

#[test]
fn a_push_that_disagrees_with_what_was_staged_closes_the_session() {
    let begin = || {
        Push::SnapshotBegin(SnapshotBegin {
            subscription: 1,
            message: 1,
            version: version(1, false),
        })
    };
    let part = || snapshot_text(1, 2, "ab");
    let bytes = begin().staged_bytes() + part().staged_bytes();
    let end = |parts, bytes, fingerprint| {
        Push::SnapshotEnd(SnapshotEnd {
            subscription: 1,
            message: 3,
            parts,
            bytes,
            cursor: Bytes(vec![1]),
            fingerprint,
        })
    };
    let good = version(1, false).fingerprint;

    let mut s = subscribed();
    for push in [begin(), part(), end(1, bytes, good)] {
        feed(&mut s, &push).unwrap();
    }
    assert!(matches!(s.event(), Some(Event::Installable(_))));

    for (parts, staged, fingerprint) in
        [(2, bytes, good), (1, bytes + 1, good), (1, bytes, [0; 32])]
    {
        let mut s = subscribed();
        feed(&mut s, &begin()).unwrap();
        feed(&mut s, &part()).unwrap();
        assert!(feed(&mut s, &end(parts, staged, fingerprint)).is_err());
        assert!(s.closed());
        assert!(s.event().is_none());
    }

    let other = |push: Push<'static>| {
        let mut s = subscribed();
        feed(&mut s, &begin()).unwrap();
        assert!(feed(&mut s, &push).is_err(), "{push:?}");
        assert!(s.closed());
    };
    other(snapshot_text(1, 3, "ab")); // a message skipped
    other(snapshot_text(2, 2, "ab")); // no such subscription
    other(insert(1, 2, 0, "c")); // a commit inside a snapshot
    let Push::SnapshotPart(mut later) = part() else {
        unreachable!()
    };
    later.part = 1;
    other(Push::SnapshotPart(later));
    let Push::SnapshotPart(mut short) = part() else {
        unreachable!()
    };
    let SnapshotContent::Text(text) = &mut short.content else {
        unreachable!()
    };
    text.runs[0].len = 1;
    other(Push::SnapshotPart(short));
}

#[test]
fn a_staged_size_over_the_limit_closes_the_session() {
    let mut s = subscribed();
    let begin = Push::SnapshotBegin(SnapshotBegin {
        subscription: 1,
        message: 1,
        version: version(1, false),
    });
    feed(&mut s, &begin).unwrap();
    // Parts of a quarter of the limit each: the staging is cut off, not grown.
    let quarter = "x".repeat(HostLimits::default().wire.snapshot_bytes as usize / 64);
    let mut refused = false;
    for message in 2..100 {
        let Push::SnapshotPart(mut part) = snapshot_text(1, message, &quarter) else {
            unreachable!()
        };
        part.part = (message - 2) as u32;
        if feed(&mut s, &Push::SnapshotPart(part)).is_err() {
            refused = true;
            break;
        }
    }
    assert!(refused && s.closed());
}

#[test]
fn a_reset_drops_what_was_staged() {
    let mut s = subscribed();
    let begin = Push::SnapshotBegin(SnapshotBegin {
        subscription: 1,
        message: 1,
        version: version(1, false),
    });
    feed(&mut s, &begin).unwrap();
    let reset = Push::StreamReset(StreamReset {
        subscription: 1,
        message: 2,
        code: ErrorCode::SnapshotTooLarge,
        detail: SnapshotLimit { limit: Some(77) },
    });
    feed(&mut s, &reset).unwrap();
    assert_eq!(
        s.event(),
        Some(Event::Reset {
            subscription: 1,
            code: ErrorCode::SnapshotTooLarge,
            limit: Some(77),
        })
    );
    assert!(feed(&mut s, &snapshot_text(1, 3, "ab")).is_err());
}

/// The client's end of a transport that can stop giving bytes, and counts
/// those it took.
#[derive(Clone, Default)]
struct Flow {
    left: Arc<Mutex<Option<usize>>>,
    sent: Arc<AtomicUsize>,
}

struct Stalls {
    io: tokio::io::DuplexStream,
    flow: Flow,
}

impl AsyncRead for Stalls {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let Some(left) = *self.flow.left.lock().unwrap() else {
            return Pin::new(&mut self.io).poll_read(cx, buf);
        };
        if left == 0 {
            return Poll::Pending;
        }
        let mut few = vec![0; left.min(buf.remaining())];
        let mut read = ReadBuf::new(&mut few);
        std::task::ready!(Pin::new(&mut self.io).poll_read(cx, &mut read))?;
        let got = read.filled().len();
        buf.put_slice(read.filled());
        *self.flow.left.lock().unwrap() = Some(left - got);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Stalls {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let taken = std::task::ready!(Pin::new(&mut self.io).poll_write(cx, data))?;
        self.flow.sent.fetch_add(taken, Ordering::Relaxed);
        Poll::Ready(Ok(taken))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

/// A wait for a push that runs into its read deadline, or that is dropped
/// with a message half read, takes the connection with it: nothing more is
/// sent on it (`2-p6-wire.md`, "Deadlines").
#[test]
fn a_wait_that_fails_or_is_dropped_takes_the_connection() {
    run(async {
        for dropped in [false, true] {
            let flow = Flow::default();
            let held = flow.clone();
            let (mut client, tip) = connected_over(1, u64::MAX, "c".into(), false, |io| Stalls {
                io,
                flow: held,
            })
            .await;
            client.call(&open()).await.unwrap();
            let Event::Installable(snapshot) = client.next_event().await.unwrap() else {
                panic!("a snapshot first")
            };
            assert!(client.installed(&snapshot).await.is_ok());
            // Nothing is owed any more.
            let wait = time::sleep(Duration::from_secs(1));
            assert!(client.event_or(wait).await.unwrap().is_none());
            *flow.left.lock().unwrap() = Some(5);
            tip.send(2).unwrap();
            if dropped {
                let waited = time::timeout(Duration::from_secs(1), client.next_event()).await;
                assert!(waited.is_err(), "{waited:?}");
            } else {
                let waited = client.next_event().await;
                assert!(waited.is_err(), "{waited:?}");
            }
            assert_eq!(*flow.left.lock().unwrap(), Some(0));
            let sent = flow.sent.load(Ordering::Relaxed);
            let close = Call::StreamClose(StreamClose { subscription: 1 });
            let after = client.call(&close).await;
            assert!(matches!(after, Err(Failure::State)), "{dropped}: {after:?}");
            assert_eq!(flow.sent.load(Ordering::Relaxed), sent);
        }
    });
}

/// A wait that is dropped while an acknowledgement is on its way takes the
/// connection, and nothing that was staged by then is offered.
#[test]
fn a_dropped_wait_offers_nothing_that_was_staged() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{
        Message,
        handshake::server::{Request, Response as HttpResponse},
    };
    run(async {
        let (near, far) = tokio::io::duplex(64 * 1024);
        // A host that never answers the acknowledgement of `snapshot.begin`,
        // and sends the whole of an empty snapshot before it would.
        let server = tokio::spawn(async move {
            let mut ws =
                tokio_tungstenite::accept_hdr_async(far, |_: &Request, mut r: HttpResponse| {
                    r.headers_mut()
                        .insert("Sec-WebSocket-Protocol", "deve.v1".parse().unwrap());
                    Ok(r)
                })
                .await
                .unwrap();
            let granted = Reply::StreamOpen(Subscription {
                subscription: 1,
                window_bytes: WINDOW,
            });
            let begin = Push::SnapshotBegin(SnapshotBegin {
                subscription: 1,
                message: 1,
                version: version(1, false),
            });
            let end = Push::SnapshotEnd(SnapshotEnd {
                subscription: 1,
                message: 2,
                parts: 0,
                bytes: begin.staged_bytes(),
                cursor: Bytes(vec![1]),
                fingerprint: version(1, false).fingerprint,
            });
            for said in [
                vec![Outgoing::Result("1", &greeting()).to_json()],
                vec![
                    Outgoing::Result("2", &granted).to_json(),
                    Outgoing::Push(&begin).to_json(),
                ],
                vec![Outgoing::Push(&end).to_json()],
            ] {
                assert!(ws.next().await.unwrap().unwrap().is_text());
                for text in said {
                    ws.send(Message::text(text)).await.unwrap();
                }
            }
            ws.next().await;
        });
        let limits = HostLimits::default();
        let mut client = Client::connect(near, &limits, REPO, instance())
            .await
            .unwrap();
        client.call(&hello()).await.unwrap();
        client.call(&open()).await.unwrap();
        let waited = time::timeout(Duration::from_secs(1), client.next_event()).await;
        assert!(waited.is_err(), "{waited:?}");
        let after = client.next_event().await;
        assert!(matches!(after, Err(Failure::State)), "{after:?}");
        server.abort();
    });
}

/// An ACK inside event_or ignores stop until the host replies. The caller
/// can see its own deadline start, even after an arbitrarily long idle wait.
#[test]
fn the_call_clock_times_an_internal_ack_but_never_an_idle_wait() {
    run(async {
        for fatal in [false, true] {
            let (near, far) = tokio::io::duplex(64 * 1024);
            let server = tokio::spawn(scripted(far, move |call| {
                let value: serde_json::Value = serde_json::from_str(call).unwrap();
                let result =
                    |r: &Reply<'_>| Outgoing::Result(value["id"].as_str().unwrap(), r).to_json();
                match value["method"].as_str().unwrap() {
                    "hello" => vec![result(&greeting())],
                    "stream.open" => vec![
                        result(&Reply::StreamOpen(Subscription {
                            subscription: 1,
                            window_bytes: WINDOW,
                        })),
                        Outgoing::Push(&Push::SnapshotBegin(SnapshotBegin {
                            subscription: 1,
                            message: 1,
                            version: version(1, false),
                        }))
                        .to_json(),
                    ],
                    "stream.ack" if fatal => vec![
                        Outgoing::Error(
                            value["id"].as_str(),
                            &Error::StoreStopped(StopCause {
                                cause: ErrorCode::StoreCorrupt,
                            }),
                        )
                        .to_json(),
                    ],
                    "stream.ack" => vec![],
                    _ => panic!("unexpected call"),
                }
            }));
            let mut client = Client::connect(near, &HostLimits::default(), REPO, instance())
                .await
                .unwrap();
            let clock = client.call_clock();
            client.call(&hello()).await.unwrap();
            assert!(
                client
                    .event_or(time::sleep(Duration::from_secs(15)))
                    .await
                    .unwrap()
                    .is_none()
            );
            assert_eq!(clock.since(), None);
            client.call(&open()).await.unwrap();
            assert_eq!(clock.since(), None);
            let start = time::Instant::now();
            let mut next = Box::pin(client.event_or(time::sleep(Duration::from_secs(1))));
            let waited = time::timeout(Duration::from_secs(10), &mut next).await;
            if fatal {
                assert!(
                    matches!(
                        waited,
                        Ok(Err(Failure::Acknowledgement(ErrorCode::StoreCorrupt)))
                    ),
                    "{waited:?}"
                );
            } else {
                assert!(waited.is_err());
                assert_eq!(clock.since(), Some(start));
            }
            drop(next);
            assert_eq!(clock.since(), None);
            server.abort();
        }
    });
}

/// A commit of no visible change.
fn end(message: u64, parts: u32) -> Push<'static> {
    Push::CommitEnd(CommitEnd {
        subscription: 1,
        message,
        parts,
        cursor: Bytes(vec![message as u8]),
        version: version(1, false),
    })
}

/// The snapshot of an empty document whose version lists no heads: messages 1
/// and 2, after which the subscription holds.
fn wide_snapshot() -> Session {
    let mut s = subscribed();
    let begin = Push::SnapshotBegin(SnapshotBegin {
        subscription: 1,
        message: 1,
        version: version(1, true),
    });
    let end = Push::SnapshotEnd(SnapshotEnd {
        subscription: 1,
        message: 2,
        parts: 0,
        bytes: begin.staged_bytes(),
        cursor: Bytes(vec![1]),
        fingerprint: version(1, true).fingerprint,
    });
    feed(&mut s, &begin).unwrap();
    feed(&mut s, &end).unwrap();
    s
}

fn installables(s: &mut Session) -> Vec<u64> {
    std::iter::from_fn(|| s.event())
        .map(|event| match event {
            Event::Installable(done) => done.message,
            Event::Reset { .. } => 0,
        })
        .collect()
}

/// A caller without [Client] installs through the session, and only the held
/// end releases what follows it.
#[test]
fn a_session_releases_a_held_end_once_installed() {
    let mut s = wide_snapshot();
    feed(&mut s, &end(3, 0)).unwrap();
    let Some(Event::Installable(snapshot)) = s.event() else {
        panic!("the held snapshot")
    };
    assert!(s.event().is_none());
    // An earlier end, installed again, releases nothing.
    let older = Installable {
        subscription: 1,
        message: 1,
        version: version(1, false),
        cursor: Bytes(vec![1]),
        content: Content::Snapshot(Vec::new()),
    };
    for (id, done, released) in [("3", &older, vec![]), ("4", &snapshot, vec![3])] {
        let sent = s.installed(done).unwrap();
        assert!(sent.contains("stream.ack"), "{sent}");
        let answered = Outgoing::Result(id, &Reply::StreamAck(Empty {})).to_json();
        assert!(s.receive(&answered).unwrap().is_some());
        assert_eq!(installables(&mut s), released, "{id}");
    }
}

/// An ended subscription counts until its reset has been taken, so that what
/// is kept of ended ones stays within the limit.
#[test]
fn a_subscription_counts_until_its_reset_is_taken() {
    let mut s = subscribed();
    let limit = HostLimits::default().subscriptions;
    // Each subscription brings a whole snapshot and then its reset, and
    // nothing is taken. Calls are numbered from 3 after `subscribed`.
    for id in 1..=limit {
        if id > 1 {
            s.start(&open()).unwrap();
            let granted = Reply::StreamOpen(Subscription {
                subscription: id,
                window_bytes: WINDOW,
            });
            let call = (id + 1).to_string();
            s.receive(&Outgoing::Result(&call, &granted).to_json())
                .unwrap();
        }
        let begin = Push::SnapshotBegin(SnapshotBegin {
            subscription: id,
            message: 1,
            version: version(1, false),
        });
        let end = Push::SnapshotEnd(SnapshotEnd {
            subscription: id,
            message: 2,
            parts: 0,
            bytes: begin.staged_bytes(),
            cursor: Bytes(vec![1]),
            fingerprint: version(1, false).fingerprint,
        });
        let reset = Push::StreamReset(StreamReset {
            subscription: id,
            message: 3,
            code: ErrorCode::CursorInvalidEvicted,
            detail: SnapshotLimit { limit: None },
        });
        for push in [begin, end, reset] {
            feed(&mut s, &push).unwrap();
        }
    }
    let resume = Call::StreamResume(StreamResume {
        branch: BRANCH,
        scope: Scope::Doc(DOC),
        cursor: Bytes(vec![1]),
        frontier_fingerprint: version(1, false).fingerprint,
        window_bytes: WINDOW,
    });
    for call in [open(), resume] {
        let refused = s.start(&call);
        assert!(matches!(refused, Err(Failure::State)), "{refused:?}");
    }
    // Closing an ended subscription gives it up: its reset and its place go.
    let close = Call::StreamClose(StreamClose { subscription: 2 });
    s.start(&close).unwrap();
    let closed = Reply::StreamClose(Empty {});
    let call = (limit + 2).to_string();
    s.receive(&Outgoing::Result(&call, &closed).to_json())
        .unwrap();
    s.start(&open()).unwrap();
    // Each reset is all that is left of its subscription.
    let offered: Vec<(bool, u32)> = std::iter::from_fn(|| s.event())
        .map(|event| match event {
            Event::Installable(done) => (false, done.subscription),
            Event::Reset { subscription, .. } => (true, subscription),
        })
        .collect();
    let ended = (1..=limit).filter(|&id| id != 2).map(|id| (true, id));
    assert_eq!(offered, ended.collect::<Vec<_>>());
}

/// A caller of the bare session cannot acknowledge past what it has not taken,
/// so the host cannot be drawn past a window of it.
#[test]
fn an_ack_does_not_pass_an_event_that_was_not_taken() {
    let ack = |message| {
        Call::StreamAck(StreamAck {
            subscription: 1,
            consumed_message: message,
            applied_cursor: None,
        })
    };
    let answer = |s: &mut Session, id: &str| {
        let answered = Outgoing::Result(id, &Reply::StreamAck(Empty {})).to_json();
        assert!(s.receive(&answered).unwrap().is_some());
    };
    let mut s = subscribed();
    // An empty snapshot, messages 1 and 2, and one commit of one part.
    let begin = Push::SnapshotBegin(SnapshotBegin {
        subscription: 1,
        message: 1,
        version: version(1, false),
    });
    let snapshot = Push::SnapshotEnd(SnapshotEnd {
        subscription: 1,
        message: 2,
        parts: 0,
        bytes: begin.staged_bytes(),
        cursor: Bytes(vec![1]),
        fingerprint: version(1, false).fingerprint,
    });
    feed(&mut s, &begin).unwrap();
    // What is still being staged is acknowledged as before.
    s.start(&ack(1)).unwrap();
    answer(&mut s, "3");
    for push in [snapshot, insert(1, 3, 0, "a"), end(4, 1)] {
        feed(&mut s, &push).unwrap();
    }
    // The end that was not taken may be acknowledged, nothing after it.
    for message in [3, 4] {
        let refused = s.start(&ack(message));
        assert!(matches!(refused, Err(Failure::State)), "{refused:?}");
    }
    s.start(&ack(2)).unwrap();
    answer(&mut s, "4");
    // Taking it moves the limit to the next end.
    assert!(matches!(s.event(), Some(Event::Installable(done)) if done.message == 2));
    assert!(matches!(s.start(&ack(5)), Err(Failure::State)));
    s.start(&ack(4)).unwrap();
    answer(&mut s, "5");
}

/// A plain acknowledgement does not pass a version that waits for its heads
/// either: the host would be drawn past the one window the client can keep.
#[test]
fn a_plain_ack_does_not_pass_a_version_that_is_not_installed() {
    let ack = |message| {
        Call::StreamAck(StreamAck {
            subscription: 1,
            consumed_message: message,
            applied_cursor: None,
        })
    };
    let answer = |s: &mut Session, id: &str| {
        let answered = Outgoing::Result(id, &Reply::StreamAck(Empty {})).to_json();
        assert!(s.receive(&answered).unwrap().is_some());
    };
    let mut s = wide_snapshot();
    let Some(Event::Installable(done)) = s.event() else {
        panic!("the snapshot");
    };
    let text = "x".repeat(900 << 10);
    for message in 3..5 {
        feed(&mut s, &insert(1, message, message as u32 - 3, &text)).unwrap();
    }
    for message in [3, 4] {
        let refused = s.start(&ack(message));
        assert!(matches!(refused, Err(Failure::State)), "{refused:?}");
    }
    // The end itself is given back, and with it the host's credit up to one
    // window past it, which the client can keep.
    s.start(&ack(done.message)).unwrap();
    answer(&mut s, "3");
    feed(&mut s, &insert(1, 5, 2, &"y".repeat(100 << 10))).unwrap();
    // Installing releases what was kept.
    s.installed(&done).unwrap();
    answer(&mut s, "4");
    feed(&mut s, &end(6, 3)).unwrap();
    assert_eq!(installables(&mut s), [6]);
}

/// A session that is closed offers nothing that was staged.
#[test]
fn a_closed_session_offers_nothing() {
    let mut s = wide_snapshot();
    // Messages 1 and 2 are a whole snapshot; 3 is missing.
    assert!(feed(&mut s, &insert(1, 4, 0, "ab")).is_err() && s.closed());
    assert!(s.event().is_none());
}

/// What follows a version without heads is kept as it came, up to the window:
/// more is the host's fault, and a reset needs no install.
#[test]
fn what_follows_a_held_end_is_bounded_and_a_reset_passes_it() {
    let mut s = wide_snapshot();
    feed(&mut s, &insert(1, 3, 0, "ab")).unwrap();
    feed(&mut s, &end(4, 1)).unwrap();
    assert_eq!(installables(&mut s), [2]);
    let reset = Push::StreamReset(StreamReset {
        subscription: 1,
        message: 5,
        code: ErrorCode::CursorInvalidEvicted,
        detail: SnapshotLimit { limit: None },
    });
    feed(&mut s, &reset).unwrap();
    assert_eq!(installables(&mut s), [0]);
    assert!(!s.closed());

    // The window granted is 2 MiB.
    let mut s = wide_snapshot();
    let text = "x".repeat(900 << 10);
    for message in 3..5 {
        feed(&mut s, &insert(1, message, message as u32 - 3, &text)).unwrap();
    }
    assert!(feed(&mut s, &insert(1, 5, 2, &text)).is_err() && s.closed());

    // The numbers are checked as the pushes arrive.
    let mut s = wide_snapshot();
    assert!(feed(&mut s, &insert(1, 4, 0, "ab")).is_err() && s.closed());
}
