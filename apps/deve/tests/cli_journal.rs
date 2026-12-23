//! P7 part 4: what a command does about earlier requests, and the commands on the journal,
//! with the product binary, and a relay that loses what a test wants lost.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, Running, WAIT,
    cli::{ask, asked, last_line, result, root, said},
    faults::{COMMIT_ERRORS, commit_failing, stopped_by},
    host::{command, grant::grant, raw_to},
    reads::{committed, make, node, splice},
    recovery::{Resend, Unresolved, pages},
    relay::{Fate, answered, behind},
    writes::{
        Gate, Lossy, action, commits, copy_store, created, end_host, entries, files, inside, leave,
        listing, request, sent, status_of, tell, text, with_cli,
    },
};
use deve_app::{
    device::{DeviceKey, KeyStore},
    journal::{EntryId, Journal, Target, TargetKind, Want, step::Role},
    state::{self, StateRoot},
};
use deve_model::{
    BranchId, Frontier, IntentId, NodeId, NodeKind,
    json::Encode,
    request::{Command, CommandBase, RequestV1},
    wire::{Call, Empty, Error, FatalDetail, FatalOutcome, StatusOutcome},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::pipe,
    process::Stdio,
    slice::from_ref,
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

fn id(value: impl Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
}

/// A command whose request is lost, before it reaches the host or after.
fn lost(lossy: &Lossy, words: &[&str], args: &[&str]) -> (Value, String) {
    let before = entries(&lossy.front);
    let told = tell(&lossy.front, words, args);
    assert_eq!((told.exit, told.code()), (3, "RequestUnanswered"));
    assert!(told.settled.is_empty());
    let mut now = entries(&lossy.front);
    now.retain(|id| !before.contains(id));
    assert_eq!(now.len(), 1);
    let request = told.last["request"].clone();
    let key = request["creating_key"].as_str().unwrap();
    let number = request["request_id"].as_str().unwrap();
    assert_eq!(now[0], format!("{key}-{number}"));
    (request, now.remove(0))
}

fn names(nodes: &[(String, NodeKind, NodeId)]) -> Vec<&str> {
    let mut names: Vec<_> = nodes.iter().map(|(name, ..)| name.as_str()).collect();
    names.sort();
    names
}

/// The rows of a command on the journal: each entry's ID, state, status and code.
fn rows(result: &Value) -> Vec<(String, String, String, String)> {
    let text = |row: &Value, member: &str| row[member].as_str().unwrap_or("").to_owned();
    let row = |row: &Value| {
        (
            text(row, "id"),
            text(row, "state"),
            text(row, "status"),
            text(row, "code"),
        )
    };
    result["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(row)
        .collect()
}

fn row(id: &str, state: &str, status: &str, code: &str) -> (String, String, String, String) {
    (id.into(), state.into(), status.into(), code.into())
}

/// A create whose reply was lost has its receipt given to the next run, which makes
/// nothing. The run after that is a new action.
#[test]
fn cli_journal_rerun_stops() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.create", false);
        let host = f.start();
        let mut peer = host.client().await.0;
        let front = &lossy.front;
        let create = || tell(front, &["doc", "create"], &["--path", "/a"]);

        let (request, _) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        let nodes = listing(&mut peer, NodeId::ROOT).await;
        assert_eq!(nodes.len(), 1, "it was committed");

        lossy.back();
        let again = create();
        assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
        let settled = again.earlier();
        assert_eq!(settled["request"], request);
        assert_eq!(nodes, [("a".to_owned(), NodeKind::Doc, created(settled))]);
        assert_eq!(settled.get("next_base"), None, "a status has none");
        assert!(entries(front).is_empty());
        assert_eq!(listing(&mut peer, NodeId::ROOT).await, nodes);

        // Once, and only once. What the user asks for now is judged as it is.
        let third = create();
        assert_eq!((third.exit, third.code()), (1, "NameExists"));
        assert_eq!(files(front, "rejected").len(), 1);
        assert_eq!(listing(&mut peer, NodeId::ROOT).await, nodes);
    });
}

/// A host that refuses the first request for ever, and records nothing of it.
fn refusing(f: &mut Fixture, method: &'static str) -> (Fixture, common::relay::Seen) {
    let first = Mutex::new(None);
    behind(f, move |text| {
        let call: Value = serde_json::from_str(text).unwrap();
        if call["method"] != method {
            return Fate::Pass;
        }
        let id = call["params"]["request_id"].clone();
        let mut first = first.lock().unwrap();
        match *first.get_or_insert_with(|| id.clone()) == id {
            true => answered(text, &Error::ClockUnavailable(Empty {})),
            false => Fate::Pass,
        }
    })
}

/// The same action by its input or by its target, while its earlier request stays.
#[test]
fn cli_journal_rerun_guard() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = refusing(&mut f, "tree.delete");
        let host = f.start();
        let mut peer = host.client().await.0;
        let old = make(&f, &mut peer, 300, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let old = id(node(old));

        let delete = |args: &[&str]| tell(&front, &["tree", "delete"], args);
        let refused = delete(&["--path", "/dir"]);
        assert_eq!((refused.exit, refused.code()), (3, "ClockUnavailable"));
        let entry = entries(&front);
        assert_eq!(entry.len(), 1);

        // The path leads to another node now, and the old one is known by its ID. A third
        // way to the old one, a new path, is found once that is looked up.
        let args = ["--path", "/dir", "--name", "old"];
        commits(&front, &["tree", "rename"], &args);
        let new = commits(&front, &["dir", "create"], &["--path", "/dir"]);
        let before = sent(&seen);
        for args in [["--path", "/dir"], ["--id", &old], ["--path", "/old"]] {
            let told = delete(&args);
            assert_eq!(
                (told.exit, told.code()),
                (1, "NeedsConfirmation"),
                "{told:?}"
            );
            assert!(told.last.get("request").is_none(), "nothing was made");
            assert_eq!(told.named(), entry, "it stays, and is named");
            let message = told.last["error"]["message"].as_str().unwrap();
            assert!(message.contains(&entry[0]) && message.contains("--new-action"));
        }
        assert_eq!(entries(&front), entry);
        assert_eq!(listing(&mut peer, NodeId::TRASH).await, []);
        // Each of them sent the old one again, and nothing else.
        let now = sent(&seen);
        assert_eq!(now.len(), before.len() + 3);
        assert!(now[before.len()..].iter().all(|id| entry[0].ends_with(id)));

        // At a terminal it asks. Only a yes goes on.
        for (typed, exit) in [("no\n", 1), ("yes\n", 0)] {
            let args = ["--path", "/dir"];
            let ((code, out, err), shown) = asked(ask(&front, &["tree", "delete"], &args), typed);
            assert_eq!(code, exit, "{out}{err}");
            assert!(shown.contains(&entry[0]), "{shown}");
            assert!(shown.contains("not settled"), "{shown}");
            assert_eq!(out.starts_with("committed: tree.delete"), exit == 0);
            let inside = listing(&mut peer, NodeId::TRASH).await.len();
            assert_eq!(inside, usize::from(exit == 0));
        }
        let trash = listing(&mut peer, NodeId::TRASH).await;
        assert_eq!(trash[0].2, created(&new));

        // `--new-action` says yes beforehand, also for a program.
        let told = delete(&["--id", &old, "--new-action"]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert_eq!(told.own()["receipt"]["state"], "committed");
        assert_eq!(told.named(), entry, "and the old one is still named");
        assert_eq!(listing(&mut peer, NodeId::TRASH).await.len(), 2);
    });
}

