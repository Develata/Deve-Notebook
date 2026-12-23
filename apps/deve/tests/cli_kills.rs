//! P7 part 4: the CLI killed at each of its steps, and with its host at P6's crash points
//! (O12). What the same command does next, and what a raw client finds then.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, Running,
    cli::{ask, root},
    doomed::{Barrier, Doomed, arm},
    killed::killed,
    reads::{Peer, make, node, splice},
    writes::{
        Told, commits, created, end_host, entries, files, listing, status_of, tell, text, with_cli,
    },
};
use deve_model::{NodeId, NodeKind, json::Encode, wire::StatusOutcome};
use serde_json::Value;
use std::{fs, path::Path, process::Command as Process, slice::from_ref};

#[test]
fn cli_child() {
    common::killed::child();
}

#[test]
#[ignore = "the host process of the kill rows"]
fn killed_host_child() {
    common::doomed::child();
}

fn id(value: impl Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
}

/// The receipts in what a killed command said, whose test also writes to that stream.
fn given(out: &Path) -> Vec<Value> {
    let out = fs::read_to_string(out).unwrap();
    out.lines()
        .filter_map(|line| line.find("{\"settled\"").map(|at| &line[at..]))
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["settled"].take())
        .collect()
}

/// `cli_journal_crash_windows`: a kill after any step of a create, committed or rejected.
#[test]
fn cli_journal_crash_windows() {
    with_cli(async {
        for rejected in [false, true] {
            let f = Fixture::initialized();
            let host = f.start();
            let mut peer = host.client().await.0;
            let mut steps = Vec::new();
            for stop in 1.. {
                assert!(stop < 50, "{steps:?}");
                // A directory of its own is a target of its own.
                let dir = format!("/{stop}");
                let made = commits(&f, &["dir", "create"], &["--path", &dir]);
                let path = format!("{dir}/a");
                if rejected {
                    commits(&f, &["dir", "create"], &["--path", &path]);
                }
                let records = files(&f, "rejected").len();
                let mut line = ask(&f, &["doc", "create"], &["--path", &path]);
                line.arg("--json");
                let mark = f.base.path().join(format!("mark{stop}"));
                let out = f.base.path().join(format!("out{stop}"));
                let Some(step) = killed(&line, stop, &mark, &out) else {
                    assert_eq!(given(&out).len(), 1);
                    break;
                };
                steps.push(step.clone());
                let first = given(&out);
                // The entry's own file comes first. The record is another one.
                let unborn = steps == ["temp-synced"];
                let there = !unborn && !step.starts_with("Unlink") && !step.starts_with("SyncGone");
                assert_eq!(entries_left(&f), usize::from(there), "{step}");
                // Once it is gone, its result was given.
                assert_eq!(first.len(), usize::from(is_given(&step)), "{step}");

                let again = tell(&f, &["doc", "create"], &["--path", &path]);
                let nodes = listing(&mut peer, created(&made)).await;
                assert_eq!(nodes.len(), 1, "{step}: one effect");
                let code = match (there, rejected) {
                    (true, _) => "RecoveredPending",
                    // It was given, or never made: this is a new action.
                    (false, true) => "NameExists",
                    (false, false) if unborn => "",
                    (false, false) => "NameExists",
                };
                assert_eq!(again.code(), code, "{step}: {again:?}");
                assert_eq!(again.exit, i32::from(!code.is_empty()));
                if there {
                    let settled = again.earlier();
                    let state = &settled["receipt"]["state"];
                    assert_eq!(state == "committed", !rejected, "{step}: {settled}");
                    if let Some(first) = first.first() {
                        assert_eq!(first["receipt"], settled["receipt"], "{step}");
                    }
                    if !rejected {
                        assert_eq!(nodes[0].2, created(settled));
                    }
                }
                // A record that was there already was replaced by the same bytes. A new
                // action that is rejected has one of its own.
                let gone = usize::from(!there && !unborn);
                let expected = match rejected {
                    true => 1 + gone,
                    false => gone,
                };
                let now = files(&f, "rejected");
                assert_eq!(now.len() - records, expected, "{step}: {now:?}");
                assert_eq!(files(&f, "journal").len(), 0, "{step}: no leftover either");
            }
            let judged = if rejected { "Rejected" } else { "Committed" };
            let mut expected = vec!["temp-synced".to_owned()];
            expected.extend(["Link", "Sync", "Send"].map(str::to_owned));
            if rejected {
                expected.push("temp-synced".to_owned());
                expected.push("Record(Rejected)".to_owned());
                expected.push("SyncRecords(Rejected)".to_owned());
            }
            expected.push(format!("Give({judged})"));
            expected.push(format!("Unlink(Some({judged}))"));
            expected.push(format!("SyncGone(Some({judged}))"));
            assert_eq!(steps, expected);
        }
    });
}

