//! Requests, entries, and a host made of files, so that it outlives a killed client.

use super::{
    Action, Entry, EntryId, Form, Head, Journal, Patience, Rejection, Reply, Status, Target,
    TargetKind, Want, Work,
    format::Hex,
    step::{Answer, End, Role, Unsendable},
};
use crate::test_support::{forget_synced, is_durable, is_durably_gone};
use deve_ledger::store::codec::{DETAIL_PAGE_BYTES, RequestKey};
use deve_local::state::{StateError, StateRoot};
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId, RepoId, SignerKey,
    request::{Command, CommandBase, EditInput, RequestV1, Splice, request_digest},
};
use std::{
    cell::Cell,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) const REPO: RepoId = RepoId([1; 32]);
pub(super) const STORE: &[u8] = b"/store";
pub(super) const KEY: SignerKey = SignerKey([2; 32]);
const AUTHOR: ActorId = ActorId([4; 32]);

pub(super) fn base() -> CommandBase {
    CommandBase {
        branch: BranchId([0; 16]),
        base: Frontier::root(),
        intent: IntentId([5; 16]),
    }
}

pub(super) fn command() -> Vec<u8> {
    let text = "\u{e9}\n";
    let edit = Command::DocEdit {
        doc: NodeId([3; 32]),
        base: base(),
        merge: false,
        input: EditInput::Splices(vec![Splice {
            pos: 0,
            len: 0,
            text,
        }]),
    };
    let request = RequestV1::command(REPO, AUTHOR, edit);
    request.unwrap().encode()
}

pub(super) fn signed() -> Vec<u8> {
    let frames: [&[u8]; 3] = [b"one", b"", b"one"];
    RequestV1::signed_entry(REPO, &frames).unwrap().encode()
}

/// The request with this number, under the one device's key.
pub(super) fn id(number: u8) -> EntryId {
    EntryId(RequestKey {
        creating_key: KEY,
        request_id: [number; 16],
    })
}

/// An edit of the document `[3; 32]`, named `/a b`.
pub(super) fn edit() -> Action {
    Action {
        repo: REPO,
        instance: STORE.to_vec(),
        method: "doc.edit".to_owned(),
        target: Some(target(TargetKind::Document, 3)),
        input: Some("/a%20b".to_owned()),
    }
}

pub(super) fn target(kind: TargetKind, id: u8) -> Target {
    Target {
        kind,
        id: vec![id; 32],
    }
}

pub(super) fn entry(seq: u64, request: Vec<u8>) -> Entry {
    let action = edit();
    Entry {
        head: Head {
            seq,
            repo: action.repo,
            instance: action.instance,
            method: action.method,
            target: action.target,
            input: action.input,
            key: id(6).0,
            digest: request_digest(&request),
            created: Some(0x693c_0000),
        },
        request,
    }
}

/// A host in a directory. For each request it has a file with its status, and it counts
/// the effects.
pub(super) struct Host {
    directory: PathBuf,
    /// The store it serves.
    pub instance: Vec<u8>,
    /// The keys to which a session can be bound.
    pub keys: Vec<SignerKey>,
    /// Its own key, under which alone it takes a command.
    pub own: SignerKey,
    /// The author of a session under its own key, whose commands alone it takes.
    pub author: Option<ActorId>,
    /// How many of the next answers are lost, after the host did what was asked.
    pub loses: Cell<u32>,
    /// Whether somebody reads the results.
    pub reads: bool,
    /// The fingerprint of its next rejections.
    pub fingerprint: u8,
    /// Whether a rejection's detail is short, and so inline.
    pub inline: bool,
}

const CODE: &str = "InvalidName";

impl Host {
    pub(super) fn new(scratch: &Path) -> Self {
        let directory = scratch.join("host");
        fs::create_dir_all(&directory).unwrap();
        Self {
            directory,
            instance: STORE.to_vec(),
            keys: vec![KEY],
            own: KEY,
            author: Some(AUTHOR),
            loses: Cell::new(0),
            reads: true,
            fingerprint: 9,
            inline: false,
        }
    }

    fn path(&self, id: EntryId) -> PathBuf {
        self.directory.join(id.to_string())
    }

    /// How it judges the next requests.
    pub(super) fn judges(&self, answer: Answer) {
        fs::write(self.directory.join("judgment"), format!("{answer:?}")).unwrap();
    }

    /// Set the status of a request without a send.
    pub(super) fn holds(&self, id: EntryId, answer: Answer) {
        match answer {
            Answer::Unknown | Answer::Stranded | Answer::Unbound => {
                fs::remove_file(self.path(id)).unwrap();
            }
            _ => fs::write(self.path(id), format!("{answer:?}")).unwrap(),
        }
    }