/// The guard comes before `--merge`'s own question, and a yes to that is none to the guard.
#[test]
fn a_merge_that_was_refused_is_guarded_too() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, _) = refusing(&mut f, "doc.edit");
        let host = f.start();
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        let old = splice(&f, &mut peer, 301, node(doc), doc, (0, 0), "one").await;
        splice(&f, &mut peer, 302, node(doc), old, (0, 3), "two").await;
        let file = f.base.path().join("splices");
        fs::write(&file, r#"[{"pos":0,"len":3,"text":"ONE"}]"#).unwrap();
        let base = format!("heads:{}", id(old));
        let file = file.to_str().unwrap();
        let args = [
            "--path",
            "/doc",
            "--base",
            &base,
            "--splices",
            file,
            "--merge",
        ];
        let merge = || ask(&front, &["doc", "edit"], &args);

        let ((exit, _, err), shown) = asked(merge(), "yes\n");
        assert_eq!(exit, 3, "{err}");
        assert!(shown.contains("Merge into"), "{shown}");
        assert!(
            err.starts_with("deve doc edit: ClockUnavailable\n"),
            "{err}"
        );
        let ((exit, _, err), shown) = asked(merge(), "no\n");
        assert_eq!(exit, 1);
        assert!(
            err.starts_with("deve doc edit: NeedsConfirmation\n"),
            "{err}"
        );
        assert!(!shown.contains("Merge into"), "{shown}");
        assert_eq!(entries(&front).len(), 1);
        assert_eq!(text(&mut peer, node(doc)).await, "two");

        let mut again = merge();
        again.arg("--new-action");
        let ((exit, _, err), shown) = asked(again, "yes\n");
        assert_eq!(exit, 0, "{err}");
        assert!(shown.contains("Merge into"), "{shown}");
        assert!(text(&mut peer, node(doc)).await.contains("ONE"));
    });
}

/// An entry of another action is named, and nothing more.
#[test]
fn cli_journal_own_action() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.create", true);
        let host = f.start();
        let mut peer = host.client().await.0;
        let front = &lossy.front;
        lossy.back();
        commits(front, &["dir", "create"], &["--path", "/dir"]);
        lossy.arm();
        let (request, entry) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        lossy.back();

        let other = tell(front, &["doc", "create"], &["--path", "/dir/b"]);
        assert_eq!(other.exit, 0, "{other:?}");
        let missing = tell(front, &["tree", "delete"], &["--path", "/none"]);
        assert_eq!((missing.exit, missing.code()), (1, "PathNotFound"));
        for told in [&other, &missing] {
            let notices = &told.last["notices"];
            assert_eq!(notices["orphaned"], 1, "{told:?}");
            let named = &notices["entries"][0];
            assert_eq!(named["id"], entry);
            assert_eq!(named["method"], "doc.create");
            assert_eq!(named["input"], "/a");
            let parent = json!({"kind": "parent", "id": id(NodeId::ROOT)});
            assert_eq!(named["target"], parent);
            assert!(named["created"].is_string() || named["created"].is_u64());
        }
        let status = status_of(&f, &mut peer, &request).await;
        assert_eq!(status, StatusOutcome::Unknown);
        assert_eq!(entries(front), from_ref(&entry));

        // For people it is one line, after the answer. A read only counts.
        let (_, _, err) = said(ask(front, &["tree", "delete"], &["--path", "/none"]));
        let line = err.lines().last().unwrap();
        let expected = "deve: not settled: doc.create --path-encoded '/a' of ";
        assert!(line.starts_with(expected), "{err}");
        let way = format!("`deve request resend {entry}`");
        assert!(line.ends_with(&way), "{err}");
        let (exit, _, err) = said(ask(front, &["repo", "status"], &[]));
        assert_eq!((exit, err.lines().count()), (0, 1), "{err}");
        assert!(err.contains("`deve request list`"), "{err}");
        let mut read = ask(front, &["repo", "status"], &[]);
        read.arg("--json");
        let (_, line) = last_line(read);
        assert_eq!(line["notices"], json!({"orphaned": 1}));
    });
}

