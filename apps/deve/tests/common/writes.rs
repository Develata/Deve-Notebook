//! What the suites of the CLI's writes and its journal share.

use super::{
    Fixture, WAIT,
    cli::{Stream, ask, root, said},
    deve,
    host::{Host, grant::AUTHOR, run, signal},
    private,
    reads::Peer,
    relay::{Fate, Seen, behind},
    streams::read_text,
    until,
};
use deve_app::{
    cli,
    journal::{Action, EntryId, Journal, Target, Want},
    state::{self, StateRoot},
    steps,
};
use deve_ledger::store::codec::RequestKey;
use deve_model::{
    BranchId, NodeId, NodeKind,
    request::{Command, RequestV1},
    wire::{self, At, Call, Reply, StatusOutcome, TreeList},
};
use deve_protocol::client::Response;
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::Command as Process,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Instant,
};

/// What a `--json` command says, line by line.
#[derive(Debug)]
pub struct Told {
    pub exit: i32,
    /// The receipts it gives.
    pub settled: Vec<Value>,
    /// The last line.
    pub last: Value,
}

impl Told {
    pub fn code(&self) -> &str {
        self.last["error"]["code"].as_str().unwrap_or("")
    }

    /// The notices' entries, by their IDs.
    pub fn named(&self) -> Vec<String> {
        let entries = self.last["notices"]["entries"].as_array();
        let id = |entry: &Value| entry["id"].as_str().unwrap().to_owned();
        entries.into_iter().flatten().map(id).collect()
    }

    /// The one receipt, whose request is the command's own.
    pub fn own(&self) -> &Value {
        assert_eq!(self.settled.len(), 1, "{self:?}");
        let settled = &self.settled[0];
        assert_eq!(settled["recovered"], false, "{self:?}");
        assert_eq!(settled["request"], self.last["request"], "{self:?}");
        settled
    }

    /// The one receipt, of an earlier request.
    pub fn earlier(&self) -> &Value {
        assert_eq!(self.settled.len(), 1, "{self:?}");
        assert_eq!(self.settled[0]["recovered"], true, "{self:?}");
        assert!(self.last.get("request").is_none(), "{self:?}");
        &self.settled[0]
    }
}

pub fn told(mut command: Process) -> Told {
    command.arg("--json");
    let (exit, out, err) = said(command);
    assert_eq!(err, "", "nothing goes to standard error");
    let mut lines: Vec<Value> = out
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("{line}")))
        .collect();
    let last = lines
        .pop()
        .unwrap_or_else(|| panic!("no last line: {exit}"));
    let class = ["done", "refused", "usage", "unsettled"][exit as usize];
    assert_eq!(last["outcome"], class, "{last}");
    let settled = lines
        .into_iter()
        .map(|mut line| {
            assert_eq!(line.as_object().unwrap().len(), 1, "{line}");
            line["settled"].take()
        })
        .collect();
    Told {
        exit,
        settled,
        last,
    }
}

/// `deve WORDS ARGS --json` in the places of `f`.
pub fn tell(f: &Fixture, words: &[&str], args: &[&str]) -> Told {
    told(ask(f, words, args))
}

/// The same for a write that commits, and its receipt.
pub fn commits(f: &Fixture, words: &[&str], args: &[&str]) -> Value {
    let told = tell(f, words, args);
    assert_eq!(told.exit, 0, "{told:?}");
    let settled = told.own();
    assert_eq!(settled["receipt"]["state"], "committed", "{settled}");
    settled.clone()
}

