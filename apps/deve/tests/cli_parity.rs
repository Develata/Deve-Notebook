//! P7 part 8 (A4): for one input, the CLI and a raw client make the same request and get the
//! same code. The inputs are S2's shared examples, on the stores that they are made for. The
//! raw client sends an example as it is written, and so says what the CLI has to send.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    cli::{ask, asked, said},
    deve,
    host::{Host, Raw, run_within},
    relay::{Fate, behind},
    writes::copy_store,
};
use deve_app::host::{Config, Env};
use deve_ledger::{Descriptor, Response, State, public_key, store::Options};
use deve_model::{
    OpId,
    json::{self, Encode, Scratch},
    request::{CommandMethod, RequestForm, RequestV1},
    testkit::{Example, Examples, examples},
    wire::{Bytes, Call, Method},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::Duration,
};

/// A hang guard for a test that starts two hosts and a CLI for each example.
const LONG: Duration = Duration::from_secs(600);

const WIRE: &str = include_str!("../../../docs/work/2-p6-wire.md");
const B5: &str = include_str!("../../../docs/research/2026-11-24-b5-vectors/vectors.json");
const P5: &str = include_str!("../../../docs/research/2026-12-15-p5-vectors/vectors.json");

fn hex(value: &Value) -> Vec<u8> {
    let text = value.as_str().unwrap();
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

/// A value as the wire has it, without its quotes.
fn id(value: impl Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
}

/// B5's public seeds, which only tests have.
fn seed(key: &str) -> [u8; 32] {
    let byte = match key {
        "R" => 1,
        "D1" => 2,
        "K" => 3,
        "D2" => 5,
        "D4" => 7,
        other => panic!("{other}"),
    };
    [byte; 32]
}

/// The body of one of the fixtures' ops, and the signature that B5 gives for it.
fn op(name: &str) -> (Vec<u8>, [u8; 64]) {
    let [b5, p5]: [Value; 2] = [B5, P5].map(|text| serde_json::from_str(text).unwrap());
    let op = match &b5["ops"][name] {
        Value::Null => &p5["p5_fixture_ops"][name],
        op => op,
    };
    let body = hex(&op["body"]);
    let signature = match &op["signature"] {
        // P5's own are the root key's, and signed by the tests.
        Value::Null => deve_ledger::sign_op(&seed("R"), &body),
        there => hex(there).try_into().unwrap(),
    };
    (body, signature)
}

/// The shared examples, and their stores as far as one was asked for.
struct Table {
    all: Examples,
    built: RefCell<BTreeMap<String, Fixture>>,
}

impl Table {
    fn new() -> Self {
        Self {
            all: examples(),
            built: RefCell::default(),
        }
    }

    fn named(&self, id: &str) -> &Example {
        let found = self.all.examples.iter().find(|example| example.id == id);
        found.unwrap_or_else(|| panic!("no example {id}"))
    }

    /// Every code that an answer or a push of the table carries.
    fn codes(&self) -> BTreeSet<String> {
        fn collect(value: &Value, codes: &mut BTreeSet<String>) {
            match value {
                Value::Object(members) => {
                    if let Some(Value::String(code)) = members.get("code") {
                        codes.insert(code.clone());
                    }
                    members.values().for_each(|value| collect(value, codes));
                }
                Value::Array(items) => items.iter().for_each(|value| collect(value, codes)),
                _ => {}
            }
        }
        let mut codes = BTreeSet::new();
        for example in &self.all.examples {
            collect(&example.data["reply"], &mut codes);
            collect(&example.data["pushes"], &mut codes);
        }
        codes
    }

    /// A new copy of a store as the examples have it: its ops, one commit for each, by the
    /// ledger's delivery, and the device key of its host. Without a `clock`, no op has a
    /// time.
    fn store(&self, name: &str, clock: bool) -> Fixture {
        let definition = &self.all.stores[name];
        let mut built = self.built.borrow_mut();
        let first = built.entry(format!("{name} {clock}")).or_insert_with(|| {
            let descriptor = Descriptor {
                root_key: public_key(&seed("R")),
                nonce: [0; 16],
            };
            let f = Fixture::with_descriptor(descriptor);
            let time = || clock.then_some(1);
            let mut store =
                deve_ledger::store::Store::open(&f.store, f.repo, Options::default(), &time)
                    .unwrap();
            for name in definition["admitted"].as_array().unwrap() {
                let (body, signature) = op(name.as_str().unwrap());
                let frame = deve_ledger::encode_frame(&body, &signature);
                let answer = store.deliver(&frame, &time).unwrap();
                assert_eq!(answer, Response::New(State::Admitted), "{name}");
            }
            store.close().unwrap();
            f
        });
        let mut copy = Fixture::empty();
        copy.repo = first.repo;
        fs::remove_dir_all(&copy.store).unwrap();
        copy_store(&first.store, &copy.store);
        // RFC 8410's form without the public key.
        let mut key = hex(&json!("302e020100300506032b657004220420"));
        key.extend(seed(definition["host_key"].as_str().unwrap()));
        let key = id(Bytes(key));
        let text = format!("-----BEGIN PRIVATE KEY-----\n{key}\n-----END PRIVATE KEY-----\n");
        fs::write(copy.device.join("device.key"), text).unwrap();
        copy
    }
}

/// An input: an example, or one with some of its parameters changed.
struct Input<'t> {
    example: &'t Example,
    /// What came before on the same store.
    before: Vec<&'t str>,
    /// The parameters that are not the example's.
    changes: Value,
}

