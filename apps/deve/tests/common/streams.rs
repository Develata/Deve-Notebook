//! What the stream suites share: opening, taking events with a deadline, and
//! putting an installed snapshot and commits back together. No loop here waits
//! without end.
use super::{
    Fixture, WAIT,
    host::{Raw, command},
    pages::{MOST_PAGES, Pages},
    reads::{Peer, committed, make, node},
};
use deve_app::host::{Config, Env, Hooks, Point};
use deve_model::{
    BranchId, DocId, IntentId, NodeId, NodeKind, OpId,
    json::{self, Incoming},
    request::{Command, CommandBase, EditInput, Splice},
    wire::*,
};
use deve_protocol::client::{Content, Event, Installable, Response};
use std::{
    collections::BTreeMap,
    future::poll_fn,
    mem::{Discriminant, discriminant},
    pin::pin,
    sync::{Arc, Mutex, mpsc},
    task::Poll,
};
use tokio::time::{Instant, sleep, timeout};

/// Records every point the host reaches, and can hold the thread that reaches
/// one. Points are matched by their kind, whatever the connection.
#[derive(Clone, Default)]
pub struct Watch(Arc<Watched>);

#[derive(Default)]
struct Watched {
    log: Mutex<Vec<Point>>,
    changed: tokio::sync::Notify,
    hold: Mutex<Option<(Discriminant<Point>, mpsc::Receiver<()>)>>,
}

impl Hooks for Watch {
    fn folder_start(&self) {
        self.reached(Point::FolderStart)
    }

    fn reached(&self, point: Point) {
        let held = self
            .0
            .hold
            .lock()
            .unwrap()
            .take_if(|(kind, _)| *kind == discriminant(&point));
        self.0.log.lock().unwrap().push(point);
        self.0.changed.notify_waiters();
        if let Some((_, release)) = held {
            // A test that fails lets go by dropping the sender.
            let _ = release.recv_timeout(WAIT);
        }
    }
}

impl Watch {
    /// Hold the next thread to reach a point of `point`'s kind, until the
    /// returned sender sends or is dropped.
    pub fn hold(&self, point: Point) -> mpsc::Sender<()> {
        let (release, held) = mpsc::channel();
        *self.0.hold.lock().unwrap() = Some((discriminant(&point), held));
        release
    }

    pub fn count(&self, point: Point) -> usize {
        let kind = discriminant(&point);
        let log = self.0.log.lock().unwrap();
        log.iter().filter(|p| discriminant(*p) == kind).count()
    }

    pub fn log(&self) -> Vec<Point> {
        self.0.log.lock().unwrap().clone()
    }

    /// Each of `conns` was told to stop before the last answer to `served`
    /// was handed over: at a fatal stop, the failing one.
    pub fn told_before_answer(&self, conns: &[u64], served: u64) {
        let log = self.log();
        let answer = log.iter().rposition(|p| *p == Point::Answer(served));
        let answer = answer.expect("an answer");
        for &conn in conns {
            assert!(
                log[..answer].contains(&Point::Halt(conn)),
                "{conn}: {log:?}"
            );
        }
    }