/// The names in a directory of the CLI's state root, in order.
pub fn files(f: &Fixture, directory: &str) -> Vec<String> {
    let Ok(names) = fs::read_dir(root(f).join(directory)) else {
        return Vec::new();
    };
    let mut names: Vec<_> = names
        .map(|name| name.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The IDs of the entries in the journal, which holds nothing else.
pub fn entries(f: &Fixture) -> Vec<String> {
    let id = |name: String| name.strip_suffix(".req").expect("an entry").to_owned();
    files(f, "journal").into_iter().map(id).collect()
}

/// A relay whose switch cuts the host off from the first message with `word` on: its
/// answer is lost, or, if `before`, it does not reach the host. While the host is off,
/// only `hello` is answered.
pub struct Lossy {
    pub front: Fixture,
    pub seen: Seen,
    off: Arc<AtomicBool>,
    armed: Arc<AtomicBool>,
}

impl Lossy {
    pub fn new(f: &mut Fixture, word: &'static str, before: bool) -> Self {
        let (off, armed) = (Arc::<AtomicBool>::default(), Arc::<AtomicBool>::default());
        let (cut, arm) = (off.clone(), armed.clone());
        let (front, seen) = behind(f, move |text| {
            if text.contains("\"hello\"") {
                return Fate::Pass;
            }
            if arm.load(Ordering::SeqCst)
                && !cut.load(Ordering::SeqCst)
                && text.contains(&format!("\"method\":\"{word}\""))
            {
                cut.store(true, Ordering::SeqCst);
                return match before {
                    true => Fate::Cut,
                    false => Fate::Lose,
                };
            }
            match cut.load(Ordering::SeqCst) {
                true => Fate::Cut,
                false => Fate::Pass,
            }
        });
        armed.store(true, Ordering::SeqCst);
        Self {
            front,
            seen,
            off,
            armed,
        }
    }

    /// The host answers again, and goes on doing so.
    pub fn back(&self) {
        self.armed.store(false, Ordering::SeqCst);
        self.off.store(false, Ordering::SeqCst);
    }

    /// The next message with the word is lost again.
    pub fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }
}

/// A relay that keeps the first message with a word until the test opens it. Every other
/// client passes meanwhile.
pub struct Gate {
    pub front: Fixture,
    pub seen: Seen,
    arrived: mpsc::Receiver<()>,
    open: mpsc::Sender<()>,
}

impl Gate {
    /// At the first message of a method.
    pub fn new(f: &mut Fixture, word: &'static str) -> Self {
        Self::nth(f, word, 1)
    }

    pub fn nth(f: &mut Fixture, word: &'static str, n: usize) -> Self {
        let (here, arrived) = mpsc::channel();
        let (open, opened) = mpsc::channel::<()>();
        let kept = Mutex::new((n, opened));
        let (front, seen) = behind(f, move |text| {
            if !text.contains(&format!("\"method\":\"{word}\"")) {
                return Fate::Pass;
            }
            let (left, opened) = &mut *kept.lock().unwrap();
            *left = left.wrapping_sub(1);
            if *left == 0 {
                here.send(()).unwrap();
                // An error is the end of the test.
                let _ = opened.recv();
            }
            Fate::Pass
        });
        Self {
            front,
            seen,
            arrived,
            open,
        }
    }

    /// The message is at the gate.
    pub fn arrived(&self) {
        self.arrived.recv_timeout(WAIT).expect("the message");
    }

    pub fn open(&self) {
        self.open.send(()).unwrap();
    }
}

/// A host that takes whole texts. The product takes none until P6 part 9 has fixed the
/// diff's constants (P7, "What P7 waits for").
pub fn started(f: &Fixture) -> Host<'_> {
    f.start_with(|_, env| {
        env.tune_engine = Some(Box::new(|engine| engine.test_enable_whole_text()));
    })
}

/// End the host that a command of the CLI started, and wait until it is gone.
pub async fn end_host(f: &Fixture) {
    let stream = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
    let pid = stream.peer_cred().unwrap().pid().unwrap();
    drop(stream);
    signal(pid, libc::SIGTERM);
    // It is no child of the test, so its ID is free once it has ended.
    // SAFETY: signal 0 only probes whether the process exists.
    #[allow(unsafe_code)]
    until(Instant::now() + WAIT, || unsafe { libc::kill(pid, 0) } != 0);
}

/// `run`, with the CLI built before its clock starts.
pub fn with_cli(test: impl Future<Output = ()>) {
    deve();
    run(test);
}

/// The writes that reached the relay, by their request IDs.
pub fn sent(seen: &Seen) -> Vec<String> {
    let id = |text: &String| {
        let call: Value = serde_json::from_str(text).unwrap();
        let method = call["method"].as_str().unwrap();
        // A write is the one call with a digest that asks for nothing.
        let write = !method.starts_with("request.") && call["params"].get("digest").is_some();
        write.then(|| call["params"]["request_id"].as_str().unwrap().to_owned())
    };
    seen.messages().iter().filter_map(id).collect()
}

