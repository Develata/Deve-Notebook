//! What the suites of the CLI's writes and its journal share.

use super::{
    Fixture, WAIT,
    cli::{Stream, ask, root, said},
    deve,
    host::{grant::AUTHOR, run, run_within, signal},
    private,
    reads::Peer,
    relay::{Fate, Seen, behind, method},
    streams::read_text,
    until,
};
use deve_app::{
    cli,
    journal::{Action, EntryId, Journal, Target, TargetKind, Want},
    steps,
};
use deve_ledger::store::codec::RequestKey;
use deve_local::state::{self, StateRoot};
use deve_model::{
    BranchId, Frontier, IntentId, NodeId, NodeKind, SignerKey,
    json::Encode,
    request::{Command, CommandBase, RequestV1},
    wire::{self, At, Call, Reply, StatusOutcome, TreeList},
};
use deve_protocol::client::Response;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::Path,
    process::Command as Process,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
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
    heard(exit, &out)
}

/// The same for a command that ran elsewhere.
pub fn heard(exit: i32, out: &str) -> Told {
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
    let names = match fs::read_dir(root(f).join(directory)) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Vec::new(),
        names => names.unwrap(),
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
            let method = method(text);
            if method == "hello" {
                return Fate::Pass;
            }
            if arm.load(Ordering::SeqCst) && !cut.load(Ordering::SeqCst) && method == word {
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

    pub fn nth(f: &mut Fixture, word: &'static str, mut n: usize) -> Self {
        Self::at(f, move |method| {
            n -= usize::from(method == word);
            n == 0
        })
    }

    /// At the first message of a method after so many of another.
    pub fn after(f: &mut Fixture, word: &'static str, mut n: usize, next: &'static str) -> Self {
        Self::at(f, move |method| {
            let is_next = n == 0 && method == next;
            n = n.saturating_sub(usize::from(method == word));
            is_next
        })
    }

    fn at(f: &mut Fixture, which: impl FnMut(&str) -> bool + Send + 'static) -> Self {
        let (here, arrived) = mpsc::channel();
        let (open, opened) = mpsc::channel::<()>();
        let kept = Mutex::new(Some((which, opened)));
        let (front, seen) = behind(f, move |text| {
            let mut kept = kept.lock().unwrap();
            let is_it = kept.as_mut().is_some_and(|(which, _)| which(&method(text)));
            let taken = if is_it { kept.take() } else { None };
            // Whatever comes meanwhile passes.
            drop(kept);
            if let Some((_, opened)) = taken {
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

/// End the host that a command of the CLI started, and wait until it is gone.
pub async fn end_host(f: &Fixture) {
    let stream = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
    let pid = stream.peer_cred().unwrap().pid().unwrap();
    drop(stream);
    signal(pid, libc::SIGTERM);
    until(Instant::now() + WAIT, || {
        // One that a command inside this process started is this process's own to wait for.
        // SAFETY: waitpid takes no pointer here, and asks for this one process.
        #[allow(unsafe_code)]
        let waited = unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
        waited == pid || ended(pid)
    });
}

/// Whether a process that the test cannot wait for has ended. Its ID is free once its parent
/// took its exit status. An orphan's parent is the system's first process, and in a container
/// that may be one that never does. Then the process stays as a zombie, which Linux tells.
pub fn ended(pid: i32) -> bool {
    // SAFETY: signal 0 only probes whether the process exists.
    #[allow(unsafe_code)]
    let gone = unsafe { libc::kill(pid, 0) } != 0;
    gone || fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        // After the name, which may hold anything: the state is the third field, and the
        // number of threads the 20th (proc_pid_stat(5)). The first thread can be a zombie
        // while another one still holds the files and their locks.
        let (_, after) = stat.rsplit_once(") ").expect("the name");
        let fields: Vec<_> = after.split(' ').collect();
        fields[0] == "Z" && fields[17] == "1"
    })
}

/// `run`, with the CLI built before its clock starts.
pub fn with_cli(test: impl Future<Output = ()>) {
    deve();
    run(test);
}

/// The same for a test that repeats a command at each of its steps.
pub fn with_cli_within(limit: Duration, test: impl Future<Output = ()>) {
    deve();
    run_within(limit, test);
}

/// The writes that reached the relay, by their request IDs.
pub fn sent(seen: &Seen) -> Vec<String> {
    let id = |call: &Value| call["params"]["request_id"].as_str().unwrap().to_owned();
    seen.calls()
        .iter()
        .filter(|call| is_write(call))
        .map(id)
        .collect()
}

/// A write is the one call with a digest that asks for nothing.
fn is_write(call: &Value) -> bool {
    let method = call["method"].as_str().unwrap();
    !method.starts_with("request.") && call["params"].get("digest").is_some()
}

/// Which request each message is about, with its method: `status`, `write`, or the method
/// itself.
pub fn about(seen: &Seen) -> Vec<(String, String)> {
    let one = |call: &Value| {
        let id = call["params"]["request_id"].as_str()?.to_owned();
        let method = match call["method"].as_str().unwrap() {
            "request.status" => "status",
            _ if is_write(call) => "write",
            other => other,
        };
        Some((method.to_owned(), id))
    };
    seen.calls().iter().filter_map(one).collect()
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
    leave_of(f, f.key(), action, request_id, created, request)
}

/// The same for an entry of another key than the device's.
pub fn leave_of(
    f: &Fixture,
    creating_key: SignerKey,
    action: &Action,
    request_id: u8,
    created: Option<u64>,
    request: Vec<u8>,
) -> String {
    let root = StateRoot::open(&state::root(&root(f)).unwrap()).unwrap();
    let mut journal = Journal::open(&root).unwrap();
    let key = RequestKey {
        creating_key,
        request_id: [request_id; 16],
    };
    let mut work = journal.publish(action, key, created, request).unwrap();
    assert!(matches!(work.run().unwrap(), Want::Send(_)));
    EntryId(key).to_string()
}

/// An entry as `request list` has it. `more`: what stands beside its name, its method and its
/// state, or in their place. A `null` takes a member away.
pub fn in_list(entry: &str, state: &str, more: Value) -> Value {
    let mut row = json!({
        "creating_key": entry[..64],
        "request_id": entry[65..],
        "method": "doc.create",
        "state": state,
    });
    let members = row.as_object_mut().unwrap();
    members.extend(more.as_object().unwrap().clone());
    members.retain(|_, value| !value.is_null());
    row
}

/// An entry as `request resend` has it once its result is given.
pub fn settled(entry: &str) -> Value {
    let clear = format!("deve request abandon {entry}");
    json!({"id": entry, "state": "settled", "clear": clear})
}

/// One that stays for another reason, and what `request abandon` says of any.
pub fn is(entry: &str, state: &str) -> Value {
    json!({"id": entry, "state": state})
}

/// The whole table of a command on the journal: nothing else is in it.
pub fn table(rows: impl IntoIterator<Item = Value>) -> Value {
    json!({"entries": rows.into_iter().collect::<Vec<_>>()})
}

/// The same for `request list`, where nobody left a file of another kind.
pub fn list(rows: impl IntoIterator<Item = Value>) -> Value {
    let mut table = table(rows);
    table["unknown_files"] = json!([]);
    table
}

/// The root's version, with an intent of its own.
pub fn base(intent: u8) -> CommandBase {
    CommandBase {
        branch: BranchId::MAIN,
        base: Frontier::root(),
        intent: IntentId([intent; 16]),
    }
}

/// Leave a create of a document that was never sent.
pub fn create_left(f: &Fixture, number: u8, name: &str, created: Option<u64>) -> String {
    let create = Command::DocCreate {
        parent: NodeId::ROOT,
        base: base(number),
        name,
    };
    let parent = Target {
        kind: TargetKind::Parent,
        id: NodeId::ROOT.0.to_vec(),
    };
    let input = format!("/{name}");
    let action = action(f, "doc.create", Some(parent), Some(&input));
    leave(f, &action, number, created, request(f, create))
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
    inside_to(command, usize::MAX, observer)
}

/// The same with a standard output that fails for good after this many calls. Each line of
/// it for programs is one write and one flush, and so is a receipt for people.
pub fn inside_to(
    command: &Process,
    calls: usize,
    observer: impl Fn(&str) + Send + 'static,
) -> thread::JoinHandle<(i32, String)> {
    let args: Vec<_> = command.get_args().map(Into::into).collect();
    let json = command.get_args().any(|arg| arg == "--json");
    thread::spawn(move || {
        steps::observe(observer);
        let (out, err) = (Stream::default(), Stream::default());
        let exit = cli::run(cli::Env {
            args,
            exe: Ok(deve().to_owned()),
            out: Box::new(Breaks(calls, out.clone())),
            err: Box::new(err.clone()),
            ..cli::Env::product()
        });
        let err = err.0.take();
        assert!(err.is_empty() || !json, "nothing goes to standard error");
        (exit.into(), String::from_utf8(out.0.take()).unwrap())
    })
}

struct Breaks(usize, Stream);

impl Breaks {
    fn call(&mut self) -> io::Result<()> {
        self.0 = self.0.checked_sub(1).ok_or(ErrorKind::BrokenPipe)?;
        Ok(())
    }
}

impl Write for Breaks {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.call()?;
        self.1.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.call()
    }
}

/// What names a request among what a receipt or a last line has of one.
pub fn names(request: &Value) -> Value {
    let mut names = request.clone();
    names.as_object_mut().unwrap().remove("intent");
    names
}

/// The same of an entry in the journal.
pub fn request_of(f: &Fixture, entry: &str) -> Value {
    let root = StateRoot::open(&state::root(&root(f)).unwrap()).unwrap();
    let journal = Journal::open(&root).unwrap();
    let mut entries = journal.look().unwrap().entries.into_iter();
    let listed = entries.find(|listed| listed.id.to_string() == entry);
    let head = listed.expect("an entry").head.expect("a whole head");
    let json = |value: String| -> Value { serde_json::from_str(&value).unwrap() };
    serde_json::json!({
        "creating_key": json(head.key.creating_key.to_json()),
        "request_id": entry[65..],
        "digest": json(head.digest.to_json()),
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