    pub async fn until(&self, point: Point, count: usize) {
        timeout(WAIT, async {
            loop {
                let next = self.0.changed.notified();
                if self.count(point) >= count {
                    break;
                }
                next.await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{point:?} {count} times in time"));
    }

    /// Wait until `point` has stopped being reached, and count it.
    pub async fn settled(&self, point: Point) -> usize {
        let deadline = Instant::now() + WAIT;
        loop {
            let before = self.count(point);
            sleep(QUIET).await;
            if self.count(point) == before {
                return before;
            }
            assert!(Instant::now() < deadline, "{point:?} goes on");
        }
    }
}

/// A push as it came over the wire, and its charge against the window.
#[derive(Debug)]
pub struct Pushed {
    pub text: String,
    pub name: &'static str,
    pub subscription: u32,
    /// 0 for a reset, which has no number.
    pub message: u64,
    pub staged: u64,
}

fn received(text: String) -> Result<Pushed, String> {
    let Ok(Incoming::Push(push)) = json::incoming(&text) else {
        return Err(text);
    };
    let (subscription, message) = match &push {
        Push::SnapshotBegin(p) => (p.subscription, p.message),
        Push::SnapshotPart(p) => (p.subscription, p.message),
        Push::SnapshotEnd(p) => (p.subscription, p.message),
        Push::StreamPart(p) => (p.subscription, p.message),
        Push::CommitEnd(p) => (p.subscription, p.message),
        Push::StreamReset(p) => (p.subscription, 0),
    };
    let (name, staged) = (push.name(), push.staged_bytes());
    Ok(Pushed {
        name,
        subscription,
        message,
        staged,
        text,
    })
}

impl Pushed {
    pub fn push(&self) -> Push<'_> {
        let Ok(Incoming::Push(push)) = json::incoming(&self.text) else {
            unreachable!("parsed once")
        };
        push
    }
}

/// Far more than any fixture sends at once.
const MOST_PUSHES: usize = 4096;

/// The next push; an answer is a failure.
pub async fn push(raw: &mut Raw) -> Pushed {
    let text = timeout(WAIT, raw.text()).await.expect("a push in time");
    received(text).unwrap_or_else(|t| panic!("expected a push, got {t}"))
}

/// The next answer, and the pushes that come before it.
pub async fn any_answer(raw: &mut Raw) -> (String, Vec<Pushed>) {
    let mut before = Vec::new();
    loop {
        assert!(before.len() < MOST_PUSHES, "a runaway");
        let text = timeout(WAIT, raw.text()).await.expect("an answer in time");
        match received(text) {
            Ok(push) => before.push(push),
            Err(text) => return (text, before),
        }
    }
}

/// The answer to call `id`, after any pushes that come before it.
pub async fn answer(raw: &mut Raw, id: &str) -> (String, Vec<Pushed>) {
    let (text, before) = any_answer(raw).await;
    match json::incoming(&text).unwrap() {
        Incoming::Result(r) => assert_eq!(r.id, id, "{text}"),
        Incoming::Error(got, _) => assert_eq!(got.as_deref(), Some(id), "{text}"),
        Incoming::Push(_) => unreachable!(),
    }
    (text, before)
}

/// The pushes until none comes for a while.
pub async fn drain(raw: &mut Raw) -> Vec<Pushed> {
    let mut pushes = Vec::new();
    while let Ok(text) = timeout(QUIET, raw.text()).await {
        assert!(pushes.len() < MOST_PUSHES, "a runaway");
        pushes.push(received(text).unwrap_or_else(|t| panic!("expected a push, got {t}")));
    }
    pushes
}

/// At least one push, and those that follow it without a pause.
pub async fn burst(raw: &mut Raw) -> Vec<Pushed> {
    let mut pushes = vec![push(raw).await];
    pushes.extend(drain(raw).await);
    pushes
}

/// The pushes up to and with the first `name`.
pub async fn until_push(raw: &mut Raw, name: &str) -> Vec<Pushed> {
    let mut pushes = Vec::new();
    loop {
        assert!(pushes.len() < MOST_PUSHES, "a runaway");
        let next = push(raw).await;
        let done = next.name == name;
        pushes.push(next);
        if done {
            return pushes;
        }
    }
}

/// Open a stream on a raw connection.
pub async fn raw_open(raw: &mut Raw, id: &str, scope: Scope, window: u32) -> u32 {
    raw.call(id, &open(scope, window)).await;
    let (text, before) = answer(raw, id).await;
    assert!(before.is_empty(), "{before:?}");
    match super::host::result(&text, id, Method::StreamOpen) {
        Reply::StreamOpen(s) => s.subscription,
        other => panic!("{other:?}"),
    }
}

/// What the pushes charge against a window.
pub fn wire_bytes(pushes: &[Pushed]) -> usize {
    pushes.iter().map(|p| p.text.len()).sum()
}

pub fn text_of(pushes: &[Pushed]) -> String {
    let mut text = String::new();
    for p in pushes {
        if let Push::SnapshotPart(SnapshotPart {
            content: SnapshotContent::Text(slice),
            ..
        }) = p.push()
        {
            text.push_str(&slice.text);
        }
    }
    text
}

/// How long a push that must not come is waited for.
pub const QUIET: std::time::Duration = std::time::Duration::from_millis(300);
pub const WINDOW: u32 = 2 << 20;

/// The least window these suites ask for; the host's own least is 16 KiB.
pub const SMALL: u32 = 16 << 10;

pub fn small_windows(config: &mut Config, _: &mut Env) {
    config.limits.wire.window_min_bytes = SMALL;
}

/// Request `n`: replace each span of `doc` with its text, based on `head`.
pub fn splice_call(
    f: &Fixture,
    n: u16,
    doc: NodeId,
    head: OpId,
    splices: &[(u32, u32, &str)],
) -> Call<'static> {
    splice_on(f, n, doc, &[head], splices)
}

/// `splice_call` based on every one of `heads`.
pub fn splice_on(
    f: &Fixture,
    n: u16,
    doc: NodeId,
    heads: &[OpId],
    splices: &[(u32, u32, &str)],
) -> Call<'static> {
    let mut id = [0; 16];
    id[..2].copy_from_slice(&n.to_be_bytes());
    let splices = splices
        .iter()
        .map(|&(pos, len, text)| Splice {
            pos,
            len,
            text: String::leak(text.to_owned()),
        })
        .collect();
    let edit = Command::DocEdit {
        doc,
        base: CommandBase {
            branch: BranchId::MAIN,
            base: heads.iter().copied().collect(),
            intent: IntentId(id),
        },
        merge: false,
        input: EditInput::Splices(splices),
    };
    let mut call = command(f, 0, edit);
    call.request_id = id;
    Call::Command(call)
}

