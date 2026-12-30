//! A shell with no host launch. Each connect needs a permit so the test
//! can replace a dead host or fill its slots before allowing recovery.
use super::*;
use crate::common::host::hello;
use deve_client::{Address, Attempt, Client, ConnectError, Document, Files, client};
use deve_editor::{Access, Changes, Editor, HostEvent, Pos, Request, Selection};
use deve_protocol::{client::Failure, limits::HostLimits, transport::Error as Transport};
use std::{path::Path, sync::Arc};
use tokio::{
    net::UnixStream,
    sync::{Semaphore, watch},
    task::JoinHandle,
};

pub fn address(doc: OpId) -> Address {
    Address {
        branch: BranchId::MAIN,
        doc: node(doc),
    }
}

pub async fn make_doc(f: &Fixture, p: &mut Peer, initial: &'static str) -> OpId {
    let doc = make(f, p, 1, NodeKind::Doc, NodeId::ROOT, "one.md", &[]).await;
    if !initial.is_empty() {
        splice(f, p, 2, node(doc), doc, (0, 0), initial).await;
    }
    doc
}

pub async fn dial(
    addr: std::path::PathBuf,
    repo: deve_model::RepoId,
    store: Bytes,
) -> Result<Peer, ConnectError> {
    let socket = UnixStream::connect(&addr).await.unwrap();
    match Peer::connect(socket, &HostLimits::default(), repo, store.clone()).await {
        Ok(mut c) => {
            assert!(matches!(
                c.call(&hello(repo, store)).await.unwrap(),
                Response::Result(Reply::Hello(_))
            ));
            Ok(c)
        }
        Err(Failure::Transport(Transport::Busy)) => Err(ConnectError::Later("Busy".into())),
        Err(e) => panic!("unexpected handshake failure {e:?}"),
    }
}

pub struct Shell {
    pub files: Files,
    pub client: Client,
    driver: JoinHandle<()>,
    permits: Arc<Semaphore>,
    attempts: watch::Receiver<usize>,
}

impl Shell {
    pub fn new(f: &Fixture) -> Self {
        Self::at(f, f.base.path().join("client"))
    }

    pub fn at(f: &Fixture, home: impl AsRef<Path>) -> Self {
        Self::connect(f.repo, f.instance(), f.socket(), home)
    }

    pub fn connect(
        repo: deve_model::RepoId,
        store: Bytes,
        addr: std::path::PathBuf,
        home: impl AsRef<Path>,
    ) -> Self {
        let files = Files::open(home).unwrap();
        let (client, driver) = client(repo, store, files.clone()).unwrap();
        let permits = Arc::new(Semaphore::new(1));
        let gate = permits.clone();
        let (tries, attempts) = watch::channel(0);
        let driver = tokio::spawn(driver.run(move |repo, store| {
            let (addr, gate) = (addr.clone(), gate.clone());
            tries.send_modify(|n| {
                *n += 1;
                assert!(*n <= 20, "connection loop");
            });
            async move {
                gate.acquire().await.unwrap().forget();
                let result = dial(addr, repo, store).await;
                Attempt {
                    damaged: false,
                    result,
                }
            }
        }));
        Self {
            files,
            client,
            driver,
            permits,
            attempts,
        }
    }

    pub fn allow(&self, n: usize) {
        self.permits.add_permits(n);
    }

    pub fn attempts(&self) -> usize {
        *self.attempts.borrow()
    }

    pub async fn attempting(&self, attempt: usize) {
        let mut count = self.attempts.clone();
        let n = tokio::time::timeout(common::WAIT, count.wait_for(|n| *n >= attempt))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(*n, attempt);
    }

    pub async fn ended(self, expected: usize) {
        tokio::time::timeout(common::WAIT, self.driver)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(*self.attempts.borrow(), expected);
    }