/// `request resend` shows a result and leaves it to the action it belongs to.
#[test]
fn cli_journal_result_waits() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.create", true);
        let host = f.start();
        let mut peer = host.client().await.0;
        let front = &lossy.front;
        let (request, entry) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        lossy.back();
        let resend = || tell(front, &["request", "resend"], &[&entry]);
        // The first settles it, and the second only asks.
        for _ in 0..2 {
            let shown = resend();
            assert_eq!(shown.exit, 0, "{shown:?}");
            assert_eq!(shown.earlier()["request"], request);
            let expected = row(&entry, "orphaned", "committed", "");
            assert_eq!(rows(&shown.last["result"]), [expected]);
            assert_eq!(entries(front), from_ref(&entry));
        }
        assert_eq!(sent(&lossy.seen).len(), 2, "lost once, and sent once more");
        let (_, out, _) = said(ask(front, &["request", "resend"], &["--all"]));
        assert!(
            out.contains(&format!("`deve request abandon {entry}`")),
            "{out}"
        );

        let create = || tell(front, &["doc", "create"], &["--path", "/a"]);
        let again = create();
        assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
        assert_eq!(again.earlier()["request"], request);
        assert!(entries(front).is_empty());
        assert_eq!(create().code(), "NameExists", "it is a new action now");
        assert_eq!(names(&listing(&mut peer, NodeId::ROOT).await), ["a"]);
        let gone = resend();
        assert_eq!((gone.exit, gone.code()), (1, "EntryNotFound"));
    });
}

fn base(intent: u8) -> CommandBase {
    CommandBase {
        branch: BranchId::MAIN,
        base: Frontier::root(),
        intent: IntentId([intent; 16]),
    }
}

/// Leave a create of a document that was never sent.
fn create_left(f: &Fixture, number: u8, name: &str, created: Option<u64>) -> String {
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

#[test]
fn cli_journal_order() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let _host = f.start();
        // Two of one second, whose names are in the other order, one without a time, and
        // one of a clock that was set back.
        let left = [
            create_left(&front, 0x39, "a", Some(1_800_000_000)),
            create_left(&front, 0x31, "b", Some(1_800_000_000)),
            create_left(&front, 0x35, "c", None),
            create_left(&front, 0x33, "d", Some(1_700_000_000)),
        ];
        let listed = result(ask(&front, &["request", "list"], &[]));
        let ids: Vec<_> = rows(&listed).into_iter().map(|(id, ..)| id).collect();
        assert_eq!(ids, left);
        assert_eq!(listed["entries"][2].get("created"), None);

        let told = tell(&front, &["request", "resend"], &["--all"]);
        assert_eq!(told.exit, 0, "{told:?}");
        let numbers = [0x39, 0x31, 0x35, 0x33].map(|n: u8| format!("{n:02x}").repeat(16));
        assert_eq!(sent(&seen), numbers);
        let given: Vec<_> = told
            .settled
            .iter()
            .map(|settled| settled["request"]["request_id"].as_str().unwrap())
            .collect();
        assert_eq!(given, numbers);

        // The next create in that directory is the same action as all of them. It gives
        // every result, and makes nothing.
        let next = tell(&front, &["doc", "create"], &["--path", "/e"]);
        assert_eq!((next.exit, next.code()), (1, "RecoveredPending"));
        assert_eq!(next.settled.len(), 4);
        assert!(entries(&front).is_empty());
        assert_eq!(sent(&seen).len(), 4);
    });
}

/// While one command waits for its answer.
#[test]
fn cli_journal_in_flight() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let gate = Gate::new(&mut f, "doc.create");
        let host = f.start();
        let mut peer = host.client().await.0;
        make(&f, &mut peer, 300, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let front = &gate.front;
        let create = |args: &[&str]| {
            let mut create = ask(front, &["doc", "create"], &["--path", "/a", "--json"]);
            create.args(args);
            create
        };
        let first = Running::spawn(create(&[]));
        gate.arrived();
        let entry = entries(front);
        assert_eq!(entry.len(), 1);
        let entry = &entry[0];

        let listed = result(ask(front, &["request", "list"], &["--status"]));
        assert_eq!(rows(&listed), [row(entry, "in_flight", "", "")]);
        for args in [&entry[..], "--all"] {
            let told = tell(front, &["request", "resend"], &[args]);
            assert_eq!((told.exit, told.code()), (3, "RequestInFlight"));
            assert_eq!(
                rows(&told.last["result"]),
                [row(entry, "in_flight", "", "")]
            );
        }
        let told = tell(front, &["request", "abandon"], &[entry]);
        assert_eq!((told.exit, told.code()), (1, "RequestInFlight"));
        // Another action passes it, and does not name it.
        let args = ["--path", "/dir", "--name", "new"];
        let other = tell(front, &["tree", "rename"], &args);
        assert_eq!(other.exit, 0, "{other:?}");
        assert_eq!(other.last["notices"], json!({"orphaned": 0}));

        // A re-run waits up to its bound, and has made nothing then.
        let started = Instant::now();
        let late = tell(
            front,
            &["doc", "create"],
            &["--path", "/a", "--deadline-ms", "1500"],
        );
        assert!(started.elapsed() >= Duration::from_millis(1500));
        assert_eq!((late.exit, late.code()), (1, "RequestInFlight"));
        assert!(late.last.get("request").is_none());
        assert_eq!(entries(front), from_ref(entry));

        // And without a bound it goes on once the first has ended.
        let (waits, waiting) = mpsc::channel();
        let second = inside(&create(&[]), move |step| {
            if step == "Open" {
                waits.send(()).unwrap();
            }
        });
        waiting.recv_timeout(WAIT).unwrap();
        gate.open();
        let out = first.output(Instant::now() + WAIT);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let (exit, out) = second.join().unwrap();
        assert_eq!(exit, 1);
        let last: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
        assert_eq!(last["error"]["code"], "NameExists", "it ran: {out}");
        assert!(!out.contains("\"recovered\":true"), "{out}");
        assert_eq!(names(&listing(&mut peer, NodeId::ROOT).await), ["a", "new"]);
        assert_eq!(sent(&gate.seen).len(), 3);
    });
}

