//! Real driver, transport, staging and subscription credit. Only the
//! engine end and the connector's choice of host are scripted.
use deve_client::{Address, Attempt, Client, Document, Files, client};
use deve_editor::{Action, EditId, Pos, Request, Revision, Splice, StepId};
use deve_model::{
    ActorId, BranchId, NodeId, OpId, RepoId, SignerKey,
    json::{Encode, Outgoing},
    wire::*,
};
use deve_protocol::{
    client::{Client as Link, Response, fingerprint},
    limits::HostLimits,
    parts::{Identity, Payload},
    server::*,
};
use std::{
    future::poll_fn,
    pin::{Pin, pin},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context as Cx, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf},
    sync::{mpsc, oneshot, watch},
    time::{self, Duration},
};

pub const REPO: RepoId = RepoId([1; 32]);
pub const KEY: SignerKey = SignerKey([3; 32]);
pub const AUTHOR: ActorId = ActorId([4; 32]);
pub const DOC: Address = Address {
    branch: BranchId([7; 16]),
    doc: NodeId([9; 32]),
};
pub fn store() -> Bytes {
    Bytes(vec![0x5a])
}

pub fn run(test: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap()
        .block_on(async {
            // Disk workers are real threads. Keep the simulated clock still
            // while they finish. Real time bounds the test: a count of polls
            // would depend on how fast this loop runs beside the disk.
            let mut test = pin!(test);
            let began = std::time::Instant::now();
            poll_fn(|cx| {
                assert!(
                    began.elapsed() < std::time::Duration::from_secs(60),
                    "peer made no progress"
                );
                if test.as_mut().poll(cx).is_ready() {
                    Poll::Ready(())
                } else {
                    cx.waker().wake_by_ref();
                    Poll::Pending
                }
            })
            .await;
        })
}

pub async fn advance(ms: u64) {
    time::advance(Duration::from_millis(ms)).await;
    for _ in 0..32 {
        tokio::task::yield_now().await;
    }
}

pub fn submit(d: &mut Document, n: u64, text: &str) {
    d.send(Request::Submit {
        edit: EditId(n),
        base: Revision(0),
        step: StepId(n),
        action: Action::Splices(vec![Splice {
            at: Pos(0),
            len: 0,
            text: text.to_string(),
        }]),
    })
    .unwrap();
}

type Offer = oneshot::Sender<Attempt<Gate>>;

pub struct Test {
    pub client: Client,
    pub files: Files,
    pub attempts: mpsc::UnboundedReceiver<Offer>,
    task: tokio::task::JoinHandle<()>,
    pub home: tempfile::TempDir,
}

impl Test {
    pub fn new() -> Self {
        Self::at(tempfile::tempdir().unwrap())
    }

    pub async fn restart(self) -> Self {
        self.client.shutdown();
        self.task.await.unwrap();
        drop(self.client);
        drop(self.files);
        Self::at(self.home)
    }

    fn at(home: tempfile::TempDir) -> Self {
        let files = Files::open(home.path().join("client")).unwrap();
        let (client, driver) = client(REPO, store(), files.clone()).unwrap();
        let (tx, attempts) = mpsc::unbounded_channel();
        let task = tokio::spawn(driver.run(move |repo, instance| {
            assert_eq!((repo, instance), (REPO, store()));
            let (offer, reply) = oneshot::channel();
            tx.send(offer).unwrap();
            async move { reply.await.unwrap() }
        }));
        Self {
            client,
            files,
            attempts,
            task,
            home,
        }
    }

    pub fn open(&self) -> Document {
        self.client.open(DOC, false).unwrap()
    }

    pub async fn connect(&mut self) -> Peer {
        self.host(KEY, Some(AUTHOR), false).await
    }

    pub async fn host(&mut self, key: SignerKey, author: Option<ActorId>, damaged: bool) -> Peer {
        let offer = self.attempts.recv().await.expect("new attempt");
        let (peer, client) = connected(key, author).await;
        assert!(
            offer
                .send(Attempt {
                    damaged,
                    result: Ok(client)
                })
                .is_ok()
        );
        peer
    }

    pub async fn started(&mut self) -> (Document, Peer) {
        let mut d = self.open();
        let mut p = self.connect().await;
        p.snapshot().await;
        let start = d.start().await.unwrap();
        assert_eq!(start.access, deve_editor::Access::ReadWrite);
        assert_eq!(start.revision, Revision(0));
        assert!(start.text.is_empty());
        p.applied().await;
        (d, p)
    }

    pub fn quiet(&self) {
        assert!(self.attempts.is_empty(), "unexpected connector call");
    }

