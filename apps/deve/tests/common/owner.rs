//! What the suites of the root key share. Every key and passphrase here is a public one that
//! only the tests have.

use super::{
    Fixture, WAIT,
    cli::{at_terminal, in_places, root, said, terminal},
    host::grant::{grant_op, signed},
    killed::killed_with,
    reads::Peer,
    writes::{Told, end_host, files, heard},
};
use deve_app::{
    identity_store::Entry, paper_card::PaperCard, root_file, root_payload::RootPayload,
};
use deve_ledger::store::{ReceiptState, Settlement, codec::RequestKey};
use deve_local::state;
use deve_model::{
    Op, OpId, RepoId, SignerKey,
    json::Encode,
    request::{RequestV1, record_checksum},
    wire::{self, At, Call, EntrySubmit, Frames, GrantPayload, IdentityGrants, Reply},
};
use deve_protocol::client::{Client, Response};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    thread,
    time::Duration,
};

/// A hang guard for a whole test whose commands derive the root file's key, once for each
/// step at which they are killed: production scrypt, and many of them at once.
pub const LONG: Duration = Duration::from_secs(300);

pub const PASS: &str = "public-cli-owner-test";

/// The root key of the fixture's own repository.
pub fn payload() -> RootPayload {
    RootPayload::from_seed(&[9; 32], [2; 16])
}

/// Where these tests keep their root file: beside the store, and beside the state root.
pub fn root_path(f: &Fixture) -> PathBuf {
    f.base.path().join("root.age")
}

/// A root file of the fixture's own repository, so that its hosts serve what `init` makes.
pub fn seal_root(f: &Fixture) {
    let passphrase = PASS.to_owned().into();
    root_file::seal(&root_path(f), &payload().encode(), passphrase).unwrap();
}

/// A command with the root file, in the places of `f`. No `--repo`: that is the
/// configuration's to say.
pub fn owner(f: &Fixture, words: &[&str], args: &[&str]) -> Command {
    let mut command = in_places(f, &root(f), words, args);
    command.arg("--store").arg(&f.store);
    if words != ["root", "drill"] {
        command.arg("--root").arg(root_path(f));
    }
    command
}

/// The configuration of the store of `f`.
pub fn configuration(f: &Fixture) -> PathBuf {
    state::configuration(&root(f), &state::instance(&f.store).unwrap())
}