    /// What it holds of a request.
    pub(super) fn holding(&self, id: EntryId) -> Answer {
        match &fs::read_to_string(self.path(id)).unwrap_or_default()[..] {
            "" => Answer::Unknown,
            "Waiting" => Answer::Waiting,
            "Committed" => Answer::Committed,
            "Rejected" => Answer::Rejected,
            "Conflict" => Answer::Conflict,
            other => panic!("{other}"),
        }
    }

    /// The requests that took effect, each as often as it did.
    pub(super) fn effects(&self) -> Vec<String> {
        lines(&self.directory.join("effects"))
    }

    /// The requests that were sent, in order.
    pub(super) fn sends(&self) -> Vec<String> {
        lines(&self.directory.join("sends"))
    }

    pub(super) fn detail(&self) -> Vec<u8> {
        // Two whole pages and a part of one.
        let length = match self.inline {
            true => 5,
            false => DETAIL_PAGE_BYTES * 2 + 77,
        };
        (0..length).map(|n| (n % 251) as u8).collect()
    }

    pub(super) fn rejection(&self) -> Rejection {
        let detail = self.detail();
        Rejection {
            fingerprint: [self.fingerprint; 32],
            code: CODE.to_owned(),
            failing: Some((3, None)),
            detail_tag: 0x0102,
            detail_bytes: detail.len() as u64,
            detail: self.inline.then_some(detail),
        }
    }

    fn status(&self, name: &str) -> Status {
        match name {
            "Waiting" => Status::Waiting,
            "Committed" => Status::Committed,
            "Rejected" => Status::Rejected(self.rejection()),
            "Conflict" => Status::Conflict,
            other => panic!("{other}"),
        }
    }

    fn session(&self, entry: &Entry) -> Result<(), Unsendable> {
        entry.belongs_to(REPO, &self.instance)?;
        match self.keys.contains(&entry.head.key.creating_key) {
            true => Ok(()),
            false => Err(Unsendable::Key),
        }
    }

    fn ask(&self, entry: &Entry) -> Status {
        match fs::read_to_string(self.path(EntryId(entry.head.key))) {
            Ok(status) => self.status(&status),
            Err(_) => self.unknown(entry),
        }
    }

    /// A request that it has no record of. It takes only one that is `Unknown`.
    fn unknown(&self, entry: &Entry) -> Status {
        match entry.form() {
            Form::Command(_) if self.own != entry.head.key.creating_key => Status::Stranded,
            Form::Command(command) if self.author != Some(command.author()) => Status::Unbound,
            _ => Status::Unknown,
        }
    }

    fn send(&self, entry: &Entry) -> Status {
        let id = EntryId(entry.head.key);
        let digest = Hex(&request_digest(&entry.request)).to_string();
        append(&self.directory.join("sends"), &format!("{id} {digest}"));
        if let status @ (Status::Committed | Status::Rejected(_) | Status::Conflict) =
            self.ask(entry)
        {
            return status;
        }
        let judgment = fs::read_to_string(self.directory.join("judgment"));
        let judgment = judgment.unwrap_or_else(|_| "Committed".to_owned());
        if judgment == "Refused" || self.unknown(entry) != Status::Unknown {
            return Status::Refused;
        }
        if judgment == "Committed" {
            append(&self.directory.join("effects"), &id.to_string());
        }
        fs::write(self.path(id), &judgment).unwrap();
        self.status(&judgment)
    }

    fn reply(&self, status: Status) -> Reply {
        match self.loses.get() {
            0 => Reply::Status(status),
            left => {
                self.loses.set(left - 1);
                Reply::Lost
            }
        }
    }

    fn page(&self, number: u64) -> Reply {
        let detail = self.detail();
        let mut pages = detail.chunks(DETAIL_PAGE_BYTES);
        Reply::Page(pages.nth(number as usize).unwrap().to_vec())
    }
}

fn append(path: &Path, line: &str) {
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    // One write, so that two processes do not mix their lines.
    file.write_all(format!("{line}\n").as_bytes()).unwrap();
}