    pub async fn finish(self) {
        self.client.shutdown();
        self.task.await.unwrap();
    }
}

/// An armed transport accepts the next call in full, then stops reading
/// the answer. The test can distinguish an overdue ACK from an idle wait.
pub struct Gate {
    io: DuplexStream,
    block: Arc<AtomicUsize>,
}

impl AsyncRead for Gate {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Cx<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.block.load(Ordering::SeqCst) == 1 {
            return Poll::Pending;
        }
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}
impl AsyncWrite for Gate {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Cx<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let result = Pin::new(&mut self.io).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = result
            && n == buf.len()
        {
            let _ = self
                .block
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                    (n > 1).then(|| n - 1)
                });
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Cx<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Cx<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

pub enum Job {
    Pull(Pull),
    Applied(Token),
    Command(Ticket, RequestStatus),
    Status(Ticket, RequestStatus),
    Resume(Ticket, StreamResume),
    Heads(Ticket, FrontierHeads),
    Detail(Ticket, RequestDetail),
    View(Ticket, ViewInclusion),
    History(Ticket, HistoryList),
    Finish(Ticket, RequestStatus, usize),
}

struct Script {
    tip: watch::Receiver<u64>,
    jobs: mpsc::UnboundedSender<Job>,
    tx: Sender,
    author: Option<ActorId>,
}
impl Host for Script {
    fn verify(&mut self, _: SignerKey, _: &[u8; 99], _: &Signature) -> bool {
        unreachable!()
    }
    fn open(&mut self, t: Ticket) {
        self.tx.send(Completion::Opened(t, self.author)).unwrap();
    }
    fn bind(&mut self, _: Ticket, _: SignerKey) {
        unreachable!()
    }
    fn call(&mut self, t: Ticket, _: &str, c: Call<'_>) {
        self.jobs
            .send(match c {
                Call::Command(q) => Job::Command(
                    t,
                    RequestStatus {
                        request_id: q.request_id,
                        digest: q.digest,
                    },
                ),
                Call::RequestStatus(q) => Job::Status(t, q),
                Call::StreamResume(q) => Job::Resume(t, q),
                Call::FrontierHeads(q) => Job::Heads(t, q),
                Call::RequestDetail(q) => Job::Detail(t, q),
                Call::ViewInclusion(q) => Job::View(t, q),
                Call::HistoryList(q) => Job::History(t, q),
                other => panic!("unexpected call {:?}", other.method()),
            })
            .unwrap();
    }
    fn pull(&mut self, p: Pull) {
        if let Cursor::Live { at, .. } = p.cursor
            && at.number >= *self.tip.borrow()
        {
            self.tx
                .send(Completion::Pages(
                    p.subscription,
                    vec![Page::Tip(at.number)],
                ))
                .unwrap();
        } else {
            self.jobs.send(Job::Pull(p)).unwrap();
        }
    }
    fn applied(&mut self, cursor: &Token, _: BranchId, _: StreamScope) -> Option<u64> {
        self.jobs.send(Job::Applied(cursor.clone())).unwrap();
        Some(u64::from(cursor.0[0]))
    }
    fn finish(&mut self, t: Ticket, p: Payload) {
        assert_eq!(
            deve_model::request::RequestV1::decode_command(p.bytes())
                .unwrap()
                .digest(),
            match p.identity() {
                Identity::Write { digest, .. } => digest,
                _ => unreachable!(),
            }
        );
        let Identity::Write {
            request_id, digest, ..
        } = p.identity()
        else {
            unreachable!()
        };
        self.jobs
            .send(Job::Finish(
                t,
                RequestStatus { request_id, digest },
                p.bytes().len(),
            ))
            .unwrap();
    }
    fn reply_free(&mut self) {}
    fn closed(&mut self) {}
}

pub struct Peer {
    pub tip: watch::Sender<u64>,
    pub jobs: mpsc::UnboundedReceiver<Job>,
    pub tx: Sender,
    pub block: Arc<AtomicUsize>,
    pub task: tokio::task::JoinHandle<()>,
}