/// Three ways to damage an entry, and what each command does with it.
#[test]
fn cli_journal_corrupt_entry() {
    with_cli(async {
        for damage in ["request", "id", "name", "head"] {
            let mut f = Fixture::initialized();
            let (front, seen) = behind(&mut f, |_| Fate::Pass);
            let host = f.start();
            let mut peer = host.client().await.0;
            make(&f, &mut peer, 300, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
            let mut entry = create_left(&front, 9, "a", Some(1_800_000_000));
            let journal = root(&front).join("journal");
            let path = journal.join(format!("{entry}.req"));
            let mut bytes = fs::read(&path).unwrap();
            let at = |bytes: &[u8], what: &[u8]| {
                let mut at = bytes.windows(what.len());
                at.position(|window| window == what).unwrap()
            };
            match damage {
                // The document's name in the canonical request, the last one there.
                "request" => {
                    let n = bytes.len() - 33;
                    bytes[n] ^= 1;
                    fs::write(&path, &bytes).unwrap();
                }
                // Another number, and a checksum that fits.
                "id" => {
                    let n = at(&bytes, &[9; 16]);
                    bytes[n..n + 16].fill(8);
                    let end = bytes.len() - 32;
                    let checksum = Sha256::digest(&bytes[..end]);
                    bytes[end..].copy_from_slice(&checksum);
                    fs::write(&path, &bytes).unwrap();
                }
                "name" => {
                    entry = format!("{}{}", &entry[..65], "08".repeat(16));
                    fs::rename(&path, journal.join(format!("{entry}.req"))).unwrap();
                }
                _ => fs::write(&path, &bytes[..40]).unwrap(),
            }
            let path = journal.join(format!("{entry}.req"));
            let kept = fs::read(&path).unwrap();

            for args in [&[][..], &["--status"], &["--all"]] {
                let listed = result(ask(&front, &["request", "list"], args));
                let expected = row(&entry, "orphaned", "", "JournalCorrupt");
                assert_eq!(rows(&listed), [expected], "{damage}");
            }
            for args in [&entry[..], "--all"] {
                let told = tell(&front, &["request", "resend"], &[args]);
                assert_eq!((told.exit, told.code()), (3, "JournalCorrupt"), "{damage}");
            }
            let other = tell(&front, &["doc", "create"], &["--path", "/dir/b"]);
            assert_eq!(other.exit, 0, "{damage}: {other:?}");
            assert_eq!(other.named(), from_ref(&entry));
            let corrupt = other.last["notices"]["entries"][0].get("corrupt");
            assert_eq!(corrupt.is_some(), damage == "head", "only the head is read");
            assert_eq!(sent(&seen).len(), 1, "{damage}: only the other one");
            assert!(fs::read(&path).unwrap() == kept, "{damage}");

            // The same action may be another one's repetition, as far as the head says so.
            let same = tell(&front, &["doc", "create"], &["--path", "/a"]);
            match damage {
                "head" => assert_eq!(same.exit, 0, "{same:?}"),
                _ => assert_eq!((same.exit, same.code()), (1, "NeedsConfirmation")),
            }
            let gone = tell(&front, &["request", "abandon"], &[&entry]);
            assert_eq!(gone.exit, 0, "{damage}: {gone:?}");
            assert_eq!(gone.last["result"]["state"], "removed");
            assert!(entries(&front).is_empty() && files(&front, "rejected").is_empty());
        }
    });
}

/// `cli_journal_foreign_entry`: the device has another key now.
#[test]
fn an_entry_of_another_key_is_only_sent_under_that_key() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.create", false);
        let host = f.start();
        let mut peer = host.client().await.0;
        let new = f.base.path().join("new");
        let key = DeviceKey::open_or_create(&new).unwrap().public_key();
        let granted = f.entry(2, &grant(f.repo, key, 2, [f.genesis()].into()));
        committed(peer.call(&Call::EntrySubmit(granted)).await.unwrap());
        make(&f, &mut peer, 300, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let (_, entry) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        lossy.back();
        drop((peer, host));

        let Lossy { front, seen, .. } = lossy;
        let old = std::mem::replace(&mut f.device, new.clone());
        let host = f.start();
        let front = Fixture {
            device: new,
            ..front
        };
        let listed = result(ask(&front, &["request", "list"], &["--status"]));
        let expected = row(&entry, "orphaned", "", "JournalKeyUnavailable");
        assert_eq!(rows(&listed), [expected]);
        let told = tell(&front, &["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "JournalKeyUnavailable"));
        let other = tell(&front, &["doc", "create"], &["--path", "/dir/b"]);
        assert_eq!((other.exit, other.named()), (0, vec![entry.clone()]));
        let same = tell(&front, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((same.exit, same.code()), (1, "NeedsConfirmation"));
        let number = &entry[65..];
        let times = || sent(&seen).iter().filter(|&id| id == number).count();
        assert_eq!(times(), 1, "the one that was lost");

        // With the old key at hand the CLI proves it, and is told the result.
        let with_old = Fixture {
            device: old,
            ..front
        };
        let told = tell(&with_old, &["request", "resend"], &[&entry]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert_eq!(told.earlier()["request"]["creating_key"], entry[..64]);
        assert_eq!(times(), 1, "it was known");
        assert!(seen.methods().contains(&"session.bind".to_owned()));

        // Without it nobody can be asked, and it can be given up.
        let front = Fixture {
            device: f.device.clone(),
            ..with_old
        };
        let gone = tell(&front, &["request", "abandon"], &[&entry]);
        assert_eq!(gone.exit, 0, "{gone:?}");
        assert!(gone.settled.is_empty(), "its result is out of reach");
        assert!(entries(&front).is_empty());
        drop(host);
    });
}

/// `cli_journal_foreign_entry`: the store has another place now.
#[test]
fn an_entry_of_another_place_is_never_sent() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.create", true);
        let host = f.start();
        let mut peer = host.client().await.0;
        make(&f, &mut peer, 300, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let (_, entry) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        drop((peer, host));

        let there = f.instance();
        let moved = f.base.path().join("moved");
        fs::rename(&f.store, &moved).unwrap();
        f.store = moved;
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let front = Fixture {
            base: lossy.front.base,
            ..front
        };
        let _host = f.start();
        assert_eq!(rows(&result(ask(&front, &["request", "list"], &[]))), []);
        for args in [&["--all"][..], &["--all", "--status"]] {
            let all = result(ask(&front, &["request", "list"], args));
            let expected = row(&entry, "orphaned", "", "JournalInstanceMismatch");
            assert_eq!(rows(&all), [expected]);
            assert_eq!(all["entries"][0]["instance"], id(&there));
        }
        let told = tell(&front, &["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "JournalInstanceMismatch"));
        assert_eq!(seen.methods(), Vec::<String>::new(), "nobody was asked");
        // Its action is another store's, so nothing here is its repetition, or named.
        for path in ["/dir/b", "/a"] {
            let other = tell(&front, &["doc", "create"], &["--path", path]);
            assert_eq!((other.exit, other.named().len()), (0, 0), "{other:?}");
        }
        assert!(sent(&seen).iter().all(|id| *id != entry[65..]));
        let gone = tell(&front, &["request", "abandon"], &[&entry]);
        assert_eq!(gone.exit, 0, "{gone:?}");
        assert!(entries(&front).is_empty());
    });
}

/// A conflict over six hundred splices has a detail of more than a page.
#[test]
fn cli_journal_rejected_record() {
    with_cli(async {
        const SPLICES: usize = 600;
        let mut f = Fixture::initialized();
        // The first page is refused, as after a restore: the receipt is asked for again.
        let refused = Mutex::new(false);
        let (front, seen) = behind(&mut f, move |text| {
            let page = text.contains("\"method\":\"request.detail\"");
            match page && !std::mem::replace(&mut *refused.lock().unwrap(), page) {
                true => answered(text, &Error::PageCursorInvalidReceiptChanged(Empty {})),
                false => Fate::Pass,
            }
        });
        let host = f.start();
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        let whole: &'static str = "ab".repeat(SPLICES).leak();
        let old = splice(&f, &mut peer, 301, node(doc), doc, (0, 0), whole).await;
        let length = whole.len() as u32;
        splice(&f, &mut peer, 302, node(doc), old, (0, length), "gone").await;
        let splices: Vec<Value> = (0..SPLICES)
            .map(|n| json!({"pos": 2 * n, "len": 1, "text": "x"}))
            .collect();
        let file = f.base.path().join("splices");
        fs::write(&file, serde_json::to_string(&splices).unwrap()).unwrap();
        let base = format!("heads:{}", id(old));
        let file = file.to_str().unwrap();
        let args = ["--path", "/doc", "--base", &base, "--splices", file];
        let told = tell(&front, &["doc", "edit"], &args);
        assert_eq!(told.exit, 1);
        assert!(told.code().starts_with("BaseConflict:"), "{told:?}");
        let settled = told.own();
        assert!(settled.get("detail").is_none(), "it is not inline");

        // The host's own detail, page by page, by a raw client.
        let StatusOutcome::Receipt(receipt) = status_of(&f, &mut peer, &settled["request"]).await
        else {
            panic!("a rejection is a receipt")
        };
        assert!(receipt.detail_bytes > 1 << 16 && receipt.detail.is_none());
        let write = Unresolved {
            creating_key: f.key(),
            id: receipt.request_id,
            digest: receipt.digest,
            // It is only asked about.
            bytes: Resend::Call(&Call::RepoStatus(Empty {})),
        };
        let mut raw = raw_to(&f).await;
        let (code, digest) = (settled["receipt"]["state"].clone(), receipt.digest);
        let detail = pages(&mut raw, &write, *receipt).await.unwrap().detail;

        let records = files(&front, "rejected");
        assert_eq!(records.len(), 1, "{code}");
        let path = root(&front).join("rejected").join(&records[0]);
        assert_eq!(settled["record"], path.to_str().unwrap());
        let record = fs::read(&path).unwrap();
        let (body, checksum) = record.split_at(record.len() - 32);
        assert_eq!(Sha256::digest(body)[..], *checksum);
        let checksum: String = checksum.iter().map(|byte| format!("{byte:02x}")).collect();
        let key = settled["request"]["creating_key"].as_str().unwrap();
        let number = settled["request"]["request_id"].as_str().unwrap();
        assert_eq!(records[0], format!("{key}-{number}-{checksum}.rej"));
        assert!(body.ends_with(&detail), "the whole detail");
        // The entry as it was: whole, by its own checksum, and with the request's digest.
        let length = u32::from_be_bytes(body[2..6].try_into().unwrap()) as usize;
        let (entry, own) = body[6..6 + length].split_at(length - 32);
        assert_eq!(Sha256::digest(entry)[..], *own);
        assert!(entry.windows(32).any(|window| window == digest));

        assert!(entries(&front).is_empty());
        assert_eq!(text(&mut peer, node(doc)).await, "gone");
        let methods = seen.methods();
        let detail = |method: &&String| *method == "request.detail";
        let first = methods.iter().position(|method| method == "request.detail");
        assert_eq!(methods[first.unwrap() + 1], "request.status");
        assert_eq!(methods.iter().filter(detail).count(), 3, "{methods:?}");
        let (_, out, _) = said(ask(&front, &["doc", "edit"], &args));
        assert!(
            out.contains("too long to show here: the record has it"),
            "{out}"
        );
    });
}

/// The store goes back to before the request, whose result was shown but not taken.
#[test]
fn cli_journal_restored_store() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let backup = f.base.path().join("backup");
        copy_store(&f.store, &backup);
        let lossy = Lossy::new(&mut f, "doc.create", false);
        let host = f.start();
        let front = &lossy.front;
        let (request, entry) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        lossy.back();
        let shown = tell(front, &["request", "resend"], &[&entry]);
        assert_eq!(shown.exit, 0, "{shown:?}");
        drop(host);

        fs::rename(&f.store, f.base.path().join("replaced")).unwrap();
        fs::rename(&backup, &f.store).unwrap();
        let host = f.start();
        let mut peer = host.client().await.0;
        assert_eq!(listing(&mut peer, NodeId::ROOT).await, []);
        let again = tell(front, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
        let settled = again.earlier();
        assert_eq!(settled["request"], request);
        let nodes = listing(&mut peer, NodeId::ROOT).await;
        assert_eq!(nodes, [("a".to_owned(), NodeKind::Doc, created(settled))]);
        assert!(settled["next_base"].is_object(), "it was settled anew");
        assert!(entries(front).is_empty());
    });
}

#[test]
fn cli_journal_abandon_unknown() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.create", true);
        let host = f.start();
        let mut peer = host.client().await.0;
        let (request, entry) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        lossy.back();
        let mut front = lossy.front;
        let abandon = |front: &Fixture| tell(front, &["request", "abandon"], &[&entry]);
        let told = abandon(&front);
        assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        let message = told.last["error"]["message"].as_str().unwrap();
        let way = format!("deve request resend {entry}");
        assert!(message.contains(&way), "{message}");
        assert_eq!(entries(&front), from_ref(&entry));
        let status = status_of(&f, &mut peer, &request).await;
        assert_eq!(status, StatusOutcome::Unknown);

        // Nor without an answer: nobody knows what became of it.
        let open = front.base.path().join("open");
        common::private(&open);
        common::mode(&open, 0o755);
        let run = std::mem::replace(&mut front.run, open);
        let told = abandon(&front);
        assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        let message = told.last["error"]["message"].as_str().unwrap();
        assert!(message.contains("EndpointRefused"), "{message}");
        assert_eq!(entries(&front), from_ref(&entry));
        front.run = run;

        // Settled, it goes, and its result is given a last time.
        tell(&front, &["request", "resend"], &[&entry]);
        let told = abandon(&front);
        assert_eq!(told.exit, 0, "{told:?}");
        assert_eq!(told.earlier()["receipt"]["state"], "committed");
        assert_eq!(told.last["result"]["state"], "removed");
        assert!(entries(&front).is_empty());
        assert_eq!(names(&listing(&mut peer, NodeId::ROOT).await), ["a"]);
        assert_eq!(abandon(&front).code(), "EntryNotFound");
    });
}