pub(super) fn lines(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

/// Write a file as the journal does, for this user alone.
pub(super) fn write_private(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

/// A scratch directory with a state root, a host, and what was given to users.
pub(super) struct Setup {
    pub path: PathBuf,
    pub root: StateRoot,
    pub host: Host,
    _scratch: Option<tempfile::TempDir>,
}

impl Setup {
    pub(super) fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().to_owned();
        Self {
            _scratch: Some(scratch),
            ..Self::at(&path)
        }
    }

    /// The setup of another process.
    pub(super) fn at(path: &Path) -> Self {
        forget_synced();
        Self {
            path: path.to_owned(),
            root: StateRoot::open(&path.join("root")).unwrap(),
            host: Host::new(path),
            _scratch: None,
        }
    }

    pub(super) fn journal(&self) -> Journal<'_> {
        Journal::open(&self.root).unwrap()
    }

    /// The results that were given, in order.
    pub(super) fn given(&self) -> Vec<String> {
        lines(&self.path.join("given"))
    }

    /// The file names in `journal/` or `rejected/`, sorted.
    pub(super) fn files(&self, directory: &str) -> Vec<String> {
        let Ok(files) = fs::read_dir(self.root.path(directory)) else {
            return Vec::new();
        };
        let mut names: Vec<_> = files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Make an entry for this action and work on it as its maker.
    pub(super) fn make(&self, action: &Action, id: EntryId, request: Vec<u8>) -> End {
        self.try_make(action, id, request).unwrap()
    }

    pub(super) fn try_make(
        &self,
        action: &Action,
        id: EntryId,
        request: Vec<u8>,
    ) -> Result<End, StateError> {
        let mut journal = Journal::open(&self.root)?;
        let mut work = journal.publish(action, id.0, None, request)?;
        self.serve(&mut work, id, true)
    }

    /// Answer what the work wants until it ends. Before each send, each result and the end
    /// it checks what a power loss at that moment would leave. `made`: this thread wrote
    /// the entry.
    fn serve(&self, work: &mut Work<'_>, id: EntryId, made: bool) -> Result<End, StateError> {
        let entry_path = self.root.path("journal").join(format!("{id}.req"));
        // Every way through the work is far shorter than this.
        for _ in 0..100 {
            let reply = match work.run()? {
                Want::Status(entry) => match self.host.session(entry) {
                    Ok(()) => self.host.reply(self.host.ask(entry)),
                    Err(why) => Reply::Unsendable(why),
                },
                Want::Send(entry) => match self.host.session(entry) {
                    Ok(()) => {
                        assert!(is_durable(&self.path, &entry_path, made), "sent too early");
                        self.host.reply(self.host.send(entry))
                    }
                    Err(why) => Reply::Unsendable(why),
                },
                Want::Page {
                    rejection, number, ..
                } => {
                    assert_eq!(rejection, &self.host.rejection());
                    self.host.page(number)
                }
                Want::Give(answer) => {
                    let durable = self.files("rejected").iter().any(|name| {
                        let record = self.root.path("rejected").join(name);
                        name.starts_with(&id.to_string()) && is_durable(&self.path, &record, true)
                    });
                    assert!(durable || answer == Answer::Committed, "given too early");
                    if self.host.reads {
                        append(&self.path.join("given"), &format!("{answer:?}"));
                        Reply::Given
                    } else {
                        Reply::NotGiven
                    }
                }
                Want::End(end) => {
                    if matches!(end, End::Dequeued(_) | End::Removed) {
                        let lasts = is_durably_gone(&entry_path);
                        assert_eq!(lasts, work.unsynced().is_none(), "it may come back");
                    }
                    return Ok(end);
                }
            };
            work.reply(reply)?;
        }
        panic!("the work does not end");
    }

    /// Leave an entry that was never sent, as a maker does that dies before its send.
    pub(super) fn leave(&self, action: &Action, id: EntryId, request: Vec<u8>) {
        let mut journal = self.journal();
        let mut work = journal.publish(action, id.0, None, request).unwrap();
        assert!(matches!(work.run().unwrap(), Want::Send(_)));
    }

    /// Work on an entry in this role, and wait for no lock.
    pub(super) fn work(&self, id: EntryId, role: Role) -> End {
        self.work_until(id, role, Duration::ZERO)
    }

    pub(super) fn work_until(&self, id: EntryId, role: Role, wait: Duration) -> End {
        self.try_work(id, role, wait).unwrap()
    }

    pub(super) fn try_work(
        &self,
        id: EntryId,
        role: Role,
        wait: Duration,
    ) -> Result<End, StateError> {
        // Another process than the maker's. It knows of no fsync but its own.
        forget_synced();
        let root = StateRoot::open(&self.path.join("root")).unwrap();
        let mut journal = Journal::open(&root).unwrap();
        let mut work = journal.work(id, role, Patience::For(wait));
        self.serve(&mut work, id, false)
    }
}