/// Give the child `file` as its descriptor `number`.
pub fn inherits(command: &mut Command, number: i32, file: impl AsRawFd + Send + Sync + 'static) {
    // SAFETY: dup2 is async-signal-safe and acts on the child alone. The closure keeps the
    // descriptor open.
    #[allow(unsafe_code)]
    unsafe {
        command.pre_exec(move || match libc::dup2(file.as_raw_fd(), number) {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
}

/// A pipe that already holds `text`, and ends after it.
pub fn holding(text: &str) -> io::PipeReader {
    let (read, mut write) = io::pipe().unwrap();
    write.write_all(text.as_bytes()).unwrap();
    read
}

/// Let the command read the tests' passphrase from its descriptor 100.
pub fn with_passphrase(command: &mut Command) {
    inherits(command, 100, holding(&format!("{PASS}\n")));
    command.args(["--passphrase-fd", "100"]);
}

/// Let the command write the card to its descriptor 101. What it wrote is there once every
/// process that has the other end is gone.
pub fn with_card(command: &mut Command) -> mpsc::Receiver<String> {
    let (mut read, write) = io::pipe().unwrap();
    inherits(command, 101, write);
    command.args(["--card-fd", "101"]);
    let (send, card) = mpsc::channel();
    thread::spawn(move || {
        let mut text = String::new();
        read.read_to_string(&mut text).unwrap();
        let _ = send.send(text);
    });
    card
}

/// `deve init` as a script runs it, without a terminal.
pub fn scripted(f: &Fixture, args: &[&str]) -> (Command, mpsc::Receiver<String>) {
    let mut command = owner(f, &["init"], args);
    at_terminal(&mut command, None);
    with_passphrase(&mut command);
    let card = with_card(&mut command);
    (command, card)
}

/// What a `--json` command says, however it ends.
pub fn tells(mut command: Command) -> Told {
    command.arg("--json");
    let (exit, out, err) = said(command);
    assert_eq!(err, "", "nothing goes to standard error");
    heard(exit, &out)
}

/// `init`, whose user takes the card.
pub fn initialize(f: &Fixture, args: &[&str]) -> Told {
    let (command, card) = scripted(f, args);
    let told = tells(command);
    drop(card);
    told
}

/// A repository that `init` made, whose host is gone, and the result of that `init`.
pub async fn founded() -> (Fixture, Value) {
    let f = Fixture::empty();
    seal_root(&f);
    let told = initialize(&f, &[]);
    assert_eq!(told.exit, 0, "{told:?}");
    end_host(&f).await;
    (f, told.last["result"].clone())
}

/// `grant` or `revoke`, as a script runs it.
pub fn signs(f: &Fixture, words: &[&str], args: &[&str]) -> Told {
    let mut command = owner(f, words, args);
    with_passphrase(&mut command);
    tells(command)
}

/// The same in a process that ends at one of its steps. Gives the step, or its exit code.
/// Its standard output is in the file `out`.
pub fn killed_signing(
    f: &Fixture,
    words: &[&str],
    args: &[&str],
    stop: impl ToString,
) -> Result<String, u8> {
    let mut line = owner(f, words, args);
    line.args(["--json", "--passphrase-fd", "100"]);
    let (mark, out) = (f.base.path().join("mark"), f.base.path().join("out"));
    let _ = fs::remove_file(&mark);
    killed_with(&line, stop, &mark, &out, |child| {
        inherits(child, 100, holding(PASS));
    })
}

/// The entries in the journal, beside what a killed publisher left there.
pub fn waiting(f: &Fixture) -> Vec<String> {
    let names = files(f, "journal").into_iter();
    names
        .filter_map(|name| name.strip_suffix(".req").map(str::to_owned))
        .collect()
}

/// A device key of its own, and what a line says for it.
pub fn device(number: u8) -> (SignerKey, String) {
    let key = deve_ledger::public_key(&[number; 32]);
    (key, id(key))
}

/// A value as programs get it, without its quotes.
pub fn id(value: impl Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
}

/// What the ledger says of a device, by a raw client: its grants, and what revokes each.
pub async fn rights(f: &Fixture, device: SignerKey) -> BTreeMap<OpId, Vec<OpId>> {
    let mut peer = peer(f).await;
    let mut rights = BTreeMap::<_, Vec<_>>::new();
    let mut page = None;
    let mut seen = HashSet::new();
    loop {
        let call = Call::IdentityGrants(IdentityGrants {
            at: At::Tip,
            grantee: Some(device),
            page: page.clone(),
        });
        let Response::Result(Reply::IdentityGrants(answer)) = peer.call(&call).await.unwrap()
        else {
            panic!("expected grants")
        };
        for row in &answer.rows {
            match &row.payload {
                GrantPayload::Grant(_) => {
                    rights.entry(row.op_id).or_default();
                }
                GrantPayload::Revocation(of) => {
                    rights.entry(of.grant).or_default().push(row.op_id);
                }
            }
        }
        let Some(next) = answer.next.clone() else {
            return rights;
        };
        assert!(seen.insert(next.to_json()), "the same page twice");
        page = Some(next);
    }
}

/// The grants of a device that nothing revokes.
pub async fn live(f: &Fixture, device: SignerKey) -> Vec<OpId> {
    let rights = rights(f, device).await.into_iter();
    rights
        .filter_map(|(grant, revoked)| revoked.is_empty().then_some(grant))
        .collect()
}

/// A raw client of whichever host serves `f`.
pub async fn peer(f: &Fixture) -> Peer {
    let io = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
    let limits = deve_protocol::limits::HostLimits::default();
    let mut peer = Peer::connect(io, &limits, f.repo, f.instance())
        .await
        .unwrap();
    peer.call(&super::host::hello(f.repo, f.instance()))
        .await
        .unwrap();
    peer
}

/// Every operation of a ledger that no host holds.
pub fn ledger(f: &Fixture) -> BTreeMap<OpId, Op> {
    let store = f.open();
    let read = store.test_read().unwrap();
    let ops = read.ops().unwrap().into_iter();
    let ops = ops
        .map(|(id, _)| (id, read.op(&id).unwrap().unwrap()))
        .collect();
    drop(read);
    store.close().unwrap();
    ops
}

/// `init --recover-rejected`.
pub fn recover_rejected(f: &Fixture) -> Command {
    let mut command = owner(f, &["init"], &["--recover-rejected"]);
    with_passphrase(&mut command);
    command
}

/// Freeze the first request, and send nothing: the card is refused.
pub fn frozen(f: &Fixture) {
    let mut command = owner(f, &["init"], &[]);
    at_terminal(&mut command, None);
    with_passphrase(&mut command);
    // Nobody reads this pipe, so the write fails.
    let (read, write) = io::pipe().unwrap();
    drop(read);
    inherits(&mut command, 101, write);
    command.args(["--card-fd", "101"]);
    let told = tells(command);
    assert_eq!((told.exit, told.code()), (1, "CardRefused"), "{told:?}");
}

/// Run a command at a terminal whose user is `answers`. It gets what the terminal showed
/// since its last answer, and answers if that is a question. Gives what the command says as
/// [`said`] does, and all that the terminal showed.
pub fn converse(
    mut command: Command,
    mut answers: impl FnMut(&str) -> Option<String> + Send + 'static,
) -> ((i32, String, String), String) {
    let (mut user, program) = terminal();
    at_terminal(&mut command, Some(&program));
    let (send, shown) = mpsc::channel();
    thread::spawn(move || {
        let (mut bytes, mut all, mut from) = ([0; 1024], Vec::new(), 0);
        while let Ok(count @ 1..) = user.read(&mut bytes) {
            all.extend_from_slice(&bytes[..count]);
            if let Some(answer) = answers(&String::from_utf8_lossy(&all[from..])) {
                from = all.len();
                user.write_all(answer.as_bytes()).unwrap();
            }
        }
        let _ = send.send(String::from_utf8_lossy(&all).into_owned());
    });
    let said = said(command);
    // The end of the terminal ends the reader.
    drop(program);
    (said, shown.recv_timeout(WAIT).unwrap())
}

/// A user who answers these questions in this order, each by the end of its text.
pub fn script(
    lines: impl IntoIterator<Item = (&'static str, String)>,
) -> impl FnMut(&str) -> Option<String> + Send {
    let mut lines: std::collections::VecDeque<_> = lines.into_iter().collect();
    move |shown| {
        let (question, _) = lines.front()?;
        if !shown.ends_with(question) {
            return None;
        }
        lines.pop_front().map(|(_, answer)| format!("{answer}\n"))
    }
}

/// The last words of each question about the root key.
pub mod asks {
    pub const OLD: &str = "age: ";
    pub const NEW: &str = "that file: ";
    pub const AGAIN: &str = "once more: ";
    pub const WRITTEN: &str = "once you have: ";
    pub const CHECK: &str = "skips this: ";
    pub const VERSION: &str = "version: ";
    pub const WORDS: &str = "on several: ";
    pub const NONCE: &str = "nonce: ";
    pub const REPO: &str = "repository: ";
}

/// A card as a person has it on paper.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Paper {
    pub version: String,
    pub words: String,
    pub nonce: String,
    pub repo: String,
}

/// Four digits at a time, as they are read aloud.
pub fn grouped(digits: &str) -> String {
    let groups: Vec<_> = (0..digits.len())
        .step_by(4)
        .map(|at| &digits[at..at + 4])
        .collect();
    groups.join(" ")
}

impl Paper {
    pub fn of(root: &RootPayload) -> Self {
        let card = PaperCard::encode(root);
        Self {
            version: card.version.to_string(),
            words: card.words.to_string(),
            nonce: grouped(&card.nonce),
            repo: grouped(&card.repo),
        }
    }

    /// Copy it from what was shown. The numbers say where a word belongs.
    pub fn copied(shown: &str) -> Self {
        let after = |start: &str| {
            let at = shown.rfind(start).unwrap_or_else(|| panic!("{shown}"));
            shown[at + start.len()..].lines().next().unwrap().trim()
        };
        let from = shown.rfind("recovery card, version").unwrap();
        let end = shown.rfind("nonce  ").unwrap();
        let body = shown[from..end].split_once('\n').unwrap().1;
        let mut words = BTreeMap::new();
        let mut parts = body.split_whitespace();
        while let (Some(n), Some(word)) = (parts.next(), parts.next()) {
            assert_eq!(words.insert(n.parse::<u32>().unwrap(), word), None);
        }
        assert!(words.keys().copied().eq(1..=24), "{shown}");
        Self {
            version: after("recovery card, version ").to_owned(),
            words: words.into_values().collect::<Vec<_>>().join(" "),
            nonce: after("nonce  ").to_owned(),
            repo: after("repository  ").to_owned(),
        }
    }

    /// What its owner answers when it is asked for.
    pub fn typed(&self) -> [(&'static str, String); 4] {
        [
            (asks::VERSION, self.version.clone()),
            (asks::WORDS, self.words.clone()),
            (asks::NONCE, self.nonce.clone()),
            (asks::REPO, self.repo.clone()),
        ]
    }
}

/// Have the ledger's record of the active first request say that it was rejected, as no host
/// is known to do: the real one is told of a frame that is none.
pub fn reject(f: &Fixture, record: &str) {
    let entry = frozen_entry(&fs::read(configuration(f).join(record)).unwrap());
    let key = RequestKey {
        creating_key: entry.creating_key,
        request_id: entry.request_id,
    };
    reject_request(f, key, entry.digest);
}

/// Commit an entry of the root key without the CLI. No host runs.
pub fn commit(f: &Fixture, request_id: [u8; 16], frames: &[&[u8]]) {
    let key = RequestKey {
        creating_key: f.key(),
        request_id,
    };
    let digest = RequestV1::signed_entry(f.repo, frames).unwrap().digest();
    let mut store = f.open();
    let settled = store.settle_entry(key, f.repo, digest, frames, &|| Some(1));
    assert!(matches!(settled.unwrap(), Settlement::Receipt(_)));
    store.close().unwrap();
}

/// The same of any signed entry that no host was sent.
pub fn reject_request(f: &Fixture, key: RequestKey, digest: [u8; 32]) {
    let (mut store, clock) = (f.open(), &|| Some(1));
    let settled = store.settle_signed_entry(key, f.repo, digest, &[b"bad frame"], clock);
    assert!(matches!(
        settled.unwrap(),
        Settlement::Receipt(receipt) if matches!(receipt.state, ReceiptState::Rejected { .. })
    ));
    store.close().unwrap();
}

/// The entry in the file of a first request, as a client would submit it. This reads the
/// format on its own.
pub fn frozen_entry(record: &[u8]) -> EntrySubmit {
    // Version, pin, instance, key, request, digest, entry, checksum. Version 2 has its number
    // and the digest of the file before it after the version.
    let (fields, checksum) = record.split_last_chunk::<32>().unwrap();
    assert_eq!(&<[u8; 32]>::from(Sha256::digest(fields)), checksum);
    let mut rest = match fields[..2] {
        [0, 1] => &fields[2..],
        [0, 2] => &fields[38..],
        _ => panic!("another version"),
    };
    let mut take = |n: usize| {
        let (head, tail) = rest.split_at(n);
        rest = tail;
        head
    };
    let length = |b: &[u8]| u32::from_be_bytes(b.try_into().unwrap()) as usize;
    let repo = RepoId(take(32).try_into().unwrap());
    let instance = length(take(4));
    take(instance);
    let creating_key = SignerKey(take(32).try_into().unwrap());
    let request_id = take(16).try_into().unwrap();
    let digest = take(32).try_into().unwrap();
    let entry = length(take(4));
    let mut frames = Vec::new();
    wire::decode_assembled(take(entry), false, &mut frames).unwrap();
    EntrySubmit {
        repo,
        creating_key,
        request_id,
        digest,
        frames: Frames::new(frames).unwrap(),
    }
}

/// A record that is sound in structure, with a grant that the root key of [`payload`] signed.
/// It fails the full check if that is not the repository's, or by what `change` does.
pub fn forged_record(store: &Path, pin: RepoId, change: impl FnOnce(&mut Op)) -> Vec<u8> {
    let creating_key = deve_ledger::public_key(&[9; 32]);
    let key = RequestKey {
        creating_key,
        request_id: [1; 16],
    };
    let mut op = grant_op(pin, creating_key, 1, Default::default());
    change(&mut op);
    let entry = Entry::new(pin, key, vec![signed(&op)]).unwrap();
    let blob = |bytes: &mut Vec<u8>, value: &[u8]| {
        bytes.extend_from_slice(&u32::try_from(value.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(value);
    };
    let instance = store.canonicalize().unwrap();
    let mut bytes = 1u16.to_be_bytes().to_vec();
    bytes.extend_from_slice(&pin.0);
    blob(&mut bytes, instance.to_str().unwrap().as_bytes());
    bytes.extend_from_slice(&key.creating_key.0);
    bytes.extend_from_slice(&key.request_id);
    bytes.extend_from_slice(&entry.digest());
    blob(&mut bytes, &entry.encode());
    let checksum = record_checksum(&bytes);
    bytes.extend_from_slice(&checksum);
    bytes
}

/// The grants of the repository, as its host lists them.
pub async fn grant_rows(client: &mut Client<tokio::net::UnixStream>) -> Vec<OpId> {
    let call = Call::IdentityGrants(IdentityGrants {
        at: At::Tip,
        grantee: None,
        page: None,
    });
    match client.call(&call).await.unwrap() {
        Response::Result(Reply::IdentityGrants(answer)) => {
            assert_eq!(answer.next, None);
            answer.rows.iter().map(|row| row.op_id).collect()
        }
        other => panic!("expected grants, got {other:?}"),
    }
}