impl<'t> Input<'t> {
    fn of(example: &'t Example) -> Self {
        Self {
            example,
            before: before(example),
            changes: json!({}),
        }
    }

    fn changed(example: &'t Example, changes: Value) -> Self {
        Self {
            changes,
            ..Self::of(example)
        }
    }

    fn method(&self) -> Method {
        method(self.example).unwrap()
    }

    fn is_the_example(&self) -> bool {
        self.changes == json!({})
    }

    /// The call, with what it takes from the answers to those before it.
    fn call(&self, answers: &BTreeMap<&str, Value>) -> Value {
        let mut call = used(self.example, answers);
        if self.is_the_example() {
            return call;
        }
        let params = call["params"].as_object_mut().unwrap();
        params.extend(self.changes.as_object().unwrap().clone());
        // Another request of the same client, with its own digest.
        params["request_id"] = json!("77".repeat(16));
        if let Some(digest) = digest(&call.to_string()) {
            call["params"]["digest"] = json!(digest);
        }
        call
    }

    /// Configure a host as the example wants it.
    fn configure(&self, config: &mut Config, env: &mut Env) {
        let Some(limits) = self.example.data["limits"].as_object() else {
            return;
        };
        for (name, value) in limits {
            match &name[..] {
                "page_rows" => {
                    // A part of a long row is a unit too. The first grant has two authors, the
                    // first row of the history two characters, and the first alias five.
                    let units = &mut config.reads.units;
                    (units.grants, units.nodes, units.anchors) = (2, 1, 1);
                    (units.history, units.aliases) = (3, 5);
                }
                "held_heads" => {
                    let heads = value.as_u64().unwrap() as usize;
                    let bytes = &mut config.reads.versions.bytes;
                    *bytes = *bytes - (32 << 20) + 32 * heads;
                }
                "clock" => env.clock = Box::new(|| None),
                other => panic!("{other}"),
            }
        }
    }

    fn fixture(&self, table: &Table) -> Fixture {
        let data = &self.example.data;
        let clock = data["limits"].get("clock").is_none();
        table.store(data["store"].as_str().unwrap(), clock)
    }
}

fn before(example: &Example) -> Vec<&str> {
    let ids = example.data["before"].as_array().into_iter().flatten();
    ids.map(|id| id.as_str().unwrap()).collect()
}

fn method(example: &Example) -> Option<Method> {
    Method::from_name(example.data["send"]["method"].as_str()?)
}

/// A path of the examples, `a.b[0]`, as a JSON pointer.
fn pointer(path: &str) -> String {
    format!("/{}", path.replace(['.', '['], "/").replace(']', ""))
}

/// An example's call, with the values that it takes from the answers to earlier ones.
fn used(example: &Example, answers: &BTreeMap<&str, Value>) -> Value {
    let mut call = example.data["send"].clone();
    for (place, from) in example.data["use"].as_object().into_iter().flatten() {
        let (id, path) = from.as_str().unwrap().split_once("#reply.").unwrap();
        let value = answers[id].pointer(&pointer(path)).unwrap().clone();
        *call.pointer_mut(&pointer(place)).unwrap() = value;
    }
    call
}

/// Send the examples that come before, on one connection, and give their answers.
async fn prepare<'t>(
    table: &'t Table,
    host: &Host<'_>,
    before: &[&'t str],
) -> (Raw, BTreeMap<&'t str, Value>) {
    let (mut raw, _) = host.connected().await;
    let mut answers = BTreeMap::new();
    for id in before {
        let example = table.named(id);
        let answer = exchange(&mut raw, &used(example, &answers)).await;
        assert!(answer.get("result").is_some(), "{id}: {answer}");
        answers.insert(&example.id[..], answer);
    }
    (raw, answers)
}

async fn exchange(raw: &mut Raw, call: &Value) -> Value {
    raw.send(&call.to_string()).await;
    serde_json::from_str(&raw.text().await).unwrap()
}