/// A signed entry waits for one that this store does not have.
#[test]
fn cli_journal_abandon_waiting() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let missing = grant(f.repo, f.key(), 2, [f.genesis()].into());
        let missing = deve_ledger::op_id(deve_ledger::parse_frame(&missing).unwrap().body);
        let frame = grant(f.repo, f.key(), 3, [missing].into());
        let frames = [&frame[..]];
        let signed = RequestV1::signed_entry(f.repo, &frames).unwrap();
        let grantee = Target {
            kind: TargetKind::Grantee,
            id: f.key().0.to_vec(),
        };
        let action = action(&f, "grant", Some(grantee), None);
        let digest = signed.digest();
        let entry = leave(&f, &action, 7, Some(1_800_000_000), signed.encode());

        let told = tell(&f, &["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "RequestWaiting"));
        assert_eq!(told.last["error"]["detail"]["count"], 1, "{told:?}");
        let expected = row(&entry, "orphaned", "waiting", "RequestWaiting");
        assert_eq!(rows(&told.last["result"]), [expected]);
        let listed = result(ask(&f, &["request", "list"], &["--status"]));
        assert_eq!(rows(&listed), [row(&entry, "orphaned", "waiting", "")]);
        assert_eq!(listed["entries"][0]["target"]["kind"], "grantee");

        let told = tell(&f, &["request", "abandon"], &[&entry]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert!(told.settled.is_empty());
        let listed = result(ask(&f, &["request", "list"], &["--all"]));
        assert_eq!(rows(&listed), []);
        let request = json!({
            "creating_key": id(f.key()),
            "request_id": "07".repeat(16),
            "digest": id(digest),
        });
        let status = status_of(&f, &mut peer, &request).await;
        assert_eq!(
            status,
            StatusOutcome::Waiting,
            "the claim stays with the host"
        );
    });
}

