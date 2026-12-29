//! Only the grant and the initial binding are fixture setup. All
//! subsequent clients and hosts are independent product processes.
use super::*;
use common::host::grant::{grant_op, signed};
use deve_app::device::DeviceKey;
use deve_core::Engine;
use deve_model::{ActorId, ActorKind, Payload};
use std::{
    fs,
    path::{Path, PathBuf},
};

const EDITOR: u8 = 5;

fn notes(f: &Fixture) -> PathBuf {
    f.base.path().join("notes")
}

fn with_editor() -> Fixture {
    with_editor_lease(0)
}

pub(super) fn with_editor_lease(lease: u64) -> Fixture {
    add_editor(Fixture::initialized(), lease)
}

fn add_editor(f: Fixture, lease: u64) -> Fixture {
    let mut grant = grant_op(f.repo, f.key(), 20, [f.genesis()].into());
    let Payload::Grant(g) = &mut grant.payload else {
        unreachable!()
    };
    g.authors[0].actor = ActorId([EDITOR; 32]);
    g.lease_term = lease;
    g.authors[0].kind = ActorKind::ExternalEditor;
    g.authors[0].label = "External editor".into();
    let mut engine = engine(&f);
    let frame = signed(&grant);
    let slice = engine
        .deliver_product_slice(&[&frame], Default::default(), &|| Some(2))
        .unwrap();
    assert!(
        matches!(
            slice.responses[0],
            deve_ledger::Response::New(deve_ledger::State::Admitted)
        ),
        "{:?}",
        slice.responses
    );
    engine.close().unwrap();
    f
}

fn engine(f: &Fixture) -> Engine {
    let device = DeviceKey::open(&f.device).unwrap();
    Engine::new(
        f.open(),
        &f.store,
        2_000_000,
        Box::new(device),
        Box::new(|| Some(2)),
    )
    .unwrap()
}

pub(super) fn bind(f: &Fixture, path: &Path) {
    let mut e = engine(f);
    e.test_bind_folder(&path.canonicalize().unwrap(), true)
        .unwrap();
    e.close().unwrap();
}

fn folder() -> Fixture {
    let f = with_editor();
    fs::create_dir(notes(&f)).unwrap();
    bind(&f, &notes(&f));
    f
}

fn root(f: &Fixture) -> Running {
    ready(f, deve())
}

fn request(f: &Fixture, full: bool) -> Running {
    let mut command = ask(f, &["folder", "scan"], &["--deadline-ms", "120000"]);
    if full {
        command.arg("--full");
    }
    Running::spawn(command)
}

fn complete(cmd: Running) {
    let out = cmd.output(Instant::now() + std::time::Duration::from_secs(125));
    assert!(out.status.success(), "{out:?}");
}

fn scan(f: &Fixture) {
    complete(request(f, true));
}
fn ordinary_scan(f: &Fixture) {
    complete(request(f, false));
}

fn command(f: &Fixture, what: &str) -> String {
    done(ask(f, &["folder", what], &[]))
}

fn status(f: &Fixture) -> String {
    command(f, "status")
}

fn text(f: &Fixture, path: &str) -> String {
    done(ask(f, &["checkout"], &["--path", path]))
}

fn past(f: &Fixture, path: &str) -> String {
    done(ask(f, &["history"], &["--path", path]))
}

fn create(f: &Fixture, path: &str) -> String {
    let result = commits(f, &["doc", "create"], &["--path", path]);
    result["detail"]["node"].as_str().unwrap().to_owned()
}

fn edit(f: &Fixture, path: &str, pos: usize, len: usize, text: &str) -> String {
    let file = f.base.path().join("edit.json");
    let splice = serde_json::json!([{"pos":pos,"len":len,"text":text}]);
    fs::write(&file, serde_json::to_vec(&splice).unwrap()).unwrap();
    let done = commits(
        f,
        &["doc", "edit"],
        &[
            "--path",
            path,
            "--base",
            "tip",
            "--splices",
            file.to_str().unwrap(),
        ],
    );
    // A registry reference expires at host shutdown. The explicit
    // frontier in a receipt continues to name the same version.
    let heads = done["next_base"]["version"]["heads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h.as_str().unwrap())
        .collect::<Vec<_>>()
        .join(",");
    format!("heads:{heads}")
}

fn resolve(f: &Fixture, path: &str) -> String {
    let value = done(ask(f, &["tree", "resolve"], &["--path", path]));
    value
        .lines()
        .find_map(|l| l.strip_prefix("id: "))
        .unwrap_or_else(|| panic!("{value}"))
        .trim()
        .to_owned()
}

fn both(f: &Fixture, name: &str, content: &str) {
    assert_eq!(text(f, &format!("/{name}")), content);
    assert_eq!(fs::read(notes(f).join(name)).unwrap(), content.as_bytes());
}

fn authors(f: &Fixture, path: &str, person: usize, external: usize) {
    check_authors(&past(f, path), person, external);
}

fn check_authors(history: &str, person: usize, external: usize) {
    // Replacing one range can produce a delete and an insert.
    // Count user actions by intent, preserving the author of each.
    let mut intents = std::collections::BTreeMap::new();
    for line in history.lines().filter_map(|l| l.strip_prefix("  author ")) {
        let (author, tail) = line.split_once(" intent ").unwrap();
        let intent = tail.split_whitespace().next().unwrap();
        if let Some(previous) = intents.insert(intent, author) {
            assert_eq!(previous, author);
        }
    }
    let count = |byte| {
        let key = format!("{byte:02x}").repeat(32);
        intents.values().filter(|n| **n == key).count()
    };
    assert_eq!((count(3), count(EDITOR)), (person, external), "{history}");
    assert_eq!(intents.len(), person + external, "{history}");
}

mod attach;
mod child;
mod commands;
mod events;
mod held;
mod image;
mod intake;
mod invalid;
mod ipc;
mod limits;
mod names;
mod outages;
mod removed;
mod restarts;
mod restoration;