/// A message as the typed call that it is, if it is one.
fn typed<R>(message: &str, see: impl FnOnce(&Call<'_>) -> R) -> Option<R> {
    let mut scratch = Scratch::default();
    let options = json::Options {
        whole_text: true,
        ..Default::default()
    };
    let method = json::parse_call(message).unwrap().unwrap().method(true);
    let call = method.unwrap().decode(options, &mut scratch);
    call.ok().as_ref().map(see)
}

/// The digest of a write by its rule (S2 §1.2), whatever its message claims.
fn digest(message: &str) -> Option<String> {
    let digest = typed(message, |call| match call {
        Call::Command(call) => RequestV1 {
            repo: call.repo,
            form: RequestForm::Command(call.command.clone()),
        }
        .digest(),
        Call::EntrySubmit(call) => {
            let frames: Vec<_> = call.frames.iter().collect();
            RequestV1::signed_entry(call.repo, &frames)
                .unwrap()
                .digest()
        }
        other => panic!("{other:?}"),
    });
    digest.map(|digest| digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The words of a command, and its other arguments.
type Line = (&'static str, Vec<String>);

/// The command line that makes a Phase 2 call with these parameters, or why
/// no command does. The shared S2 table ends at Phase 2.
fn line(method: Method, params: &Value, splices: &Path) -> Result<Line, &'static str> {
    use CommandMethod as C;
    use Method as M;
    const INSIDE: &str = "it is used inside the others";
    const PROGRAMS: &str = "it is for programs";

    let mut args = Vec::new();
    let mut give = |flag: &str, value: &Value| {
        let value = match value {
            Value::Null => return,
            Value::String(text) => text.clone(),
            other => panic!("{other}"),
        };
        args.extend((!flag.is_empty()).then(|| flag.to_owned()));
        args.push(value);
    };
    if params["branch"] != json!("00".repeat(16)) {
        give("--branch-id", &params["branch"]);
    }
    let words = match method {
        M::Command(method) => {
            if !matches!(method, C::DocCreate | C::DirCreate) {
                give("--base", &version(&params["base"]));
            }
            match method {
                C::DocCreate | C::DirCreate => {
                    give("--parent-id", &params["parent"]);
                    give("--name", &params["name"]);
                    match method {
                        C::DocCreate => "doc create",
                        _ => "dir create",
                    }
                }
                C::TreeRename => {
                    give("--id", &params["node"]);
                    give("--name", &params["name"]);
                    "tree rename"
                }
                C::TreeMove | C::TreeRestore => {
                    give("--id", &params["node"]);
                    give("--to-id", &params["dst"]);
                    match method {
                        C::TreeMove => "tree move",
                        _ => "tree restore",
                    }
                }
                C::TreeDelete => {
                    give("--id", &params["node"]);
                    "tree delete"
                }
                C::DocEdit => {
                    give("--id", &params["doc"]);
                    let (flag, text) = match &params["input"] {
                        input if input.get("whole").is_some() => {
                            ("--file", input["whole"].as_str().unwrap().to_owned())
                        }
                        input => ("--splices", input["splices"].to_string()),
                    };
                    fs::write(splices, text).unwrap();
                    give(flag, &json!(splices));
                    if params["merge"] == true {
                        give("", &json!("--merge"));
                    }
                    "doc edit"
                }
                C::AnchorCreate => {
                    give("", &params["name"]);
                    give("--message", &params["message"]);
                    "anchor create"
                }
                C::UndoIntent => {
                    give("", &params["target_intent"]);
                    give("--author", &params["target_author"]);
                    "undo"
                }
                C::RedoOps => {
                    for target in params["targets"].as_array().unwrap() {
                        give("", target);
                    }
                    "redo"
                }
                C::BranchAliasPut => {
                    give("", &params["name"]);
                    give("--to", &params["to"]);
                    give("--expected", &params["expected"]);
                    "branch put"
                }
                C::BranchAliasRemove => {
                    give("", &params["name"]);
                    give("--expected", &params["expected"]);
                    "branch remove"
                }
            }
        }
        M::EntrySubmit => return Err("the root key signs it: see `signed_grant`"),
        M::RepoStatus => "repo status",
        M::FolderAttach
        | M::FolderDetach
        | M::FolderStatus
        | M::FolderProblems
        | M::FolderScan
        | M::FolderResume
        | M::FolderRestore
        | M::FolderMove
        | M::FolderKept
        | M::FolderExport
        | M::FolderDiscard
        | M::FolderCandidates
        | M::FolderCandidateShow
        | M::FolderMarks
        | M::FolderMarkShow
        | M::FolderMarkClear
        | M::FolderForget => return Err("Phase 3 uses cli_folder with a live directory"),
        M::TreeList => {
            give("--id", &params["parent"]);
            give("--at", &version(&params["at"]));
            "tree list"
        }
        M::TreeResolve => {
            if params["root"] == "trash" {
                give("", &json!("--trash"));
            }
            let names = params["components"].as_array().unwrap().iter();
            let names: Vec<_> = names.map(|name| name.as_str().unwrap()).collect();
            give("--path", &json!(format!("/{}", names.join("/"))));
            give("--at", &version(&params["at"]));
            "tree resolve"
        }
        M::ViewGet | M::ViewCheckout => {
            match &params["scope"] {
                Value::String(scope) => give("", &json!(format!("--{scope}"))),
                scope => give("--id", &scope["doc"]),
            }
            give("--at", &version(&params["at"]));
            match method {
                M::ViewGet => "view",
                _ => "checkout",
            }
        }
        M::HistoryList => {
            give("--id", &params["doc"]);
            give("--at", &version(&params["at"]));
            give("--author", &params["filter"]["author"]);
            give("--intent", &params["filter"]["intent"]);
            "history"
        }
        M::AnchorList => {
            give("--name", &params["name"]);
            give("--at", &version(&params["at"]));
            "anchor list"
        }
        M::IdentityGrants => {
            give("--grantee", &params["grantee"]);
            give("--at", &version(&params["at"]));
            "identity grants"
        }
        M::BranchAliasList => "branch list",
        M::BranchAliasResolve => {
            give("", &params["name"]);
            "branch resolve"
        }
        M::Hello | M::SessionBind => return Err(INSIDE),
        M::WriteBegin | M::WritePart | M::WriteFinish | M::WriteAbort => return Err(INSIDE),
        M::FrontierBegin | M::FrontierPart | M::FrontierFinish | M::FrontierAbort => {
            return Err(INSIDE);
        }
        M::FrontierHeads | M::RequestStatus | M::RequestDetail | M::RequestMissing => {
            return Err(INSIDE);
        }
        M::ViewInclusion => return Err(PROGRAMS),
        M::StreamOpen | M::StreamResume | M::StreamAck | M::StreamClose => {
            return Err(PROGRAMS);
        }
    };
    Ok((words, args))
}

/// A version of the wire's as the CLI takes one.
fn version(at: &Value) -> Value {
    let heads = |heads: &Value| {
        let heads = heads.as_array().unwrap().iter();
        let heads: Vec<_> = heads.map(|head| head.as_str().unwrap()).collect();
        json!(format!("heads:{}", heads.join(",")))
    };
    match at {
        Value::Null => Value::Null,
        Value::String(tip) => json!(tip),
        Value::Array(_) => heads(at),
        at => match (&at["frontier"], &at["anchor"], &at["frontier_ref"]) {
            (Value::Array(_), _, _) => heads(&at["frontier"]),
            (_, Value::String(anchor), _) => json!(format!("anchor:{anchor}")),
            (_, _, held) => json!(format!("ref:{}", held.as_str().unwrap())),
        },
    }
}

/// The examples of a method with a command that no command line makes, and why.
const NO_LINE: [(&str, &str); 15] = [
    ("hello.required", "the CLI begins with hello"),
    ("hello.required.write", "the CLI begins with hello"),
    (
        "bounds.alias.first",
        "a branch ID without its 32 digits is a mistake of the line, before the name is judged",
    ),
    ("bounds.name.nul", "no argument of a process holds a NUL"),
    (
        "doc.create.unknown-base",
        "the base is the version at which the CLI finds the directory",
    ),
    ("doc.edit.resend", "each command draws its own request ID"),
    (
        "doc.edit.resend.next-connection",
        "each command draws its own request ID",
    ),
    ("doc.edit.conflict", "each command draws its own request ID"),
    ("redo.ops", "a redo names at least one op"),
    ("row.creating-key", "the key is the one that hello gives"),
    ("row.digest", "the CLI computes the digest"),
    ("row.repository", "the repository is the one that is asked"),
    ("row.host-session", "the CLI binds no key of its own"),
    ("view.get.docs", "a command reads one document, or all"),
    ("view.get.no-docs", "a command reads one document, or all"),
];

/// Why no command line makes the call of an example whose method has a command.
fn without_line(example: &Example) -> Option<&'static str> {
    if before(example).iter().any(|id| id.starts_with("stream.")) {
        return Some("no command follows a stream");
    }
    if example.data["send"]["params"].get("page").is_some() {
        return Some("the CLI asks for the next page itself, with the token of the last");
    }
    if example.id == "tree.resolve.invalid.unknown-base" {
        return Some("no path has one empty name");
    }
    let listed = NO_LINE.iter().find(|(id, _)| *id == example.id);
    listed.map(|(_, why)| *why)
}

/// The examples that a command line makes. One is given as text only where its spelling is
/// the point, and these are `ipc_frame_errors`'.
fn with_line(table: &Table) -> Vec<&Example> {
    let is_a_line = |example: &&Example| {
        let has_command = method(example)
            .is_some_and(|method| !matches!(method, Method::EntrySubmit) && has_command(method));
        example.data["class"] == "host" && has_command && without_line(example).is_none()
    };
    table.all.examples.iter().filter(is_a_line).collect()
}

/// Whether [`line`] knows a command for the method, by the simplest parameters.
fn has_command(method: Method) -> bool {
    let nowhere = Path::new("/dev/null");
    let simplest = json!({"components": [], "targets": [], "input": {"splices": []}, "scope": "tree", "base": []});
    line(method, &simplest, nowhere).is_ok()
}

/// What the two clients did with one input.
struct Both {
    /// The raw client's call, as the CLI's host would have got it.
    call: Value,
    /// Its answer.
    answer: Value,
    /// What the CLI sent with the same method.
    sent: Vec<Value>,
    /// Whether the CLI sent anything.
    contacted: bool,
    exit: i32,
    lines: Vec<Value>,
}

impl Both {
    fn last(&self) -> &Value {
        self.lines.last().unwrap()
    }
}

async fn both(table: &Table, input: &Input<'_>) -> Both {
    let f = input.fixture(table);
    let answer = {
        let host = f.start_with(|config, env| input.configure(config, env));
        let (mut raw, answers) = prepare(table, &host, &input.before).await;
        exchange(&mut raw, &input.call(&answers)).await
    };

    let mut f = input.fixture(table);
    let (front, seen) = behind(&mut f, |_| Fate::Pass);
    let host = f.start_with(|config, env| input.configure(config, env));
    let (raw, answers) = prepare(table, &host, &input.before).await;
    drop(raw);
    let call = input.call(&answers);
    let file = front.base.path().join("input");
    let (words, args) = line(input.method(), &call["params"], &file).unwrap();
    let words: Vec<_> = words.split(' ').collect();
    let args: Vec<_> = args.iter().map(|arg| &arg[..]).collect();
    let mut command = ask(&front, &words, &args);
    command.arg("--json");
    let (exit, out, err) = match args.contains(&"--merge") {
        true => asked(command, "yes\n").0,
        false => said(command),
    };
    assert_eq!(err, "", "{}", input.example.id);
    let lines = out.lines().map(|line| serde_json::from_str(line).unwrap());
    let calls = seen.calls();
    let same = |sent: &&Value| sent["method"] == input.method().name();
    Both {
        call,
        answer,
        contacted: !calls.is_empty(),
        sent: calls.iter().filter(same).cloned().collect(),
        exit,
        lines: lines.collect(),
    }
}

/// The code of an answer, be it an error or a rejection.
fn code(answer: &Value) -> Option<&str> {
    let rejected = &answer["result"]["outcome"]["receipt"]["state"]["rejected"]["code"];
    answer["error"]["data"]["code"]
        .as_str()
        .or(rejected.as_str())
}

/// The value without what the host drew for it alone.
fn without_refs(value: &Value) -> Value {
    match value {
        Value::Object(members) => members
            .iter()
            .filter(|(name, _)| *name != "frontier_ref")
            .map(|(name, value)| (name.clone(), without_refs(value)))
            .collect(),
        Value::Array(items) => items.iter().map(without_refs).collect(),
        other => other.clone(),
    }
}

/// The CLI's message is the typed call that the raw client sent. What the CLI draws for each
/// request is its own, and nothing of it comes twice. The digest is the one that the shared
/// call has with these values.
fn same_request(input: &Input<'_>, both: &Both, drawn: &mut BTreeSet<String>) {
    let id = &input.example.id;
    let sent = &both.sent[0];
    let mut expected = both.call.clone();
    // An export in lines begins with its version, so the CLI asks for that first, and then
    // names the one that `tip` was.
    let params = &mut expected["params"];
    let in_lines = sent["method"] == "view.checkout" && params["scope"].is_string();
    if in_lines && params["at"] == "tip" {
        params["at"] = json!({"frontier": both.answer["result"]["version"]["heads"]});
    }
    if let Some(claimed) = expected["params"].get("digest") {
        assert_eq!(both.sent.len(), 1, "{id}: a write goes out once");
        assert_ne!(claimed, &sent["params"]["digest"], "{id}");
        for own in ["request_id", "intent"] {
            let value = sent["params"][own].as_str().unwrap();
            assert!(drawn.insert(value.to_owned()), "{id}: {own} {value} again");
            assert_eq!(value.len(), 32);
            expected["params"][own] = json!(value);
        }
        expected["params"]["digest"] = json!(digest(&expected.to_string()).unwrap());
        let request = &both.last()["request"];
        for told in ["creating_key", "request_id", "digest", "intent"] {
            assert_eq!(request[told], expected["params"][told], "{id}: {told}");
        }
    }
    let same = typed(&sent.to_string(), |sent| {
        typed(&expected.to_string(), |expected| {
            assert_eq!(sent, expected, "{id}");
        })
    });
    assert_eq!(same, Some(Some(())), "{id}: both are calls");
}

/// The raw client's answer is the one of the table, which the examples' own checker derived.
fn same_answer(input: &Input<'_>, both: &Both) {
    if !input.is_the_example() {
        return;
    }
    let data = &input.example.data;
    let mut expected: Value = serde_json::from_str(input.example.reply.as_ref().unwrap()).unwrap();
    let mut answer = both.answer.clone();
    for path in data["volatile"].as_array().into_iter().flatten() {
        let path = pointer(path.as_str().unwrap());
        for value in [&mut expected, &mut answer] {
            *value.pointer_mut(&path).unwrap() = Value::Null;
        }
    }
    assert_eq!(answer, expected, "{}", input.example.id);
}

/// `cli_ipc_request_parity`: every shared command, by the examples that succeed.
#[test]
fn cli_ipc_request_parity() {
    deve();
    run_within(LONG, async {
        let table = Table::new();
        // The methods are the wire's own, and each has a command or a reason for none.
        let headings = WIRE.lines().filter_map(|line| {
            line.strip_prefix("### Method `")?
                .strip_suffix('`')
                .and_then(Method::from_name)
        });
        let methods: Vec<_> = headings.collect();
        assert_eq!(methods.len(), 42);
        let mut left: BTreeSet<_> = methods
            .into_iter()
            .filter(|method| has_command(*method))
            .map(Method::name)
            .collect();
        assert_eq!(left.len(), 22);

        let succeeds = |example: &&Example| {
            code(&serde_json::from_str(example.reply.as_ref().unwrap()).unwrap()).is_none()
        };
        let edit = table.named("doc.edit");
        let whole = json!({"input": {"whole": "a whole new text\n"}});
        let merge = json!({"merge": true});
        let mut inputs: Vec<_> = with_line(&table)
            .into_iter()
            .filter(succeeds)
            .map(Input::of)
            .collect();
        inputs.extend([whole, merge].map(|changes| Input::changed(edit, changes)));

        let mut drawn = BTreeSet::new();
        for input in &inputs {
            let both = both(&table, input).await;
            let id = &input.example.id;
            same_answer(input, &both);
            assert_eq!(code(&both.answer), None, "{id}: {}", both.answer);
            // The wire answers with nothing for a branch name that is not there, and P7 has
            // `BranchNotFound` for that.
            let none = both.answer["result"] == json!({});
            assert_eq!(both.exit, i32::from(none), "{id}: {}", both.last());
            same_request(input, &both, &mut drawn);
            left.remove(input.method().name());
        }
        assert_eq!(left, BTreeSet::new(), "no example was sent");
        #[cfg(feature = "owner")]
        signed::grant(&table, &mut drawn).await;
    });
}

/// `cli_ipc_error_parity`: every code that the table has for a command, and those of some
/// more inputs that a user gives and the table has for another method only.
#[test]
fn cli_ipc_error_parity() {
    deve();
    run_within(LONG, async {
        let table = Table::new();
        let refuses = |example: &&Example| {
            code(&serde_json::from_str(example.reply.as_ref().unwrap()).unwrap()).is_some()
        };
        let mut inputs: Vec<_> = with_line(&table)
            .into_iter()
            .filter(refuses)
            .map(Input::of)
            .collect();
        let t0 = &table.named("undo.intent").data["send"]["params"]["base"][0];
        let unknown = &table.named("doc.create.unknown-base").data["send"]["params"]["base"];
        let change = |id, changes| Input::changed(table.named(id), changes);
        inputs.extend([
            // An op that is no undo.
            change("redo.ops", json!({"targets": [t0]})),
            change("tree.rename", json!({"base": unknown})),
            change("doc.create", json!({"name": ".."})),
            change(
                "doc.edit",
                json!({"input": {"splices": [
                    {"pos": 1, "len": 0, "text": "x"},
                    {"pos": 0, "len": 0, "text": "y"},
                ]}}),
            ),
            Input {
                before: vec!["doc.edit"],
                ..change(
                    "doc.edit",
                    json!({"input": {"splices": [{"pos": 1, "len": 1, "text": "z"}]}}),
                )
            },
        ]);

        let known = table.codes();
        let mut met = BTreeSet::new();
        for input in &inputs {
            let both = both(&table, input).await;
            let id = &input.example.id;
            same_answer(input, &both);
            let expected = code(&both.answer).unwrap_or_else(|| panic!("{id}: {}", both.answer));
            assert!(known.contains(expected), "{id}: {expected}");
            let last = both.last();
            assert_eq!(last["error"]["code"], expected, "{id}: {last}");
            // Its own checks are made before anything is contacted, and the exit code says so.
            // A write is not sent without an author, or when the read of its base was refused.
            let own = [
                "InvalidParams",
                "InvalidPath",
                "SplicesOutOfOrder",
                "AliasReserved",
            ];
            let earlier = ["NotInitialized", "AuthorNotBound", "UnknownBase"];
            let writes = both.call["params"].get("digest").is_some();
            assert_eq!(both.contacted, !own.contains(&expected), "{id}");
            assert_eq!(
                both.exit,
                if both.contacted { 1 } else { 2 },
                "{id}: {last}"
            );
            let sent = both.contacted && !(writes && earlier.contains(&expected));
            assert_eq!(!both.sent.is_empty(), sent, "{id}");
            if sent {
                same_request(input, &both, &mut BTreeSet::new());
            }
            match both.answer.get("error") {
                Some(error) => {
                    let detail = |error: &Value| match without_refs(&error["detail"]) {
                        Value::Object(members) if members.is_empty() => Value::Null,
                        detail => detail,
                    };
                    // P7's `InvalidPath` is the CLI's own, and its text says which name it is.
                    if expected != "InvalidPath" {
                        assert_eq!(detail(&last["error"]), detail(&error["data"]), "{id}");
                    }
                }
                None if !sent => {}
                None => {
                    let state = &both.answer["result"]["outcome"]["receipt"]["state"];
                    let settled = &both.lines[0]["settled"];
                    assert_eq!(&settled["receipt"]["state"], state, "{id}");
                }
            }
            met.insert((input.method().name(), expected.to_owned()));
        }
        assert!(met.len() >= 26, "{met:?}");
        only_said(&table).await;
        #[cfg(feature = "owner")]
        signed::refused(&table).await;
        for (id, _) in NO_LINE {
            assert!(has_command(method(table.named(id)).unwrap()), "{id}");
        }
    });
}

/// The refusals that take a fault in the host, or a clock or key that it lacks. The table has
/// only their text, so the relay says that, and the CLI prints its code. Those that end a host
/// are `cli_frame`'s and `cli_faults`'.
async fn only_said(table: &Table) {
    let codec =
        |example: &&Example| example.data["class"] == "codec" && example.id.starts_with("row.");
    let mut said = 0;
    for example in table.all.examples.iter().filter(codec) {
        let send = &example.data["send"];
        let method = method(example).unwrap();
        let reply: Value = serde_json::from_str(example.reply.as_ref().unwrap()).unwrap();
        let error = reply["error"].clone();
        let mut f = table.store("store_S", true);
        let (front, _) = behind(&mut f, move |text| {
            let call: Value = serde_json::from_str(text).unwrap();
            if call["method"] != method.name() {
                return Fate::Pass;
            }
            Fate::Say(json!({"jsonrpc": "2.0", "id": call["id"], "error": error}).to_string())
        });
        let _host = f.start();
        let file = front.base.path().join("input");
        let (words, args) = line(method, &send["params"], &file).unwrap();
        let words: Vec<_> = words.split(' ').collect();
        let args: Vec<_> = args.iter().map(|arg| &arg[..]).collect();
        let mut command = ask(&front, &words, &args);
        command.arg("--json");
        let (_, out, _) = common::cli::said(command);
        let last: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
        let expected = &reply["error"]["data"]["code"];
        assert_eq!(&last["error"]["code"], expected, "{}: {last}", example.id);
        said += 1;
    }
    assert!(said >= 4, "{said}");
}

/// The commands whose entries the root key signs.
#[cfg(feature = "owner")]
mod signed {
    use super::*;
    use crate::common::owner::{PASS, owner, root_path, with_card, with_passphrase};
    use deve_app::{root_file, root_payload::RootPayload};
    use deve_model::IntentId;

    /// Run it with the root file of the examples' repository.
    fn run(front: &Fixture, words: &[&str], args: &[&str]) -> (i32, Vec<Value>) {
        let root = RootPayload::from_seed(&seed("R"), [0; 16]).encode();
        root_file::seal(&root_path(front), &root, PASS.to_owned().into()).unwrap();
        let mut command = owner(front, words, args);
        with_passphrase(&mut command);
        if words == ["init"] {
            drop(with_card(&mut command));
        }
        command.arg("--json");
        let (exit, out, err) = said(command);
        assert_eq!(err, "", "{words:?}");
        let lines = out.lines().map(|line| serde_json::from_str(line).unwrap());
        (exit, lines.collect())
    }

    /// The arguments that give `gH`, P5's grant of `K`.
    fn granting(table: &Table) -> Vec<String> {
        let call = &table.named("entry.submit").data["send"]["params"];
        let device = call["creating_key"].as_str().unwrap();
        let person = &table.named("doc.create").data["send"]["params"]["author"];
        let author = format!("{}:person:P", person.as_str().unwrap());
        let caps = "text,tree,undo_own,undo_any,anchor";
        let args = ["--device", device, "--author", &author, "--caps", caps];
        let args = args.into_iter().chain(["--label", "host"]);
        args.map(str::to_owned).collect()
    }

    /// A grant is the op that the ledger's own code signs for the same fields, in the call
    /// of `entry.submit`.
    pub async fn grant(table: &Table, drawn: &mut BTreeSet<String>) {
        let submit = |intent: Option<IntentId>| {
            let (body, _) = op("gH");
            let mut op = deve_ledger::decode_body(&body).unwrap().op;
            op.intent = intent.unwrap_or(op.intent);
            let body = deve_ledger::encode(&op);
            let frame = deve_ledger::encode_frame(&body, &deve_ledger::sign_op(&seed("R"), &body));
            let mut call = table.named("entry.submit").data["send"].clone();
            call["params"]["frames"] = json!([id(Bytes(frame))]);
            call["params"]["digest"] = json!(digest(&call.to_string()).unwrap());
            call
        };
        let f = table.store("store_G", true);
        {
            let host = f.start();
            let answer = exchange(&mut host.connected().await.0, &submit(None)).await;
            let state = &answer["result"]["outcome"]["receipt"]["state"];
            assert_eq!(state, "committed", "{answer}");
        }

        let mut f = table.store("store_G", true);
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let _host = f.start();
        let pin = front.pin();
        let args = granting(table);
        let mut args: Vec<_> = args.iter().map(|arg| &arg[..]).collect();
        args.extend(["--repo", &pin]);
        let (exit, lines) = run(&front, &["grant"], &args);
        assert_eq!(exit, 0, "{lines:?}");
        let request = &lines.last().unwrap()["request"];
        let intent = IntentId(hex(&request["intent"]).try_into().unwrap());
        let mut expected = submit(Some(intent));
        for own in ["request_id", "intent"] {
            let value = request[own].as_str().unwrap();
            assert!(drawn.insert(value.to_owned()), "{own} {value} again");
        }
        expected["params"]["request_id"] = request["request_id"].clone();
        assert_eq!(request["digest"], expected["params"]["digest"]);
        let calls = seen.calls();
        let sent = calls.iter().find(|call| call["method"] == "entry.submit");
        let sent = sent.expect("it was sent").to_string();
        typed(&sent, |sent| {
            typed(&expected.to_string(), |expected| assert_eq!(sent, expected)).unwrap();
        })
        .unwrap();
    }

    /// The codes that the root key's commands can meet in the table.
    pub async fn refused(table: &Table) {
        let grants = granting(table);
        let grants: Vec<_> = grants.iter().map(|arg| &arg[..]).collect();
        let cases = [
            ("row.not-initialized.entry", "grant", &grants[..]),
            ("entry.submit.genesis-twice", "init", &[]),
        ];
        for (id, words, args) in cases {
            let input = Input::of(table.named(id));
            let f = input.fixture(table);
            let answer = {
                let host = f.start();
                exchange(&mut host.connected().await.0, &input.call(&BTreeMap::new())).await
            };
            let f = input.fixture(table);
            let _host = f.start();
            let pin = f.pin();
            let repo = ["--repo", &pin];
            let repo = if words == "init" { &[] } else { &repo[..] };
            let (exit, lines) = run(&f, &[words], &[args, repo].concat());
            let last = lines.last().unwrap();
            let expected = code(&answer).unwrap();
            assert_eq!(
                (exit, last["error"]["code"].as_str()),
                (1, Some(expected)),
                "{id}: {last}"
            );
        }
    }
}

/// The ops of a store that no host holds, and how many requests it knows.
fn kept(f: &Fixture) -> (Vec<OpId>, usize) {
    let store = f.open();
    let read = store.test_read().unwrap();
    let ops = read.ops().unwrap().iter().map(|(id, _)| *id).collect();
    drop(read);
    let requests = store.table_rows("requests").unwrap().len();
    store.close().unwrap();
    (ops, requests)
}

/// `ipc_frame_errors`: a message that is no whole call gets the error of its frame, and what
/// is in it does not happen.
#[test]
fn ipc_frame_errors() {
    run_within(LONG, async {
        let table = Table::new();
        for (name, write) in [("store_S", "doc.create"), ("store_C7", "doc.edit")] {
            let f = table.store(name, true);
            let at_first = kept(&f);
            let host = f.start();
            let write = table.named(write).send.as_ref().unwrap();
            let mut replayed = 0;
            for example in &table.all.examples {
                let data = &example.data;
                let is_frame = ["envelope.", "strict."]
                    .iter()
                    .any(|start| example.id.starts_with(start));
                let there = data.get("raw").is_some() || data.get("size").is_some();
                if !is_frame || !there || data["store"] != name {
                    continue;
                }
                // The product takes whole texts since D136, so this one is no fault.
                if example.id == "strict.whole" {
                    continue;
                }
                replayed += 1;
                for text in spellings(example, write) {
                    frame(&host, example, &text).await;
                }
            }
            assert!(replayed >= 20, "{name}: {replayed}");
            drop(host);
            assert_eq!(kept(&f), at_first, "{name}");

            // The same write in a whole message is made.
            let host = f.start();
            let (mut raw, _) = host.connected().await;
            raw.send(write).await;
            let answer: Value = serde_json::from_str(&raw.text().await).unwrap();
            let state = &answer["result"]["outcome"]["receipt"]["state"];
            assert_eq!(state, "committed", "{answer}");
            let made = answer["result"]["outcome"]["receipt"]["ops"].as_array();
            let made = made.unwrap().len();
            drop(raw);
            drop(host);
            let (ops, requests) = kept(&f);
            assert_eq!(
                (ops.len(), requests),
                (at_first.0.len() + made, 1),
                "{name}"
            );
        }
    });
}

/// The example's text, and the same fault around a write where the example has a read.
fn spellings(example: &Example, write: &str) -> Vec<String> {
    const READ: &str = r#""method":"repo.status","params":{}"#;
    let (_, write) = write.split_once(r#""id":"c1","#).unwrap();
    let write = write.strip_suffix('}').unwrap();
    if let Some(size) = example.data["size"].as_u64() {
        let whole = format!(r#"{{"jsonrpc":"2.0","id":"c1",{write}}}"#);
        return vec![whole.clone() + &" ".repeat(size as usize - whole.len())];
    }
    let raw = example.data["raw"].as_str().unwrap().to_owned();
    let around = raw.contains(READ).then(|| raw.replace(READ, write));
    [Some(raw), around].into_iter().flatten().collect()
}

/// Send one text on a connection of its own, and hear what the table says.
async fn frame(host: &Host<'_>, example: &Example, text: &str) {
    let id = &example.id;
    let (mut raw, _) = host.connected().await;
    match example.data.get("binary") {
        Some(_) => raw.frame_prefix(0x82, text.len(), text.as_bytes()).await,
        None => raw.send(text).await,
    }
    if let Some(reply) = &example.reply
        && reply != "null"
    {
        assert_eq!(&raw.text().await, reply, "{id}: {text}");
    }
    match example.data["close"].as_object() {
        Some(close) => {
            let code = close["code"].as_u64().unwrap();
            raw.close(code as u16, close["reason"].as_str().unwrap())
                .await;
        }
        // The connection goes on, and nothing else was said.
        None => {
            let next =
                json!({"jsonrpc": "2.0", "id": "next", "method": "repo.status", "params": {}});
            let answer = exchange(&mut raw, &next).await;
            assert_eq!(answer["id"], "next", "{id}: {answer}");
        }
    }
}