pub async fn connected(key: SignerKey, author: Option<ActorId>) -> (Peer, Link<Gate>) {
    let limits = HostLimits::default();
    let (near, far) = tokio::io::duplex(64 * 1024);
    let (tx, rx) = channel();
    let (send, jobs) = mpsc::unbounded_channel();
    let (tip, seen) = watch::channel(1);
    let host = Script {
        tip: seen.clone(),
        jobs: send,
        tx: tx.clone(),
        author,
    };
    let reservation = Admission::new(limits.clone()).unwrap().reserve().unwrap();
    let context = Context {
        repo: REPO,
        instance: store(),
        host_key: key,
        root_key: SignerKey([2; 32]),
        challenge: Bytes32([5; 32]),
    };
    let task = tokio::spawn(async move {
        let _ = serve(far, reservation, context, host, rx.with_tip(seen)).await;
    });
    let block = Arc::new(AtomicUsize::new(0));
    let io = Gate {
        io: near,
        block: block.clone(),
    };
    let mut client = Link::connect(io, &limits, REPO, store()).await.unwrap();
    let call = Call::Hello(Hello {
        version: 1,
        client: ClientInfo {
            name: "test".into(),
            version: "1".into(),
        },
        required_capabilities: Default::default(),
        repo: REPO,
        instance: store(),
        descriptor: None,
    });
    assert!(matches!(
        client.call(&call).await.unwrap(),
        Response::Result(Reply::Hello(_))
    ));
    (
        Peer {
            tip,
            jobs,
            tx,
            block,
            task,
        },
        client,
    )
}

pub fn version(ids: &[OpId]) -> Version {
    let count = ids.len() as u32;
    Version {
        count,
        heads: (count <= 64).then(|| ids.to_vec()),
        frontier_ref: [8; 16],
        fingerprint: fingerprint(count, ids.iter()),
    }
}

pub fn pos(n: u64) -> Position {
    Position {
        generation: [0; 16],
        number: n,
        prefix: [0; 32],
    }
}
pub fn page(p: Push<'_>, next: Cursor, installs: Option<u64>) -> Page {
    Page::Push {
        text: Outgoing::Push(&p).to_json(),
        next,
        installs,
    }
}

impl Peer {
    pub async fn next(&mut self) -> Job {
        self.jobs.recv().await.expect("connection ended")
    }
    pub async fn pull(&mut self) -> Pull {
        let Job::Pull(p) = self.next().await else {
            panic!("expected open")
        };
        assert_eq!(p.branch, DOC.branch);
        assert_eq!(p.room, 2 << 20);
        assert!(matches!(p.cursor, Cursor::Open));
        p
    }
    pub fn send(&self, completion: Completion) {
        self.tx.send(completion).unwrap();
    }
    pub fn answer(&self, t: Ticket, r: Result<&Reply<'_>, &Error<'_>>) {
        let a = t.answer(r).unwrap_or_else(|_| panic!("oversize response"));
        self.send(Completion::Answer(a));
    }
    pub async fn command(&mut self) -> (Ticket, RequestStatus) {
        let Job::Command(t, q) = self.next().await else {
            panic!("expected command")
        };
        (t, q)
    }
    pub async fn status(&mut self, expected: &RequestStatus) -> Ticket {
        let Job::Status(t, q) = self.next().await else {
            panic!("status first")
        };
        assert_eq!(&q, expected);
        t
    }
    pub async fn resume(&mut self) {
        let Job::Resume(t, q) = self.next().await else {
            panic!("resume expected")
        };
        self.resume_at(t, q);
    }
    pub fn resume_at(&self, t: Ticket, q: StreamResume) {
        assert_eq!(q.cursor.0, [1]);
        assert_eq!(q.window_bytes, 2 << 20);
        self.send(Completion::Resumed(
            t,
            Ok(Resumed {
                branch: q.branch,
                scope: q.scope,
                window_bytes: q.window_bytes,
                from: pos(1),
            }),
        ));
    }
    pub async fn applied(&mut self) {
        let Job::Applied(cursor) = self.next().await else {
            panic!("applied expected")
        };
        assert_eq!(cursor.0, [1]);
    }
    pub async fn snapshot(&mut self) {
        let p = self.pull().await;
        self.opened(p, version(&[]));
    }
    pub fn opened(&self, p: Pull, version: Version) {
        let subscription = p.subscription;
        let fingerprint = version.fingerprint;
        let begin = Push::SnapshotBegin(SnapshotBegin {
            subscription,
            message: p.message,
            version,
        });
        let staged = begin.staged_bytes();
        let at = pos(*self.tip.borrow());
        let end = Push::SnapshotEnd(SnapshotEnd {
            subscription,
            message: p.message + 1,
            parts: 0,
            bytes: staged,
            cursor: Bytes(vec![at.number as u8]),
            fingerprint,
        });
        self.send(Completion::Pages(
            subscription,
            vec![
                page(
                    begin,
                    Cursor::Snapshot {
                        at,
                        next: SnapshotNext::End,
                        part: 0,
                        staged,
                    },
                    None,
                ),
                page(
                    end,
                    Cursor::Live {
                        at,
                        change: 0,
                        scalars: 0,
                        part: 0,
                        staged: 0,
                    },
                    Some(at.number),
                ),
            ],
        ));
    }
}