/// Whether the result was given once a command has done this step.
fn is_given(step: &str) -> bool {
    ["Give", "Unlink", "SyncGone"]
        .iter()
        .any(|given| step.starts_with(given))
}

/// The entries in the journal, beside what a killed publisher left there.
fn entries_left(f: &Fixture) -> usize {
    let names = files(f, "journal");
    names.iter().filter(|name| name.ends_with(".req")).count()
}

/// The commands on the journal, killed at each step of their work on one entry.
#[test]
fn a_killed_command_on_the_journal_can_be_run_again() {
    with_cli(async {
        for command in ["resend", "abandon"] {
            let f = Fixture::initialized();
            let host = f.start();
            let mut peer = host.client().await.0;
            for stop in 1.. {
                assert!(stop < 50);
                let dir = format!("/{stop}");
                let made = commits(&f, &["dir", "create"], &["--path", &dir]);
                let path = format!("{dir}/a");
                let line = ask(&f, &["doc", "create"], &["--path", &path]);
                let mark = f.base.path().join(format!("mark{stop}"));
                let none = Path::new("/dev/null");
                // An entry whose request committed, and whose result nobody was given.
                let step = killed(&line, 4, &mark, none);
                assert_eq!(step.as_deref(), Some("Send"));
                let entry = entries(&f).remove(0);
                fs::remove_file(&mark).unwrap();
                let line = ask(&f, &["request", command], &[&entry]);
                let ended = killed(&line, stop, &mark, none).is_none();

                let left = !entries(&f).is_empty();
                let again = tell(&f, &["request", command], &[&entry]);
                match left {
                    true => assert_eq!(again.exit, 0, "{again:?}"),
                    false => assert_eq!(again.code(), "EntryNotFound"),
                }
                assert_eq!(listing(&mut peer, created(&made)).await.len(), 1);
                let rerun = tell(&f, &["doc", "create"], &["--path", &path]);
                let code = match command {
                    "resend" => "RecoveredPending",
                    _ => "NameExists",
                };
                assert_eq!(rerun.code(), code, "{rerun:?}");
                assert_eq!(listing(&mut peer, created(&made)).await.len(), 1);
                assert!(entries(&f).is_empty());
                if ended {
                    assert!(stop > 4, "{command} has more steps than {stop}");
                    break;
                }
            }
        }
    });
}

/// The document, its first version, and an edit of that one from a file.
struct Edited {
    doc: NodeId,
    file: std::path::PathBuf,
    base: String,
}