    pub async fn open(&self, doc: OpId, max: usize, backups: bool) -> Window {
        let mut port = self.client.open(address(doc), backups).unwrap();
        let mut start = port.start().await.unwrap();
        start.max_edit = max;
        assert_eq!(start.access, Access::ReadWrite);
        let mut editor = Editor::open(start, 0).unwrap();
        editor.select(0, Selection::caret(Pos(editor.view().len())));
        let mut window = Window {
            port,
            editor,
            backups,
            now: 0,
        };
        window.flush();
        window
    }

    pub async fn stop(self) {
        self.client.shutdown();
        self.driver.await.unwrap();
    }
}

pub struct Window {
    pub port: Document,
    pub editor: Editor,
    pub now: u64,
    backups: bool,
}

impl Window {
    pub fn send(&mut self, requests: Vec<Request>) {
        for request in requests {
            self.port.send(request).unwrap();
        }
    }

    pub fn flush(&mut self) {
        let requests = self.editor.requests();
        self.send(requests);
    }

    pub fn type_step(&mut self, text: &str) {
        self.editor.insert(self.now, text).unwrap();
        self.editor.end_step(self.now);
        self.flush();
    }

    /// Typed, and its batch is still open. The clock of a test stands, so
    /// only a pause closes the batch, and nothing of it leaves before.
    pub fn type_open(&mut self, text: &str) {
        self.editor.insert(self.now, text).unwrap();
    }

    pub fn view(&self) -> String {
        self.editor.view().to_string()
    }

    pub async fn take(&mut self) -> (HostEvent, Changes) {
        let event = tokio::time::timeout(common::WAIT, self.port.next())
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "no event for {:?}, access {:?}",
                    self.view().chars().take(48).collect::<String>(),
                    self.editor.access()
                )
            })
            .expect("event before end");
        let changes = self.editor.take(self.now, event.clone());
        (event, changes)
    }

    pub async fn next(&mut self) -> (HostEvent, Changes) {
        let result = self.take().await;
        self.flush();
        result
    }

    pub async fn until(&mut self, condition: impl Fn(&Editor) -> bool) {
        for _ in 0..64 {
            if condition(&self.editor) {
                return;
            }
            assert_eq!(self.editor.closed(), None);
            self.next().await;
        }
        panic!("too many events");
    }

    pub async fn settled(&mut self, text: &str) {
        self.until(|e| {
            e.access() == &Access::ReadWrite
                && e.pending().next().is_none()
                && e.confirmed().text().to_string() == text
        })
        .await;
        assert_eq!(self.editor.closed(), None);
        assert_eq!(self.view(), text);
        let (base, head) = self.editor.revisions();
        assert_eq!(base, head);
    }

    pub async fn paused(&mut self) {
        self.until(|e| matches!(e.access(), Access::Paused(_)))
            .await;
    }

    pub async fn close(mut self) {
        self.flush();
        let texts = if self.backups {
            self.editor.backup()
        } else {
            Vec::new()
        };
        self.port.close(texts).await.unwrap();
    }
}

/// Inspect the actual command sent to the relay with the product decoder.
pub fn decode<'a>(raw: &'a str, scratch: &'a mut deve_model::json::Scratch) -> CommandCall<'a> {
    let env = deve_model::json::parse_call(raw).unwrap().unwrap();
    let Call::Command(call) = env
        .method(true)
        .unwrap()
        .decode(Default::default(), scratch)
        .unwrap()
    else {
        panic!("a command")
    };
    call
}

pub async fn receipt(peer: &mut Peer, cmd: &CommandCall<'_>, count: usize) -> Box<Receipt> {
    let StatusOutcome::Receipt(r) = common::host::lookup(peer, cmd.request_id, cmd.digest).await
    else {
        panic!("missing receipt")
    };
    assert_eq!(r.state, ReceiptState::Committed);
    assert_eq!(r.op_count, count as u64);
    assert_eq!(r.ops.len(), count);
    r
}