#[test]
fn cli_journal_list() {
    with_cli(async {
        let mut f = Fixture::initialized();
        // Nothing is made for it, and no host is started.
        let none = result(ask(&f, &["request", "list"], &["--status"]));
        assert_eq!(none, json!({"entries": [], "unknown": []}));
        assert!(!root(&f).exists() && !f.socket().exists());

        let lossy = Lossy::new(&mut f, "doc.create", false);
        let host = f.start();
        let front = &lossy.front;
        let now = || {
            let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            since.unwrap().as_secs()
        };
        let before = now();
        let (_, entry) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        let after = now();
        let hellos = lossy.seen.methods().len();
        let listed = result(ask(front, &["request", "list"], &[]));
        assert_eq!(rows(&listed), [row(&entry, "orphaned", "", "")]);
        let shown = &listed["entries"][0];
        assert_eq!(shown["method"], "doc.create");
        assert_eq!(shown["input"], "/a");
        let created: u64 = shown["created"].as_str().unwrap().parse().unwrap();
        assert!((before..=after).contains(&created));
        assert_eq!(lossy.seen.methods().len(), hellos, "nobody was asked");

        lossy.back();
        let told = tell(front, &["request", "list"], &["--status"]);
        assert_eq!(told.exit, 0);
        assert_eq!(told.earlier()["receipt"]["state"], "committed");
        let expected = row(&entry, "orphaned", "committed", "");
        assert_eq!(rows(&told.last["result"]), [expected]);
        assert_eq!(entries(front), from_ref(&entry), "and it stays");

        // What is not the journal's is named, and left alone.
        let journal = root(front).join("journal");
        fs::write(journal.join("notes\n.txt"), "mine").unwrap();
        common::private(&root(front).join("rejected"));
        fs::write(root(front).join("rejected/other"), "mine").unwrap();
        let listed = result(ask(front, &["request", "list"], &[]));
        let unknown = json!(["journal/notes\n.txt", "rejected/other"]);
        assert_eq!(listed["unknown"], unknown);
        let (exit, out, err) = said(ask(front, &["request", "list"], &[]));
        assert_eq!((exit, &err[..]), (0, ""));
        let lines: Vec<_> = out.lines().collect();
        let first = format!("orphaned {entry} doc.create --path-encoded '/a' of ");
        assert!(lines[0].starts_with(&first), "{out}");
        assert_eq!(lines[1], "not of the journal: journal/notes\\n.txt");
        assert_eq!(lines.len(), 3, "{out}");
        assert_eq!(fs::read(journal.join("notes\n.txt")).unwrap(), b"mine");
        drop(host);
    });
}