/// One document and the connection that writes it.
pub struct Scene<'f> {
    pub f: &'f Fixture,
    pub peer: Peer,
    /// The number of the last write's request.
    pub n: u16,
    pub doc: NodeId,
    /// The last op written to the document, or the one that made it.
    pub head: OpId,
}

impl<'f> Scene<'f> {
    /// Make the document, as `one`.
    pub async fn new(f: &'f Fixture, mut peer: Peer) -> Self {
        let created = make(f, &mut peer, 100, NodeKind::Doc, NodeId::ROOT, "one", &[]).await;
        Self {
            f,
            peer,
            n: 100,
            doc: node(created),
            head: created,
        }
    }

    pub fn scope(&self) -> Scope {
        Scope::Doc(self.doc)
    }

    /// The command that replaces each span with its text.
    pub fn splices(&mut self, splices: &[(u32, u32, &str)]) -> Call<'static> {
        self.n += 1;
        splice_call(self.f, self.n, self.doc, self.head, splices)
    }

    pub async fn splice_all(&mut self, splices: &[(u32, u32, &str)]) -> OpId {
        let call = self.splices(splices);
        self.head = committed(self.peer.call(&call).await.unwrap());
        self.head
    }

    /// Replace `len` scalars at `pos` with `text`.
    pub async fn edit(&mut self, pos: u32, len: u32, text: &str) -> OpId {
        self.splice_all(&[(pos, len, text)]).await
    }

    pub async fn prepend(&mut self, text: &str) -> OpId {
        self.edit(0, 0, text).await
    }

    /// The document's text as another read sees it.
    pub async fn read(&mut self, at: At) -> (HeldText, Version) {
        read_text(&mut self.peer, self.doc, at).await
    }
}

/// A subscriber that has installed its first snapshot.
pub struct Follower {
    pub peer: Peer,
    pub subscription: u32,
    pub held: HeldText,
    /// The last installed cursor and its version's fingerprint.
    pub cursor: Token,
    pub fingerprint: Digest,
}

impl Follower {
    pub async fn open(mut peer: Peer, scope: Scope) -> Self {
        let subscription = subscribe(&mut peer, &open(scope, WINDOW)).await;
        let snapshot = installable(&mut peer).await;
        assert_eq!(snapshot.subscription, subscription);
        let mut held = HeldText::default();
        held.apply(&snapshot.content);
        install(&mut peer, &snapshot).await;
        Self {
            peer,
            subscription,
            held,
            cursor: snapshot.cursor,
            fingerprint: snapshot.version.fingerprint,
        }
    }

    /// Install the next commit.
    pub async fn commit(&mut self) -> Installable {
        let commit = installable(&mut self.peer).await;
        assert_eq!(commit.subscription, self.subscription);
        self.held.apply(&commit.content);
        install(&mut self.peer, &commit).await;
        self.cursor = commit.cursor.clone();
        self.fingerprint = commit.version.fingerprint;
        commit
    }
}

/// Both futures, polled in turn: the tests' runtime has no macro for it.
pub async fn both<A, B>(a: impl Future<Output = A>, b: impl Future<Output = B>) -> (A, B) {
    let (mut a, mut b) = (pin!(a), pin!(b));
    let (mut x, mut y) = (None, None);
    poll_fn(|cx| {
        if x.is_none()
            && let Poll::Ready(v) = a.as_mut().poll(cx)
        {
            x = Some(v);
        }
        if y.is_none()
            && let Poll::Ready(v) = b.as_mut().poll(cx)
        {
            y = Some(v);
        }
        match (&x, &y) {
            (Some(_), Some(_)) => Poll::Ready(()),
            _ => Poll::Pending,
        }
    })
    .await;
    (x.unwrap(), y.unwrap())
}