/// What is in a directory, by a raw client.
pub async fn listing(peer: &mut Peer, parent: NodeId) -> Vec<(String, NodeKind, NodeId)> {
    let call = Call::TreeList(TreeList {
        branch: BranchId::MAIN,
        at: At::Tip,
        parent,
        page: None,
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::TreeList(page)) => {
            assert!(page.next.is_none(), "one page is enough for a test");
            page.nodes
                .iter()
                .map(|node| (node.name.to_string(), node.kind, node.id))
                .collect()
        }
        other => panic!("{other:?}"),
    }
}

/// The newest text of a document, by a raw client.
pub async fn text(peer: &mut Peer, doc: NodeId) -> String {
    read_text(peer, doc, At::Tip).await.0.string()
}

/// The ID that a receipt says was created.
pub fn created(settled: &Value) -> NodeId {
    node(&settled["detail"]["node"])
}

pub fn node(id: &Value) -> NodeId {
    let id = id.as_str().unwrap();
    let byte = |n: usize| u8::from_str_radix(&id[2 * n..2 * n + 2], 16).unwrap();
    NodeId(std::array::from_fn(byte))
}

/// An action of the store of `f`, as the CLI names it in the journal.
pub fn action(f: &Fixture, method: &str, target: Option<Target>, input: Option<&str>) -> Action {
    Action {
        repo: f.repo,
        instance: f.instance().0,
        method: method.to_owned(),
        target,
        input: input.map(str::to_owned),
    }
}

/// Leave an entry of this action, as a command does that dies before it sends anything.
/// Gives its ID.
pub fn leave(
    f: &Fixture,
    action: &Action,
    request_id: u8,
    created: Option<u64>,
    request: Vec<u8>,
) -> String {
    let root = StateRoot::open(&state::root(&root(f)).unwrap()).unwrap();
    let mut journal = Journal::open(&root).unwrap();
    let key = RequestKey {
        creating_key: f.key(),
        request_id: [request_id; 16],
    };
    let mut work = journal.publish(action, key, created, request).unwrap();
    assert!(matches!(work.run().unwrap(), Want::Send(_)));
    EntryId(key).to_string()
}

/// The canonical bytes of a command under the fixture's author.
pub fn request(f: &Fixture, command: Command<'_>) -> Vec<u8> {
    RequestV1::command(f.repo, AUTHOR, command)
        .unwrap()
        .encode()
}

/// The same command inside the test's process, on a thread of its own. `observer` sees
/// each step that it takes on its files.
pub fn inside(
    command: &Process,
    observer: impl Fn(&str) + Send + 'static,
) -> thread::JoinHandle<(i32, String)> {
    let args: Vec<_> = command.get_args().map(Into::into).collect();
    thread::spawn(move || {
        steps::observe(observer);
        let (out, err) = (Stream::default(), Stream::default());
        let exit = cli::run(cli::Env {
            args,
            exe: Ok(deve().to_owned()),
            out: Box::new(out.clone()),
            err: Box::new(err.clone()),
            ..cli::Env::product()
        });
        assert!(err.0.take().is_empty());
        (exit.into(), String::from_utf8(out.0.take()).unwrap())
    })
}

/// What the host says of a request, by a raw client.
pub async fn status_of(f: &Fixture, peer: &mut Peer, request: &Value) -> StatusOutcome {
    let bytes = |member: &str| -> Vec<u8> {
        let hex = request[member].as_str().unwrap();
        let byte = |n: usize| u8::from_str_radix(&hex[2 * n..2 * n + 2], 16).unwrap();
        (0..hex.len() / 2).map(byte).collect()
    };
    assert_eq!(bytes("creating_key"), f.key().0);
    let call = Call::RequestStatus(wire::RequestStatus {
        request_id: bytes("request_id").try_into().unwrap(),
        digest: bytes("digest").try_into().unwrap(),
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::RequestStatus(answer)) => answer.outcome,
        other => panic!("{other:?}"),
    }
}

/// A copy of a store that no host holds.
pub fn copy_store(from: &Path, to: &Path) {
    private(to);
    for file in fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
}