/// Nobody can read the result, so it is given again.
#[test]
fn cli_journal_result_unprinted() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let mut expected = Vec::new();
        for (n, form) in [&["--json"][..], &[]].iter().enumerate() {
            let path = format!("/{n}");
            let mut create = ask(&f, &["doc", "create"], &["--path", &path]);
            create.args(*form);
            let unheard = |mut command: std::process::Command| {
                let (reader, writer) = pipe().unwrap();
                drop(reader);
                command.stdout(writer).stderr(Stdio::piped());
                let out = command.spawn().unwrap().wait_with_output().unwrap();
                (out.status.code(), String::from_utf8(out.stderr).unwrap())
            };
            let (exit, err) = unheard(create);
            assert_eq!(exit, Some(3));
            assert_eq!(err.is_empty(), !form.is_empty(), "{err}");
            let left = entries(&f);
            assert_eq!(left.len(), 1);
            expected.push(n.to_string());
            assert_eq!(names(&listing(&mut peer, NodeId::ROOT).await), expected);
            // Nor can the commands on the journal give it to nobody.
            for command in ["resend", "abandon"] {
                let (exit, _) = unheard(ask(&f, &["request", command], &[&left[0]]));
                assert_eq!(exit, Some(3), "{command}");
                assert_eq!(entries(&f), left);
            }

            let again = tell(&f, &["doc", "create"], &["--path", &path]);
            assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
            let settled = again.earlier();
            assert_eq!(settled["request"]["request_id"], left[0][65..]);
            let nodes = listing(&mut peer, NodeId::ROOT).await;
            let node = nodes.iter().find(|(name, ..)| *name == n.to_string());
            assert_eq!(node.unwrap().2, created(settled));
            assert!(entries(&f).is_empty());
        }
    });
}

/// A commit that reports an error, before it is durable or after, ends that host. The same
/// command asks the next one, and sends its request again only where it is not known.
#[test]
fn cli_journal_commit_error_resend() {
    with_cli(async {
        for error in COMMIT_ERRORS {
            let f = Fixture::initialized();
            let host = commit_failing(&f, error);
            let told = tell(&f, &["doc", "create"], &["--path", "/a"]);
            assert_eq!(told.exit, 0, "{error:?}: {told:?}");
            let settled = told.own();
            let _ = stopped_by(host);
            assert!(entries(&f).is_empty());
            // The product host that the CLI started, and then a fresh one.
            end_host(&f).await;
            let host = f.start();
            let mut peer = host.client().await.0;
            let nodes = listing(&mut peer, NodeId::ROOT).await;
            let expected = [("a".to_owned(), NodeKind::Doc, created(settled))];
            assert_eq!(nodes, expected, "{error:?}");
        }
    });
}

/// Another request got the same ID first. The entry can never settle, and only `abandon`
/// takes it out, with a record of what it was.
#[test]
fn a_request_whose_id_was_used_is_only_given_up() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let host = f.start();
        let mut peer = host.client().await.0;
        let entry = create_left(&front, 9, "a", None);
        let other = Command::DirCreate {
            parent: NodeId::ROOT,
            base: base(9),
            name: "other",
        };
        committed(
            peer.call(&Call::Command(command(&f, 9, other)))
                .await
                .unwrap(),
        );
        let told = tell(&front, &["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "RequestConflict"));
        let same = tell(&front, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((same.exit, same.code()), (1, "NeedsConfirmation"));
        assert_eq!(sent(&seen), Vec::<String>::new());

        let told = tell(&front, &["request", "abandon"], &[&entry]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert!(told.settled.is_empty(), "it is no receipt");
        assert_eq!(told.last["result"]["code"], "RequestConflict");
        let records = files(&front, "rejected");
        assert_eq!(records.len(), 1);
        let record = root(&front).join("rejected").join(&records[0]);
        assert_eq!(told.last["result"]["record"], record.to_str().unwrap());
        assert!(entries(&front).is_empty());
        assert_eq!(names(&listing(&mut peer, NodeId::ROOT).await), ["other"]);
    });
}

/// A lost connection is made again three times, and each time the question comes first.
#[test]
fn a_lost_reply_is_asked_for_three_times() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.create", false);
        let _host = f.start();
        lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        let methods = lossy.seen.methods();
        let at = methods.iter().position(|method| method == "doc.create");
        let again = ["hello", "request.status"].repeat(3);
        assert_eq!(methods[at.unwrap() + 1..], again);
    });
}

/// A store that a new host finds damaged again is not asked a third time.
#[test]
fn a_store_that_stays_damaged_is_reported() {
    with_cli(async {
        for times in [1, 2] {
            let mut f = Fixture::initialized();
            let left = Mutex::new(times);
            let (front, seen) = behind(&mut f, move |text| {
                let mut left = left.lock().unwrap();
                let about = ["doc.create", "request.status"];
                let about = about.map(|word| format!("\"method\":\"{word}\""));
                if *left == 0 || !about.iter().any(|word| text.contains(word)) {
                    return Fate::Pass;
                }
                *left -= 1;
                // Only the answer to a write says what became of it.
                let outcome = text.contains("doc.create").then_some(FatalOutcome::Unknown);
                answered(text, &Error::StoreCorrupt(FatalDetail { outcome }))
            });
            let _host = f.start();
            let told = tell(&front, &["doc", "create"], &["--path", "/a"]);
            if times == 1 {
                assert_eq!(told.exit, 0, "{told:?}");
                assert_eq!(told.own()["receipt"]["state"], "committed");
                continue;
            }
            assert_eq!((told.exit, told.code()), (3, "StoreCorrupt"));
            let message = told.last["error"]["message"].as_str().unwrap();
            assert!(message.contains("restore a backup"), "{message}");
            assert!(message.contains("deve recover --store"), "{message}");
            assert_eq!(entries(&front).len(), 1);
            let methods = seen.methods();
            assert_eq!(methods[methods.len() - 2..], ["hello", "request.status"]);
            let hellos = methods.iter().filter(|method| *method == "hello");
            assert_eq!(hellos.count(), 2, "one reconnection: {methods:?}");
        }
    });
}