pub fn open(scope: Scope, window_bytes: u32) -> Call<'static> {
    Call::StreamOpen(StreamOpen {
        branch: BranchId::MAIN,
        scope,
        window_bytes,
    })
}

pub fn resume(scope: Scope, cursor: Token, fingerprint: Digest) -> Call<'static> {
    Call::StreamResume(StreamResume {
        branch: BranchId::MAIN,
        scope,
        cursor,
        frontier_fingerprint: fingerprint,
        window_bytes: WINDOW,
    })
}

pub fn close(subscription: u32) -> Call<'static> {
    Call::StreamClose(StreamClose { subscription })
}

pub fn ack(
    subscription: u32,
    consumed_message: u64,
    applied_cursor: Option<Token>,
) -> Call<'static> {
    Call::StreamAck(StreamAck {
        subscription,
        consumed_message,
        applied_cursor,
    })
}

/// The number of the subscription a `stream.open` or `stream.resume` made.
pub async fn subscribe(peer: &mut Peer, call: &Call<'_>) -> u32 {
    match peer.call(call).await.unwrap() {
        Response::Result(Reply::StreamOpen(s) | Reply::StreamResume(s)) => s.subscription,
        other => panic!("expected a subscription, got {other:?}"),
    }
}

pub async fn accepted(peer: &mut Peer, call: &Call<'_>) {
    match peer.call(call).await.unwrap() {
        Response::Result(_) => {}
        other => panic!("expected an answer, got {other:?}"),
    }
}

pub async fn event(peer: &mut Peer) -> Event {
    timeout(WAIT, peer.next_event())
        .await
        .expect("a push in time")
        .unwrap()
}

pub async fn installable(peer: &mut Peer) -> Installable {
    match event(peer).await {
        Event::Installable(done) => done,
        other => panic!("expected a snapshot or a commit, got {other:?}"),
    }
}

pub async fn reset(peer: &mut Peer) -> (u32, ErrorCode, Option<u64>) {
    match event(peer).await {
        Event::Reset {
            subscription,
            code,
            limit,
        } => (subscription, code, limit),
        other => panic!("expected a reset, got {other:?}"),
    }
}

pub async fn install(peer: &mut Peer, done: &Installable) {
    match peer.installed(done).await.unwrap() {
        Response::Result(Reply::StreamAck(_)) => {}
        other => panic!("the cursor is installable: {other:?}"),
    }
}

/// Nothing arrives for a while.
pub async fn quiet(peer: &mut Peer) {
    let waited = peer.event_or(tokio::time::sleep(QUIET)).await;
    assert!(
        matches!(waited, Ok(None)),
        "expected no push, got {waited:?}"
    );
}

/// A document's text as a stream's client holds it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HeldText {
    pub scalars: Vec<(char, deve_model::OpId, u32, deve_model::ActorId)>,
}

impl HeldText {
    pub fn string(&self) -> String {
        self.scalars.iter().map(|s| s.0).collect()
    }

    fn put(
        &mut self,
        at: usize,
        text: &str,
        op: deve_model::OpId,
        offset: u32,
        author: deve_model::ActorId,
    ) {
        let new = text
            .chars()
            .enumerate()
            .map(|(i, c)| (c, op, offset + i as u32, author));
        self.scalars.splice(at..at, new);
    }

    /// The snapshot or commit, applied.
    pub fn apply(&mut self, content: &Content) {
        match content {
            Content::Snapshot(parts) => {
                self.scalars.clear();
                for part in parts {
                    self.snapshot_part(part);
                }
            }
            Content::Commit(parts) => {
                for part in parts {
                    self.changes(part);
                }
            }
        }
    }

    /// The content of one push, applied as it comes.
    pub fn push(&mut self, push: &Push<'_>) {
        match push {
            Push::SnapshotBegin(_) => self.scalars.clear(),
            Push::SnapshotPart(p) => self.snapshot_part(&p.content),
            Push::StreamPart(p) => self.changes(&p.content),
            _ => {}
        }
    }

    fn snapshot_part(&mut self, part: &SnapshotContent<'_>) {
        let SnapshotContent::Text(slice) = part else {
            panic!("a document's snapshot holds text")
        };
        let mut chars = slice.text.chars();
        for run in &slice.runs {
            let piece: String = chars.by_ref().take(run.len as usize).collect();
            let end = self.scalars.len();
            self.put(end, &piece, run.op, run.offset, run.author);
        }
    }