impl Edited {
    async fn new(f: &Fixture, peer: &mut Peer) -> Self {
        let doc = make(f, peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        let base = splice(f, peer, 301, node(doc), doc, (0, 0), "base").await;
        let file = f.base.path().join("splices");
        fs::write(&file, r#"[{"pos":0,"len":0,"text":"new "}]"#).unwrap();
        Self {
            doc: node(doc),
            file,
            base: format!("heads:{}", id(base)),
        }
    }

    fn args(&self) -> [&str; 6] {
        let file = self.file.to_str().unwrap();
        ["--path", "/doc", "--base", &self.base, "--splices", file]
    }

    fn command(&self, f: &Fixture) -> Process {
        ask(f, &["doc", "edit"], &self.args())
    }
}

/// Kill the CLI and its host at a point of the commit, and give the request.
async fn lose(f: &Fixture, edited: &Edited, barrier: Barrier) -> String {
    let word = match barrier {
        Barrier::BeforeCommit => "commit before BeforeCommit",
        _ => "commit after Published",
    };
    let host = Doomed::start(f, barrier);
    arm(f);
    let cli = Running::spawn(edited.command(f));
    assert_eq!(host.said(), word);
    drop(cli);
    drop(host);
    let _ = fs::remove_file(f.socket());
    let entries = entries(f);
    assert_eq!(entries.len(), 1);
    entries[0].clone()
}

/// Whatever the path and the file say now, the request that was made is the one that
/// settles.
async fn replayed(barrier: Barrier) {
    for by_id in [false, true] {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let edited = Edited::new(&f, &mut peer).await;
        drop((peer, host));
        let entry = lose(&f, &edited, barrier).await;

        // The CLI starts its host itself from here on.
        fs::write(&edited.file, r#"[{"pos":0,"len":4,"text":"other"}]"#).unwrap();
        let args = ["--path", "/doc", "--name", "old"];
        commits(&f, &["tree", "rename"], &args);
        let new = created(&commits(&f, &["doc", "create"], &["--path", "/doc"]));
        assert_eq!(entries(&f), from_ref(&entry), "nobody else settles it");
        let io = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
        let limits = deve_protocol::limits::HostLimits::default();
        let mut peer = Peer::connect(io, &limits, f.repo, f.instance())
            .await
            .unwrap();
        peer.call(&common::host::hello()).await.unwrap();
        let before = text(&mut peer, edited.doc).await;
        let durable = !matches!(barrier, Barrier::BeforeCommit);
        assert_eq!(before, if durable { "new base" } else { "base" });

        let told: Told = match by_id {
            true => tell(&f, &["request", "resend"], &[&entry]),
            false => tell(&f, &["doc", "edit"], &edited.args()),
        };
        let settled = told.earlier();
        assert_eq!(settled["receipt"]["state"], "committed");
        assert_eq!(settled["request"]["request_id"], entry[65..]);
        match by_id {
            true => assert_eq!(told.exit, 0, "{told:?}"),
            false => assert_eq!((told.exit, told.code()), (1, "RecoveredPending")),
        }
        assert_eq!(entries(&f).is_empty(), !by_id);
        // A receipt that was there already is the one that is given.
        assert_eq!(settled.get("next_base").is_none(), durable);
        let StatusOutcome::Receipt(receipt) = status_of(&f, &mut peer, &settled["request"]).await
        else {
            panic!("it settled")
        };
        assert_eq!(settled["receipt"]["fingerprint"], id(receipt.fingerprint));
        drop(peer);
        end_host(&f).await;

        let host = f.start();
        let mut peer = host.client().await.0;
        assert_eq!(text(&mut peer, edited.doc).await, "new base", "once");
        assert_eq!(text(&mut peer, new).await, "");
    }
}

#[test]
fn cli_journal_resend() {
    with_cli(replayed(Barrier::AfterCommit));
}

#[test]
fn cli_journal_resend_before_commit() {
    with_cli(replayed(Barrier::BeforeCommit));
}

/// A state root in which a killed publisher left its temporary file is cleaned by the next.
#[test]
fn a_leftover_file_is_not_an_entry() {
    with_cli(async {
        let f = Fixture::initialized();
        let _host = f.start();
        let line = ask(&f, &["doc", "create"], &["--path", "/a"]);
        let mark = f.base.path().join("mark");
        let step = killed(&line, 1, &mark, Path::new("/dev/null"));
        assert_eq!(step.as_deref(), Some("temp-synced"));
        assert_eq!(files(&f, "journal").len(), 1);
        let listed = common::cli::result(ask(&f, &["request", "list"], &["--all"]));
        assert_eq!(listed, serde_json::json!({"entries": [], "unknown": []}));
        assert!(root(&f).join("journal").exists());
        commits(&f, &["doc", "create"], &["--path", "/a"]);
        assert!(files(&f, "journal").is_empty());
    });
}