/// A bound that runs out while an earlier request is asked about leaves it as it is.
#[test]
fn a_resend_out_of_time_leaves_the_entry() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, _) = behind(&mut f, |text| {
            match text.contains("\"method\":\"request.status\"") {
                true => Fate::Hold,
                false => Fate::Pass,
            }
        });
        let _host = f.start();
        let entry = create_left(&front, 0x31, "a", None);
        let late = |words: &[&str], args: &[&str]| {
            tell(&front, words, &[args, &["--deadline-ms", "1500"]].concat())
        };
        let told = late(&["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "DeadlineExceeded"));
        let told = late(&["request", "abandon"], &[&entry]);
        assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        // The command's own request is not made yet.
        let told = late(&["doc", "create"], &["--path", "/a"]);
        assert_eq!((told.exit, told.code()), (1, "DeadlineExceeded"));
        assert_eq!(entries(&front), [entry]);
    });
}

/// The wait for entries of the same action has one bound for all of them.
#[test]
#[ignore = "heavy: it waits for half a minute"]
fn a_rerun_waits_half_a_minute_in_all() {
    with_cli(async {
        let f = Fixture::initialized();
        let _host = f.start();
        let state = StateRoot::open(&state::root(&root(&f)).unwrap()).unwrap();
        let held: Vec<String> = [0x31, 0x32]
            .map(|n| create_left(&f, n, &format!("{n}"), None))
            .into();
        // Two locks that nobody gives back, as two processes would have them.
        let mut journals = [
            Journal::open(&state).unwrap(),
            Journal::open(&state).unwrap(),
        ];
        let works: Vec<_> = journals
            .iter_mut()
            .zip(&held)
            .map(|(journal, id)| {
                let id = EntryId::parse(id).unwrap();
                let mut work = journal.work(id, Role::Resend, Instant::now());
                assert!(matches!(work.run().unwrap(), Want::Status(_)));
                work
            })
            .collect();
        let started = Instant::now();
        let create = ask(&f, &["doc", "create"], &["--path", "/a", "--json"]);
        let out = Running::spawn(create).output(started + Duration::from_secs(50));
        let took = started.elapsed();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let out = String::from_utf8(out.stdout).unwrap();
        assert!(out.contains("RequestInFlight"), "{out}");
        let half = Duration::from_secs(30);
        assert!(took >= half && took < half + WAIT, "{took:?}");
        drop(works);
    });
}

/// Where the journal cannot be read, nobody knows what is in it: every command that looks
/// stops. Where a record cannot be written, its entry stays.
#[test]
fn a_journal_out_of_reach_stops_a_command() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let host = f.start();
        let mut peer = host.client().await.0;
        make(&f, &mut peer, 300, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let entry = create_left(&front, 0x31, "a", None);
        let journal = root(&front).join("journal");
        let file = journal.join(format!("{entry}.req"));
        for (place, mode, code) in [
            (&journal, 0o755, "StateInsecure"),
            (&file, 0o000, "StateIo"),
        ] {
            let before = fs::metadata(place).unwrap().permissions();
            common::mode(place, mode);
            for (words, args) in [
                (&["doc", "create"][..], &["--path", "/dir/b"][..]),
                (&["repo", "status"], &[]),
                (&["request", "list"], &[]),
                (&["request", "resend"], &["--all"]),
                (&["request", "abandon"], &[&entry]),
            ] {
                let told = tell(&front, words, args);
                assert_eq!((told.exit, told.code()), (1, code), "{words:?}: {told:?}");
            }
            fs::set_permissions(place, before).unwrap();
        }
        assert!(sent(&seen).is_empty());
        tell(&front, &["request", "abandon"], &[&entry]);
        tell(&front, &["request", "resend"], &[&entry]);

        let rejected = root(&front).join("rejected");
        common::private(&rejected);
        common::mode(&rejected, 0o755);
        let create = || tell(&front, &["doc", "create"], &["--path", "/dir"]);
        let told = create();
        assert_eq!(
            (told.exit, told.code()),
            (1, "RecoveredPending"),
            "{told:?}"
        );
        let told = create();
        assert_eq!((told.exit, told.code()), (3, "StateInsecure"), "{told:?}");
        assert!(told.settled.is_empty() && entries(&front).len() == 1);
        common::mode(&rejected, 0o700);
        let told = create();
        assert_eq!((told.exit, told.code()), (1, "RecoveredPending"));
        assert_eq!(
            told.earlier()["receipt"]["state"]["rejected"]["code"],
            "NameExists"
        );
        assert_eq!(files(&front, "rejected").len(), 1);
        assert!(entries(&front).is_empty());
    });
}

/// `request resend` over several entries: each is told apart, and the worst decides.
#[test]
fn a_resend_of_several_tells_each_apart() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, _) = refusing(&mut f, "tree.delete");
        let host = f.start();
        let mut peer = host.client().await.0;
        let dir = make(&f, &mut peer, 300, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let good = create_left(&front, 0x31, "a", None);
        let taken = create_left(&front, 0x32, "dir", None);
        let told = tell(&front, &["request", "resend"], &["--all"]);
        assert_eq!((told.exit, told.code()), (1, "NameExists"), "{told:?}");
        assert_eq!(told.settled.len(), 2);

        let delete = Command::TreeDelete {
            node: node(dir),
            base: CommandBase {
                base: [dir].into(),
                ..base(0x33)
            },
        };
        let target = Target {
            kind: TargetKind::Node,
            id: dir.0.to_vec(),
        };
        let action = action(&front, "tree.delete", Some(target), Some("/dir"));
        let open = leave(&front, &action, 0x33, None, request(&f, delete));
        let last = create_left(&front, 0x34, "b", None);
        let told = tell(&front, &["request", "resend"], &["--all"]);
        assert_eq!((told.exit, told.code()), (3, "ClockUnavailable"));
        let expected = [
            row(&good, "orphaned", "committed", ""),
            row(&taken, "orphaned", "rejected", "NameExists"),
            row(&open, "orphaned", "refused", "ClockUnavailable"),
            // One that stays does not keep the next from its turn.
            row(&last, "orphaned", "committed", ""),
        ];
        assert_eq!(rows(&told.last["result"]), expected);
        // A rejected one that is given up leaves its record.
        let told = tell(&front, &["request", "abandon"], &[&taken]);
        assert_eq!(told.exit, 0, "whatever its receipt said: {told:?}");
        assert_eq!(files(&front, "rejected").len(), 1);
        assert_eq!(entries(&front).len(), 3);
    });
}