    fn changes(&mut self, part: &ChangeContent<'_>) {
        let ChangeContent::Text(changes) = part else {
            panic!("a document's commit holds text")
        };
        for change in changes {
            match change {
                TextChange::Insert(i) => {
                    self.put(i.pos as usize, &i.text, i.op, i.offset, i.author)
                }
                TextChange::Delete(d) => {
                    self.scalars.drain(d.pos as usize..(d.pos + d.len) as usize);
                }
            }
        }
    }
}

/// A tree as a stream's client holds it: each node's kind, parent and name.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HeldTree {
    pub nodes: BTreeMap<NodeId, (NodeKind, NodeId, String)>,
}

impl HeldTree {
    /// The content of one push, applied as it comes.
    pub fn push(&mut self, push: &Push<'_>) {
        match push {
            Push::SnapshotBegin(_) => self.nodes.clear(),
            Push::SnapshotPart(p) => self.snapshot_part(&p.content),
            Push::StreamPart(p) => self.changes(&p.content),
            _ => {}
        }
    }

    pub fn apply(&mut self, content: &Content) {
        match content {
            Content::Snapshot(parts) => {
                self.nodes.clear();
                for part in parts {
                    self.snapshot_part(part);
                }
            }
            Content::Commit(parts) => {
                for part in parts {
                    self.changes(part);
                }
            }
        }
    }

    fn snapshot_part(&mut self, part: &SnapshotContent<'_>) {
        let SnapshotContent::Tree(nodes) = part else {
            panic!("a tree's snapshot holds nodes")
        };
        for n in nodes {
            let held = (n.kind, n.parent, n.name.to_string());
            self.nodes.insert(n.id, held);
        }
    }

    /// Each change must start from what is held: its kind and where it was.
    fn changes(&mut self, part: &ChangeContent<'_>) {
        let ChangeContent::Tree(changes) = part else {
            panic!("a tree's commit holds placements")
        };
        for change in changes {
            let held = self.nodes.get(&change.id);
            if let Some((kind, ..)) = held {
                assert_eq!(change.kind, *kind, "{:?}", change.id);
            }
            let was = change
                .before
                .as_ref()
                .map(|p| (p.parent, p.name.to_string()));
            let had = held.map(|(_, parent, name)| (*parent, name.clone()));
            assert_eq!(was, had, "where {:?} was", change.id);
            match &change.after {
                Some(p) => {
                    let held = (change.kind, p.parent, p.name.to_string());
                    self.nodes.insert(change.id, held);
                }
                None => {
                    self.nodes.remove(&change.id);
                }
            }
        }
    }
}

/// Every part of a view read on another connection, and its version.
async fn view(
    peer: &mut Peer,
    mut at: At,
    scope: Scope,
    mut each: impl FnMut(&ViewPart<'_>),
) -> Version {
    let mut pages = Pages::new(MOST_PAGES);
    let mut token = None;
    loop {
        let call = Call::ViewGet(ViewGet {
            branch: BranchId::MAIN,
            at: at.clone(),
            scope: scope.clone(),
            page: token.clone(),
        });
        let response = peer.call(&call).await.unwrap();
        let Response::Result(Reply::ViewGet(page)) = response else {
            panic!("expected a view, got {response:?}")
        };
        page.parts.iter().for_each(&mut each);
        pages.follow(page.next.as_ref());
        let Some(next) = page.next else {
            return page.version;
        };
        // A later page names the version the first one read.
        at = At::FrontierRef(page.version.frontier_ref);
        token = Some(next);
    }
}

/// The document read on another connection at `at`, as the stream's client
/// holds it.
pub async fn read_text(peer: &mut Peer, doc: DocId, at: At) -> (HeldText, Version) {
    let mut text = HeldText::default();
    let version = view(peer, at, Scope::Doc(doc), |part| {
        let ViewPart::Doc(d) = part else {
            panic!("a document's view holds documents")
        };
        let mut chars = d.text.chars();
        for run in &d.runs {
            let piece: String = chars.by_ref().take(run.len as usize).collect();
            let end = text.scalars.len();
            text.put(end, &piece, run.op, run.offset, run.author);
        }
    })
    .await;
    (text, version)
}

/// The tree read on another connection.
pub async fn read_tree(peer: &mut Peer) -> HeldTree {
    let mut tree = HeldTree::default();
    view(peer, At::Tip, Scope::Tree, |part| {
        let ViewPart::Tree(nodes) = part else {
            panic!("a tree's view holds nodes")
        };
        for n in nodes {
            let held = (n.kind, n.parent, n.name.to_string());
            tree.nodes.insert(n.id, held);
        }
    })
    .await;
    tree
}
