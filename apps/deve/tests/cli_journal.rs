//! P7 part 4: what a command does about earlier requests, and the commands on the journal,
//! with the product binary, and a relay that loses what a test wants lost.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, Running, WAIT,
    cli::{ask, asked, done, last_line, result, root, said},
    faults::{COMMIT_ERRORS, CommitError, commit_failing},
    host::{
        command,
        grant::{grant, grant_op, signed},
        raw_to,
    },
    reads::{Peer, committed, make, node, splice},
    recovery::{Resend, Unresolved, pages},
    relay::{Fate, answered, behind, method},
    writes::{
        Gate, Lossy, Told, about, action, base, commits, copy_store, create_left, created, entries,
        files, heard, in_list, inside, is, leave, leave_of, list, listing, request, request_of,
        sent, settled, status_of, table, tell, text, with_cli,
    },
};
use deve_app::{
    device::{DeviceKey, KeyStore},
    journal::{EntryId, Journal, Patience, Target, TargetKind, Want, step::Role},
};
use deve_local::state::{self, StateRoot};
use deve_model::{
    ActorId, NodeId, NodeKind, OpId, Payload, Revocation, RevocationReason, SignerKey,
    code::Code,
    json::Encode,
    request::{Command, CommandBase, RequestV1},
    wire::{
        Call, Empty, Error, FatalDetail, FatalOutcome, InvalidParamsDetail, ParamRule, Receipt,
        ReceiptState, StatusOutcome,
    },
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::pipe,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Stdio,
    slice::from_ref,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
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

/// What a command says that stopped at `entry`, which no resend can ever settle.
fn only_new_action<'t>(told: &'t Told, entry: &str) -> &'t str {
    let message = told.last["error"]["message"].as_str().unwrap();
    assert!(message.contains(entry), "{message}");
    assert!(!message.contains("resend"), "{message}");
    let way = "). --new-action runs the command all the same";
    assert!(message.ends_with(way), "{message}");
    message
}

fn names(nodes: &[(String, NodeKind, NodeId)]) -> Vec<&str> {
    let mut names: Vec<_> = nodes.iter().map(|(name, ..)| name.as_str()).collect();
    names.sort();
    names
}

/// The file of an entry.
fn at(f: &Fixture, entry: &str) -> PathBuf {
    root(f).join("journal").join(format!("{entry}.req"))
}

/// What the host says of a settled request, by a raw client, as programs get it.
async fn receipt(f: &Fixture, peer: &mut Peer, request: &Value) -> Value {
    match status_of(f, peer, request).await {
        StatusOutcome::Receipt(receipt) => serde_json::from_str(&receipt.to_json()).unwrap(),
        other => panic!("not settled: {other:?}"),
    }
}

/// How often a lost answer is asked for.
const STATUSES: usize = 3;

/// What a removal says of a request that a host may still carry out (D147).
fn removed_late(entry: &str) -> Value {
    json!({"id": entry, "state": "removed", "may_still_commit": true})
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
        assert_eq!(settled["receipt"], receipt(&f, &mut peer, &request).await);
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

        // The path leads to another node now, whichever way it is spelled, and the old one is
        // known by its ID. A last way to the old one, a new path, is found once that is
        // looked up.
        let args = ["--path", "/dir", "--name", "old"];
        commits(&front, &["tree", "rename"], &args);
        let new = commits(&front, &["dir", "create"], &["--path", "/dir"]);
        let before = sent(&seen);
        for args in [
            ["--path", "/dir"],
            ["--path-encoded", "/%64ir"],
            ["--id", &old],
            ["--path", "/old"],
        ] {
            let told = delete(&args);
            assert_eq!(
                (told.exit, told.code()),
                (1, "NeedsConfirmation"),
                "{told:?}"
            );
            assert!(told.last.get("request").is_none(), "nothing was made");
            assert_eq!(told.named(), entry, "it stays, and is named");
            let message = told.last["error"]["message"].as_str().unwrap();
            assert!(message.contains(&entry[0]), "{message}");
            let way = "`deve request resend` settles it, and --new-action runs the command";
            assert!(message.contains(way), "{message}");
        }
        assert_eq!(entries(&front), entry);
        assert_eq!(listing(&mut peer, NodeId::TRASH).await, []);
        // Each of them sent the old one again, and nothing else.
        let now = sent(&seen);
        assert_eq!(now.len(), before.len() + 4);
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

/// `cli_journal_rerun_guard`: `revoke grant` of the one grant that a device has, and `revoke
/// device` of it, are the same signed bytes. What the user named keeps them apart. The
/// commands themselves come later, so their entries are made here.
#[test]
fn equal_frames_of_two_commands_are_two_actions() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let host = f.start();
        let mut peer = host.client().await.0;
        let device = deve_ledger::public_key(&[5; 32]);
        let granted = grant(f.repo, device, 2, [f.genesis()].into());
        let granted = f.entry(2, &granted);
        let granted = committed(peer.call(&Call::EntrySubmit(granted)).await.unwrap());
        let mut revocation = grant_op(f.repo, f.key(), 3, [granted].into());
        revocation.payload = Payload::Revocation(Revocation {
            grant: granted,
            reason: RevocationReason::Revoked,
        });
        let frame = signed(&revocation);
        let frames = [&frame[..]];
        let bytes = RequestV1::signed_entry(f.repo, &frames).unwrap().encode();
        let target = |kind, id: &[u8]| {
            let id = id.to_vec();
            Some(Target { kind, id })
        };
        let of_the_grant = target(TargetKind::Grant, &granted.0);
        let of_the_grant = action(&front, "revoke grant", of_the_grant, None);
        let of_the_device = target(TargetKind::Device, &device.0);
        let of_the_device = action(&front, "revoke device", of_the_device, None);
        let left = [(&of_the_grant, 0x31), (&of_the_device, 0x32)]
            .map(|(action, n)| leave(&front, action, n, None, bytes.clone()));

        // The same request but for its number, and each is found by its own action only.
        let [one, other] = [0, 1].map(|n| request_of(&front, &left[n]));
        assert_eq!(one["digest"], other["digest"]);
        let root = StateRoot::open(&state::root(&root(&front)).unwrap()).unwrap();
        let journal = Journal::open(&root).unwrap();
        for (n, action) in [&of_the_grant, &of_the_device].into_iter().enumerate() {
            let look = journal.look().unwrap();
            let own = look.entries.iter().filter(|entry| {
                let role = action.role(entry.head.as_ref().unwrap());
                role.inspect(|role| assert_eq!(*role, Role::Same)).is_some()
            });
            let own: Vec<_> = own.map(|entry| entry.id.to_string()).collect();
            assert_eq!(own, left[n..=n]);
        }
        // Whoever reads of them is told which is which.
        let told = tell(&front, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((told.exit, told.named()), (0, left.to_vec()));
        let named = told.last["notices"]["entries"].as_array().unwrap();
        let named: Vec<_> = named.iter().map(|entry| entry["target"].clone()).collect();
        let expected = [
            json!({"kind": "grant", "id": id(granted)}),
            json!({"kind": "device", "id": id(device)}),
        ];
        assert_eq!(named, expected);

        // One is settled and cleared, and the other stays: it has its own result to give.
        for (entry, new) in left.iter().zip([true, false]) {
            let told = tell(&front, &["request", "resend"], &[entry]);
            assert_eq!(told.exit, 0, "{told:?}");
            let receipt = &told.earlier()["receipt"];
            assert_eq!(receipt["state"], "committed");
            assert_eq!(receipt["ops"][0]["new"], new, "{receipt}");
            assert_eq!(tell(&front, &["request", "abandon"], &[entry]).exit, 0);
            assert_eq!(entries(&front).len(), usize::from(new));
        }
        let numbers = left.map(|entry| entry[65..].to_owned());
        assert_eq!(sent(&seen)[1..], numbers);
    });
}

/// An ID that a user gives is known, whatever it is and whether there is such a node.
#[test]
fn an_action_on_any_id_is_found_again() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let host = f.start();
        let mut peer = host.client().await.0;
        for (n, byte) in [(0x31, 0xfe), (0x32, 0xab)] {
            let nobody = NodeId([byte; 32]);
            let delete = Command::TreeDelete {
                node: nobody,
                base: base(n),
            };
            let target = Target {
                kind: TargetKind::Node,
                id: nobody.0.to_vec(),
            };
            let action = action(&front, "tree.delete", Some(target), None);
            let delete = request(&f, delete);
            let entry = leave(&front, &action, n, None, delete);
            let request = request_of(&front, &entry);
            let told = tell(&front, &["tree", "delete"], &["--id", &id(nobody)]);
            assert_eq!((told.exit, told.code()), (1, "RecoveredPending"));
            let names = common::writes::names(&told.earlier()["request"]);
            assert_eq!(names, request);
            let receipt = receipt(&f, &mut peer, &request).await;
            assert_eq!(told.earlier()["receipt"], receipt);
            assert_eq!(sent(&seen).last().unwrap(), &entry[65..]);
        }
        assert_eq!(sent(&seen).len(), 2, "no request of its own");
    });
}

/// Another command of the same action can have made its request since the first look, also
/// where its target was known from the start.
#[test]
fn an_entry_that_was_made_meanwhile_is_found() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let gate = Gate::new(&mut f, "tree.resolve");
        let host = f.start();
        let mut peer = host.client().await.0;
        let dir = make(&f, &mut peer, 300, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let mut delete = ask(&gate.front, &["tree", "delete"], &["--id", &id(node(dir))]);
        delete.arg("--json");
        let deletes = Running::spawn(delete);
        gate.arrived();
        let delete = Command::TreeDelete {
            node: node(dir),
            base: CommandBase {
                base: [dir].into(),
                ..base(0x31)
            },
        };
        let target = Target {
            kind: TargetKind::Node,
            id: dir.0.to_vec(),
        };
        let action = action(&gate.front, "tree.delete", Some(target), None);
        let entry = leave(&gate.front, &action, 0x31, None, request(&f, delete));
        gate.open();
        let out = deletes.output(Instant::now() + WAIT);
        let out = String::from_utf8(out.stdout).unwrap();
        let told = heard(1, &out);
        assert_eq!(told.code(), "RecoveredPending", "{told:?}");
        assert_eq!(told.earlier()["request"]["request_id"], entry[65..]);
        assert_eq!(sent(&gate.seen), [&entry[65..]]);
    });
}

/// D116: an input file is read before the journal is looked at. Without it the same command
/// makes nothing and names nothing, and `request resend` settles the request.
#[test]
fn a_rerun_without_its_input_file_ends_before_it_looks() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.edit", true);
        let host = f.start();
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "a", &[]).await;
        let file = f.base.path().join("splices");
        fs::write(&file, r#"[{"pos":0,"len":0,"text":"x"}]"#).unwrap();
        let path = file.to_str().unwrap();
        let args = ["--path", "/a", "--base", "tip", "--splices", path];
        let (_, entry) = lost(&lossy, &["doc", "edit"], &args);
        lossy.back();
        fs::remove_file(&file).unwrap();
        let before = lossy.seen.methods().len();
        let told = tell(&lossy.front, &["doc", "edit"], &args);
        assert_eq!((told.exit, told.code()), (1, "InputUnreadable"));
        assert_eq!(told.last.get("notices"), None);
        assert_eq!(lossy.seen.methods().len(), before, "nobody was asked");
        assert_eq!(entries(&lossy.front), from_ref(&entry));
        let told = tell(&lossy.front, &["request", "resend"], &[&entry]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert_eq!(text(&mut peer, node(doc)).await, "x");
    });
}

/// A damaged entry may say that it is of another store. It is listed here all the same, no
/// command sends it, and `resend --all` does not pass it over.
#[test]
fn a_damaged_entry_is_listed_whatever_store_it_names() {
    with_cli(async {
        let f = Fixture::initialized();
        let _host = f.start();
        let entry = create_left(&f, 0x31, "a", None);
        let mut bytes = fs::read(at(&f, &entry)).unwrap();
        let place = f.instance().0;
        let mut windows = bytes.windows(place.len());
        let start = windows.position(|window| window == place).unwrap();
        bytes[start + place.len() - 1] ^= 1;
        fs::write(at(&f, &entry), bytes).unwrap();
        for args in [&[][..], &["--status"], &["--all"]] {
            let listed = result(ask(&f, &["request", "list"], args));
            let row = in_list(&entry, "corrupt", json!({}));
            assert_eq!(listed, list([row]), "{args:?}");
        }
        for args in [&entry[..], "--all"] {
            let told = tell(&f, &["request", "resend"], &[args]);
            assert_eq!((told.exit, told.code()), (3, "JournalCorrupt"), "{args}");
            assert_eq!(told.last["result"], table([is(&entry, "corrupt")]));
        }
        assert_eq!(entries(&f), from_ref(&entry));
        // A whole one of another store is that store's.
        let mut action = action(&f, "doc.create", None, Some("/b"));
        action.instance = b"/elsewhere".to_vec();
        let create = Command::DocCreate {
            parent: NodeId::ROOT,
            base: base(0x32),
            name: "b",
        };
        let other = leave(&f, &action, 0x32, None, request(&f, create));
        tell(&f, &["request", "abandon"], &[&entry]);
        let told = tell(&f, &["request", "resend"], &["--all"]);
        assert_eq!((told.exit, &told.last["result"]), (0, &table([])));
        assert_eq!(entries(&f), [other]);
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
        let number = request["request_id"].as_str().unwrap();
        let about = about(&lossy.seen);
        let about = about.iter().filter(|(_, id)| id == number).count();
        assert_eq!(about, 1 + STATUSES, "nobody asks once it is lost");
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
        // It does so however it ends itself.
        for (words, args) in [
            (&["repo", "status"][..], &[][..]),
            (&["tree", "resolve"], &["--path", "/none"]),
        ] {
            let mut read = ask(front, words, args);
            read.arg("--json");
            let (exit, line) = last_line(read);
            assert_eq!(exit, i32::from(!args.is_empty()));
            assert_eq!(line["notices"], json!({"orphaned": 1}));
        }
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
        let kept = fs::read(at(front, &entry)).unwrap();
        let resend = || tell(front, &["request", "resend"], &[&entry]);
        // The first settles it, and the second only asks.
        for _ in 0..2 {
            let shown = resend();
            assert_eq!(shown.exit, 0, "{shown:?}");
            assert_eq!(shown.earlier()["request"], request);
            let receipt = receipt(&f, &mut peer, &request).await;
            assert_eq!(shown.earlier()["receipt"], receipt);
            assert_eq!(shown.last["result"], table([settled(&entry)]));
            assert!(fs::read(at(front, &entry)).unwrap() == kept);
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
        let receipt = receipt(&f, &mut peer, &request).await;
        assert_eq!(again.earlier()["receipt"], receipt);
        assert!(entries(front).is_empty());
        assert_eq!(sent(&lossy.seen).len(), 2);
        assert_eq!(create().code(), "NameExists", "it is a new action now");
        assert_eq!(names(&listing(&mut peer, NodeId::ROOT).await), ["a"]);
        let gone = resend();
        assert_eq!((gone.exit, gone.code()), (1, "EntryNotFound"));
    });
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
        let times = [
            Some("1800000000"),
            Some("1800000000"),
            None,
            Some("1700000000"),
        ];
        let row =
            |(entry, time): (&String, _)| in_list(entry, "orphaned", json!({"created": time}));
        assert_eq!(listed, list(left.iter().zip(times).map(row)));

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
        let time = &listed["entries"][0]["created"];
        assert!(time.is_string());
        let row = in_list(entry, "in_flight", json!({"created": time}));
        assert_eq!(listed, list([row]));
        for args in [&entry[..], "--all"] {
            let told = tell(front, &["request", "resend"], &[args]);
            assert_eq!((told.exit, told.code()), (3, "RequestInFlight"));
            assert_eq!(told.last["result"], table([is(entry, "in_flight")]));
        }
        let told = tell(front, &["request", "abandon"], &[entry]);
        assert_eq!((told.exit, told.code()), (1, "RequestInFlight"));
        assert_eq!(told.last["result"], is(entry, "kept"));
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
        let took = started.elapsed();
        assert!(
            took >= Duration::from_millis(1500) && took < WAIT / 2,
            "{took:?}"
        );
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
        assert!(!second.is_finished());
        assert_eq!(sent(&gate.seen).len(), 2, "the first one's, and the rename");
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

/// The ways to damage an entry, and what each command does with it.
#[test]
fn cli_journal_corrupt_entry() {
    with_cli(async {
        for damage in [
            "request",
            "digest",
            "id",
            "name",
            "head",
            "directory",
            "link",
        ] {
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
                // Another number, or another request, and a checksum that fits.
                "id" | "digest" => {
                    let end = bytes.len() - 32;
                    match damage {
                        "id" => {
                            let n = at(&bytes, &[9; 16]);
                            bytes[n..n + 16].fill(8);
                        }
                        _ => bytes[end - 1] ^= 1,
                    }
                    let checksum = Sha256::digest(&bytes[..end]);
                    bytes[end..].copy_from_slice(&checksum);
                    fs::write(&path, &bytes).unwrap();
                }
                "name" => {
                    entry = format!("{}{}", &entry[..65], "08".repeat(16));
                    fs::rename(&path, journal.join(format!("{entry}.req"))).unwrap();
                }
                "head" => fs::write(&path, &bytes[..40]).unwrap(),
                // A good file, and a name in the journal that is not that file's.
                _ => {
                    fs::rename(&path, journal.join("aside")).unwrap();
                    match damage {
                        "link" => symlink("aside", &path).unwrap(),
                        _ => fs::create_dir(&path).unwrap(),
                    }
                }
            }
            let headless = ["head", "directory", "link"].contains(&damage);
            let path = journal.join(format!("{entry}.req"));
            let kept = fs::read(&path).ok();

            let of_a_head = match headless {
                true => json!({"method": null}),
                false => json!({"created": "1800000000"}),
            };
            let row = json!([in_list(&entry, "corrupt", of_a_head)]);
            for args in [&[][..], &["--status"], &["--all"]] {
                let listed = result(ask(&front, &["request", "list"], args));
                assert_eq!(listed["entries"], row, "{damage}");
            }
            for args in [&entry[..], "--all"] {
                let told = tell(&front, &["request", "resend"], &[args]);
                assert_eq!((told.exit, told.code()), (3, "JournalCorrupt"), "{damage}");
                let message = told.last["error"]["message"].as_str().unwrap();
                let way = "`deve request abandon` clears it, together with its input";
                assert!(message.ends_with(way), "{message}");
                assert_eq!(told.last["result"], table([is(&entry, "corrupt")]));
            }
            let other = tell(&front, &["doc", "create"], &["--path", "/dir/b"]);
            assert_eq!(other.exit, 0, "{damage}: {other:?}");
            assert_eq!(other.named(), from_ref(&entry));
            assert!(about(&seen).iter().all(|(method, _)| method == "write"));
            let corrupt = other.last["notices"]["entries"][0].get("corrupt");
            assert_eq!(corrupt.is_some(), headless, "only the head is read");
            assert_eq!(sent(&seen).len(), 1, "{damage}: only the other one");
            assert!(fs::read(&path).ok() == kept, "{damage}");

            // The same action may be another one's repetition, as far as the head says so.
            let same = tell(&front, &["doc", "create"], &["--path", "/a"]);
            match headless {
                true => assert_eq!(same.exit, 0, "{same:?}"),
                false => {
                    assert_eq!((same.exit, same.code()), (1, "NeedsConfirmation"));
                    only_new_action(&same, &entry);
                }
            }
            let gone = tell(&front, &["request", "abandon"], &[&entry]);
            if damage == "directory" {
                // Only its user can say what is in it.
                assert_eq!((gone.exit, gone.code()), (1, "StateIo"), "{gone:?}");
                assert_eq!(gone.last["result"], is(&entry, "kept"));
                assert!(path.is_dir());
                continue;
            }
            assert_eq!(gone.exit, 0, "{damage}: {gone:?}");
            assert_eq!(gone.last["result"], removed_late(&entry));
            assert!(!path.exists() && files(&front, "rejected").is_empty());
            assert_eq!(journal.join("aside").exists(), damage == "link");
        }
    });
}

/// A replacement of the key *in* one device directory, between two
/// processes. The relay still addresses that directory by device and inode.
fn exchange_keys(f: &Fixture, other: &Path) {
    let tmp = f.base.path().join("transfer");
    let key = f.device.join("device.key");
    let second = other.join("device.key");
    fs::rename(&key, &tmp).unwrap();
    fs::rename(&second, key).unwrap();
    fs::rename(tmp, second).unwrap();
}

#[test]
fn the_same_journal_bytes_survive_the_last_lease() {
    use common::streams::Watch;
    use deve_app::host::Point;
    with_cli(async {
        for before in [true, false] {
            let mut f = Fixture::initialized();
            let lossy = Lossy::new(&mut f, "doc.create", before);
            let watch = Watch::default();
            let host = f.start_with(|cfg, env| {
                cfg.initial = None;
                cfg.grace = Duration::ZERO;
                env.hooks = Arc::new(watch.clone());
            });
            let (request, entry) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
            let bytes = fs::read(at(&lossy.front, &entry)).unwrap();
            let opens = watch.count(Point::Opening);
            assert!(opens > 0);
            watch.until(Point::StoreClosed, opens).await;
            f.open().close().unwrap();
            lossy.back();
            let recovered = tell(&lossy.front, &["request", "resend"], &[&entry]);
            assert_eq!(recovered.exit, 0, "{recovered:?}");
            assert_eq!(recovered.earlier()["request"], request);
            assert_eq!(recovered.earlier()["receipt"]["state"], "committed");
            assert_eq!(fs::read(at(&lossy.front, &entry)).unwrap(), bytes);
            let calls = lossy
                .seen
                .calls()
                .into_iter()
                .filter(|c| c["method"] == "doc.create")
                .collect::<Vec<_>>();
            assert_eq!(calls.len(), 1 + usize::from(before));
            assert_eq!(calls[0]["params"], calls.last().unwrap()["params"]);
            assert!(watch.count(Point::Opening) > opens);
            drop(host);
        }
    });
}

#[test]
fn the_same_journal_bytes_wait_for_the_device_to_get_the_store_back() {
    with_cli(async {
        for before in [true, false] {
            let mut f = Fixture::initialized();
            let lossy = Lossy::new(&mut f, "doc.create", before);
            let host = f.start();
            let (request, entry) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
            let bytes = fs::read(at(&lossy.front, &entry)).unwrap();
            lossy.back();
            drop(host);

            let mut rival = Fixture::empty();
            rival.store = f.store.clone();
            let other = common::ready(&rival, common::deve());
            let mut own = common::listener(&f);
            let pid = own.child().id();
            let resend = || tell(&lossy.front, &["request", "resend"], &[&entry]);
            let busy = resend();
            assert_eq!(busy.code(), "StoreLocked", "{busy:?}");
            assert_eq!(fs::read(at(&lossy.front, &entry)).unwrap(), bytes);
            assert_eq!(sent(&lossy.seen).len(), 1);
            drop(other);
            let recovered = resend();
            assert_eq!(recovered.exit, 0, "{recovered:?}");
            assert_eq!(recovered.earlier()["request"], request);
            assert_eq!(recovered.earlier()["receipt"]["state"], "committed");
            assert_eq!(fs::read(at(&lossy.front, &entry)).unwrap(), bytes);
            let creates: Vec<_> = lossy
                .seen
                .calls()
                .into_iter()
                .filter(|c| c["method"] == "doc.create")
                .collect();
            assert_eq!(creates.len(), 1 + usize::from(before));
            assert_eq!(creates[0]["params"], creates.last().unwrap()["params"]);
            assert_eq!(own.child().id(), pid);
            assert!(own.child().try_wait().unwrap().is_none());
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
        let first = grant(f.repo, key, 2, [f.genesis()].into());
        let granted = f.entry(2, &first);
        let before = deve_ledger::op_id(deve_ledger::parse_frame(&first).unwrap().body);
        committed(peer.call(&Call::EntrySubmit(granted)).await.unwrap());
        make(&f, &mut peer, 300, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let (_, entry) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        lossy.back();
        drop((peer, host));

        let Lossy { front, seen, .. } = lossy;
        exchange_keys(&f, &new);
        let host = f.start();
        let listed = result(ask(&front, &["request", "list"], &["--status"]));
        let time = &listed["entries"][0]["created"];
        let row = in_list(&entry, "orphaned", json!({"created": time}));
        assert_eq!(listed, list([row]));
        let (_, out, _) = said(ask(&front, &["request", "list"], &["--status"]));
        let first = format!("orphaned {entry} JournalKeyUnavailable doc.create ");
        assert!(out.starts_with(&first), "{out}");
        let told = tell(&front, &["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "JournalKeyUnavailable"));
        assert_eq!(told.last["result"], table([is(&entry, "kept")]));
        let other = tell(&front, &["doc", "create"], &["--path", "/dir/b"]);
        assert_eq!((other.exit, other.named()), (0, vec![entry.clone()]));
        let same = tell(&front, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((same.exit, same.code()), (1, "NeedsConfirmation"));
        let number = &entry[65..];
        let times = || sent(&seen).iter().filter(|&id| id == number).count();
        assert_eq!(times(), 1, "the one that was lost");

        // Only a process with the original key asks for the old receipt.
        drop(host);
        exchange_keys(&f, &new);
        let host = f.start();
        let told = tell(&front, &["request", "resend"], &[&entry]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert_eq!(told.earlier()["request"]["creating_key"], entry[..64]);
        assert_eq!(times(), 1, "it was known");

        // An unknown signed entry is sent under the original key too.
        let other = SignerKey([3; 32]);
        let frame = grant(f.repo, other, 3, [before].into());
        let frames = [&frame[..]];
        let signed = RequestV1::signed_entry(f.repo, &frames).unwrap();
        let grantee = Target {
            kind: TargetKind::Grantee,
            id: other.0.to_vec(),
        };
        let action = action(&f, "grant", Some(grantee), None);
        let old = EntryId::parse(&entry).unwrap().0.creating_key;
        let granted = leave_of(&front, old, &action, 7, None, signed.encode());
        let before = seen.calls().len();
        let told = tell(&front, &["request", "resend"], &[&granted]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert_eq!(told.earlier()["request"]["creating_key"], entry[..64]);
        let calls = seen.calls().split_off(before);
        let methods: Vec<_> = calls.iter().map(|call| &call["method"]).collect();
        // Then whether it is revoked now, which any session may ask.
        assert_eq!(
            methods,
            ["hello", "request.status", "entry.submit", "identity.grants"]
        );
        assert_eq!(told.settled[0]["revoked"], false);
        assert_eq!(calls[2]["params"]["creating_key"], entry[..64]);
        tell(&front, &["request", "abandon"], &[&granted]);

        drop(host);
        exchange_keys(&f, &new);
        let host = f.start();
        let gone = tell(&front, &["request", "abandon"], &[&entry]);
        assert_eq!(gone.exit, 0, "{gone:?}");
        assert!(gone.settled.is_empty(), "its result is out of reach");
        // What the host with that key had ended with it.
        assert_eq!(gone.last["result"], is(&entry, "removed"));
        assert!(entries(&front).is_empty());
        // A signed entry can have been sent by any session of its key.
        let signed = RequestV1::signed_entry(f.repo, &frames).unwrap();
        let granted = leave_of(&front, old, &action, 8, None, signed.encode());
        let gone = tell(&front, &["request", "abandon"], &[&granted]);
        assert_eq!(gone.last["result"], removed_late(&granted), "{gone:?}");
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
        assert_eq!(result(ask(&front, &["request", "list"], &[])), list([]));
        for args in [&["--all"][..], &["--all", "--status"]] {
            let all = result(ask(&front, &["request", "list"], args));
            let time = &all["entries"][0]["created"];
            let row = in_list(&entry, "orphaned", json!({"created": time}));
            assert_eq!(all, list([row]));
        }
        let (_, out, _) = said(ask(&front, &["request", "list"], &["--all"]));
        let at = format!(" at {}\n", std::str::from_utf8(&there.0).unwrap());
        assert!(out.ends_with(&at), "{out}");
        let told = tell(&front, &["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "JournalInstanceMismatch"));
        assert_eq!(told.last["result"], table([is(&entry, "kept")]));
        // `--all` is of this store alone.
        let told = tell(&front, &["request", "resend"], &["--all"]);
        assert_eq!((told.exit, &told.last["result"]), (0, &table([])));
        assert_eq!(seen.methods(), Vec::<String>::new(), "nobody was asked");
        // Its action is another store's, so nothing here is its repetition, or named.
        for path in ["/dir/b", "/a"] {
            let other = tell(&front, &["doc", "create"], &["--path", path]);
            assert_eq!((other.exit, other.named().len()), (0, 0), "{other:?}");
        }
        assert!(sent(&seen).iter().all(|id| *id != entry[65..]));
        // The host of that place was not asked, and can have it.
        let gone = tell(&front, &["request", "abandon"], &[&entry]);
        assert_eq!(gone.exit, 0, "{gone:?}");
        assert_eq!(gone.last["result"], removed_late(&entry));
        assert!(entries(&front).is_empty());
    });
}

/// An edit whose rejection has a detail of more than a page: a conflict over six hundred
/// splices. Gives the document, and what an edit of it takes.
async fn conflicting(f: &Fixture, peer: &mut Peer) -> (NodeId, [String; 6]) {
    const SPLICES: usize = 600;
    let doc = make(f, peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
    let whole: &'static str = "ab".repeat(SPLICES).leak();
    let old = splice(f, peer, 301, node(doc), doc, (0, 0), whole).await;
    let length = whole.len() as u32;
    splice(f, peer, 302, node(doc), old, (0, length), "gone").await;
    let splices: Vec<Value> = (0..SPLICES)
        .map(|n| json!({"pos": 2 * n, "len": 1, "text": "x"}))
        .collect();
    let file = f.base.path().join("splices");
    fs::write(&file, serde_json::to_string(&splices).unwrap()).unwrap();
    let base = format!("heads:{}", id(old));
    let file = file.to_str().unwrap();
    let args = ["--path", "/doc", "--base", &base, "--splices", file];
    (node(doc), args.map(str::to_owned))
}

/// Only a receipt that changed is asked for again. Any other refusal of a page is an answer:
/// the entry stays, with the host's code.
#[test]
fn a_refused_page_is_no_lost_connection() {
    with_cli(async {
        for code in ["RequestConflict", "InvalidParams"] {
            let mut f = Fixture::initialized();
            let refuses = Arc::new(AtomicBool::new(true));
            let still = refuses.clone();
            let (front, seen) = behind(&mut f, move |text| {
                let error = match code {
                    "RequestConflict" => Error::RequestConflict(Empty {}),
                    _ => Error::InvalidParams(InvalidParamsDetail {
                        field: "page".into(),
                        rule: ParamRule::NoSuchPage,
                    }),
                };
                match method(text) == "request.detail" && still.load(Ordering::SeqCst) {
                    true => answered(text, &error),
                    false => Fate::Pass,
                }
            });
            let host = f.start();
            let mut peer = host.client().await.0;
            let (_, args) = conflicting(&f, &mut peer).await;
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let told = tell(&front, &["doc", "edit"], &args);
            assert_eq!((told.exit, told.code()), (3, code), "{told:?}");
            assert!(told.settled.is_empty());
            assert_eq!(
                seen.methods().split_off(seen.methods().len() - 2),
                ["doc.edit", "request.detail"]
            );
            assert_eq!(entries(&front).len(), 1);
            assert!(
                files(&front, "rejected")
                    .iter()
                    .all(|name| !name.ends_with(".rej"))
            );
            refuses.store(false, Ordering::SeqCst);
            let told = tell(&front, &["doc", "edit"], &args);
            assert_eq!((told.exit, told.code()), (1, "RecoveredPending"));
            assert_eq!(files(&front, "rejected").len(), 1);
        }
    });
}

#[test]
fn cli_journal_rejected_record() {
    with_cli(async {
        let mut f = Fixture::initialized();
        // The second page is refused, as after a restore: the receipt is asked for again, and
        // every page with it.
        let pages_asked = Mutex::new(0);
        let (front, seen) = behind(&mut f, move |text| {
            if method(text) != "request.detail" {
                return Fate::Pass;
            }
            let mut asked = pages_asked.lock().unwrap();
            *asked += 1;
            match *asked {
                2 => answered(text, &Error::PageCursorInvalidReceiptChanged(Empty {})),
                _ => Fate::Pass,
            }
        });
        let host = f.start();
        let mut peer = host.client().await.0;
        let (doc, args) = conflicting(&f, &mut peer).await;
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        // The entry as it was when it had just been published.
        let journal = root(&front).join("journal");
        let (keep, kept) = mpsc::channel();
        let mut command = ask(&front, &["doc", "edit"], &args);
        command.arg("--json");
        let edits = inside(&command, move |step| {
            if step == "Sync" {
                let entry = fs::read_dir(&journal).unwrap().next().unwrap().unwrap();
                keep.send(fs::read(entry.path()).unwrap()).unwrap();
            }
        });
        let (exit, out) = edits.join().unwrap();
        let published = kept.recv().unwrap();
        let told = heard(exit, &out);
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
        let digest = receipt.digest;
        let mut outcome = outcome_of(&receipt);
        let detail = pages(&mut raw, &write, *receipt).await.unwrap().detail;
        outcome.extend_from_slice(&detail);

        let records = files(&front, "rejected");
        assert_eq!(records.len(), 1);
        let path = root(&front).join("rejected").join(&records[0]);
        assert_eq!(settled["record"], path.to_str().unwrap());
        let record = fs::read(&path).unwrap();
        let (body, checksum) = record.split_at(record.len() - 32);
        assert_eq!(Sha256::digest(body)[..], *checksum);
        let checksum: String = checksum.iter().map(|byte| format!("{byte:02x}")).collect();
        let key = settled["request"]["creating_key"].as_str().unwrap();
        let number = settled["request"]["request_id"].as_str().unwrap();
        assert_eq!(records[0], format!("{key}-{number}-{checksum}.rej"));
        assert!(
            recorded_after(&front, &published) == outcome,
            "the whole receipt"
        );
        assert!(published.windows(32).any(|window| window == digest));

        assert!(entries(&front).is_empty());
        assert_eq!(text(&mut peer, doc).await, "gone");
        let methods = seen.methods();
        let detail = |method: &&String| *method == "request.detail";
        let first = methods.iter().position(|method| method == "request.detail");
        let again = ["request.detail", "request.status", "request.detail"];
        assert_eq!(methods[first.unwrap() + 1..][..3], again);
        assert_eq!(methods.iter().filter(detail).count(), 4, "{methods:?}");
        let (_, out, _) = said(ask(&front, &["doc", "edit"], &args));
        assert!(
            out.contains("too long to show here: the record has it"),
            "{out}"
        );
    });
}

/// The one record of the rejected request of an entry: what follows the entry in it.
fn recorded_after(f: &Fixture, entry: &[u8]) -> Vec<u8> {
    let records = files(f, "rejected");
    assert_eq!(records.len(), 1);
    let record = fs::read(root(f).join("rejected").join(&records[0])).unwrap();
    let body = &record[..record.len() - 32];
    let length = u32::from_be_bytes(body[2..6].try_into().unwrap()) as usize;
    assert!(body[6..6 + length] == *entry, "the entry as it was");
    body[6 + length..].to_vec()
}

/// What a record says of a rejected receipt (P7, "Encodings"), without its detail.
fn outcome_of(receipt: &Receipt) -> Vec<u8> {
    let ReceiptState::Rejected(rejection) = &receipt.state else {
        panic!("{receipt:?}")
    };
    let code = rejection.code.name();
    let mut outcome = vec![1];
    outcome.extend_from_slice(&receipt.fingerprint);
    outcome.extend_from_slice(&(code.len() as u32).to_be_bytes());
    outcome.extend_from_slice(code.as_bytes());
    match &rejection.failing {
        None => outcome.push(0),
        Some(failing) => {
            outcome.push(1);
            outcome.extend_from_slice(&failing.index.to_be_bytes());
            outcome.push(u8::from(failing.op.is_some()));
            outcome.extend(failing.op.iter().flat_map(|op| op.0));
        }
    }
    outcome.extend_from_slice(&receipt.detail_tag.to_be_bytes());
    outcome.extend_from_slice(&receipt.detail_bytes.to_be_bytes());
    outcome
}

/// The second op of a signed request is the one that is wrong, and the record names it.
#[test]
fn a_record_names_the_op_that_failed() {
    with_cli(async {
        let f = Fixture::initialized();
        let good = grant(f.repo, f.key(), 3, [f.genesis()].into());
        let mut bad = grant(f.repo, f.key(), 4, [f.genesis()].into());
        let failed = deve_ledger::op_id(deve_ledger::parse_frame(&bad).unwrap().body);
        *bad.last_mut().unwrap() ^= 1; // The signature is at the end.
        let frames = [&good[..], &bad];
        let bytes = RequestV1::signed_entry(f.repo, &frames).unwrap().encode();
        let entry = leave(&f, &action(&f, "grant", None, None), 0x31, None, bytes);
        let request = request_of(&f, &entry);
        let published = root(&f).join("journal").join(format!("{entry}.req"));
        let published = fs::read(published).unwrap();
        let host = f.start();
        let mut peer = host.client().await.0;
        for (word, records) in [("resend", 0), ("abandon", 1)] {
            tell(&f, &["request", word], &[&entry]);
            assert_eq!(files(&f, "rejected").len(), records, "{word}");
        }
        assert!(entries(&f).is_empty());
        let StatusOutcome::Receipt(receipt) = status_of(&f, &mut peer, &request).await else {
            panic!("a rejection is a receipt")
        };
        let ReceiptState::Rejected(rejection) = &receipt.state else {
            panic!("{receipt:?}")
        };
        let failing = rejection.failing.as_ref().unwrap();
        assert_eq!((failing.index, failing.op), (1, Some(failed)));
        let mut outcome = outcome_of(&receipt);
        let detail = receipt.detail.as_ref().map(|detail| detail.0.to_vec());
        outcome.extend(detail.unwrap_or_default());
        assert!(
            recorded_after(&f, &published) == outcome,
            "the whole receipt"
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
        assert_eq!(shown.earlier()["receipt"]["state"], "committed");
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
        assert_eq!(settled["receipt"], receipt(&f, &mut peer, &request).await);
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
        let kept = fs::read(at(&front, &entry)).unwrap();
        let abandon = |front: &Fixture| tell(front, &["request", "abandon"], &[&entry]);
        let told = abandon(&front);
        assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        assert_eq!(told.last["result"], is(&entry, "kept"));
        let message = told.last["error"]["message"].as_str().unwrap();
        let way = format!("deve request resend {entry}");
        assert!(message.contains(&way), "{message}");
        assert_eq!(entries(&front), from_ref(&entry));
        let status = status_of(&f, &mut peer, &request).await;
        assert_eq!(status, StatusOutcome::Unknown);
        assert_eq!(sent(&lossy.seen).len(), 1, "it was only asked about");

        // Nor without an answer: nobody knows what became of it.
        let open = front.base.path().join("open");
        common::private(&open);
        common::mode(&open, 0o755);
        let run = std::mem::replace(&mut front.run, open);
        let told = abandon(&front);
        assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        let message = told.last["error"]["message"].as_str().unwrap();
        assert!(message.contains("EndpointRefused"), "{message}");
        assert_eq!(told.last["result"], is(&entry, "kept"));
        assert!(fs::read(at(&front, &entry)).unwrap() == kept);
        front.run = run;

        // Settled, it goes, and its result is given a last time.
        tell(&front, &["request", "resend"], &[&entry]);
        let told = abandon(&front);
        assert_eq!(told.exit, 0, "{told:?}");
        assert_eq!(told.earlier()["receipt"]["state"], "committed");
        assert_eq!(told.last["result"], is(&entry, "removed"));
        assert!(entries(&front).is_empty());
        assert_eq!(names(&listing(&mut peer, NodeId::ROOT).await), ["a"]);
        assert_eq!(abandon(&front).code(), "EntryNotFound");
    });
}

/// The device key of a second host of the store of `f`, which its first host lets write.
async fn other_key(f: &Fixture, peer: &mut Peer) -> PathBuf {
    let first = f.genesis();
    other_key_by(f, peer, |key| grant(f.repo, key, 2, [first].into())).await
}

/// The same, by the grant that the test makes for the key.
async fn other_key_by(
    f: &Fixture,
    peer: &mut Peer,
    frame: impl FnOnce(SignerKey) -> Vec<u8>,
) -> PathBuf {
    let new = f.base.path().join("new");
    let key = DeviceKey::open_or_create(&new).unwrap().public_key();
    let granted = f.entry(2, &frame(key));
    committed(peer.call(&Call::EntrySubmit(granted)).await.unwrap());
    new
}

/// A grant of the fixture's author as an agent, signed.
fn agent_grant(f: &Fixture, key: SignerKey, n: u8, parents: deve_model::Frontier) -> Vec<u8> {
    let mut op = grant_op(f.repo, key, n, parents);
    let Payload::Grant(rights) = &mut op.payload else {
        unreachable!()
    };
    rights.authors[0].kind = deve_model::ActorKind::Agent;
    signed(&op)
}

/// A store whose host key has an agent as its author, and the ID of the grant that says so.
/// Only such a key can be held as an agent's later.
fn agents_host() -> (Fixture, OpId) {
    let f = Fixture::new();
    let frame = agent_grant(&f, f.key(), 1, deve_model::Frontier::root());
    let first = deve_ledger::op_id(deve_ledger::parse_frame(&frame).unwrap().body);
    let mut store = f.open();
    assert_eq!(
        store.deliver(&frame, &|| Some(2)).unwrap(),
        deve_ledger::Response::New(deve_ledger::State::Admitted)
    );
    store.close().unwrap();
    (f, first)
}

/// Put the key of `old` where the host of `new` holds its agents' keys.
fn hold_as_agent(new: &Path, old: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    let dir = new.join("agents/previous");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .unwrap();
    fs::hard_link(old.join("device.key"), dir.join("device.key")).unwrap();
}

/// D116 holds when the host has the old key as an agent's (D150): a resend does not carry
/// out what was made under it as the host's.
#[test]
fn an_old_host_key_held_as_an_agent_cannot_resend_a_journal_command() {
    with_cli(async {
        let (mut f, _) = agents_host();
        let lossy = Lossy::new(&mut f, "doc.create", true);
        let host = f.start();
        let (_, command) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        lossy.back();
        drop(host);

        // This host has a different key. It also holds the original one as an agent.
        let new = f.base.path().join("new");
        DeviceKey::open_or_create(&new).unwrap();
        exchange_keys(&f, &new);
        hold_as_agent(&f.device, &new);
        let host = f.start();
        let before = sent(&lossy.seen);
        let front = &lossy.front;
        let told = tell(front, &["request", "resend"], &[&command]);
        let mut peer = host.client().await.0;
        assert_eq!(
            names(&listing(&mut peer, NodeId::ROOT).await),
            Vec::<&str>::new()
        );
        assert_eq!((told.exit, told.code()), (3, "JournalKeyUnavailable"));
        assert_eq!(sent(&lossy.seen), before);
        assert_eq!(entries(front), from_ref(&command));
        assert_eq!(tell(front, &["request", "abandon"], &[&command]).exit, 0);
        assert!(entries(front).is_empty());
        assert!(listing(&mut peer, NodeId::ROOT).await.is_empty());
    })
}

/// D116: the host does not know the request, and signs with another key by now. A command is
/// given up, since only a session under the host's own key sends one. A signed entry stays.
#[test]
fn a_command_of_an_old_host_key_can_be_given_up() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.create", true);
        let host = f.start();
        let mut peer = host.client().await.0;
        let new = other_key(&f, &mut peer).await;
        let (request, command) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        lossy.back();
        // A signed entry under that key is also in the journal.
        let (front, seen) = (&lossy.front, &lossy.seen);
        let frame = grant(f.repo, SignerKey([3; 32]), 3, [f.genesis()].into());
        let frames = [&frame[..]];
        let signed = RequestV1::signed_entry(f.repo, &frames).unwrap();
        let grantee = Target {
            kind: TargetKind::Grantee,
            id: vec![3; 32],
        };
        let action = action(&f, "grant", Some(grantee), None);
        let signed = leave(front, &action, 7, None, signed.encode());
        drop((peer, host));
        let host = f.start();
        let abandon = |entry: &str| tell(front, &["request", "abandon"], &[entry]);
        for id in [&command, &signed] {
            let told = abandon(id);
            assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        }
        assert_eq!(entries(front).len(), 2);
        drop(host);
        exchange_keys(&f, &new);
        let host = f.start();
        let told = tell(front, &["request", "resend"], &[&command]);
        assert_eq!((told.exit, told.code()), (3, "JournalKeyUnavailable"));
        assert_eq!(told.last["result"], table([is(&command, "kept")]));
        let before = seen.methods().len();
        let told = abandon(&command);
        assert_eq!(told.exit, 0, "{told:?}");
        assert!(told.settled.is_empty());
        assert_eq!(told.last["result"], is(&command, "removed"));
        assert_eq!(seen.methods().split_off(before), ["hello"]);
        assert_eq!(entries(front), from_ref(&signed));
        drop(host);
        exchange_keys(&f, &new);
        let host = f.start();
        let mut peer = host.client().await.0;
        let status = status_of(&f, &mut peer, &request).await;
        assert_eq!(status, StatusOutcome::Unknown);
        let same = tell(front, &["doc", "create"], &["--path", "/a"]);
        assert_eq!(same.exit, 0, "{same:?}");
        assert_eq!(names(&listing(&mut peer, NodeId::ROOT).await), ["a"]);
        let told = tell(front, &["request", "resend"], &[&signed]);
        assert_eq!(told.exit, 0, "{told:?}");
    });
}

/// A grant to the host's key that names a further person. New sessions have no author then.
async fn further_person(f: &Fixture, peer: &mut Peer, number: u8) -> OpId {
    let mut grant = grant_op(f.repo, f.key(), number, [f.genesis()].into());
    let Payload::Grant(named) = &mut grant.payload else {
        unreachable!()
    };
    named.authors[0].actor = ActorId([5; 32]);
    let grant = Call::EntrySubmit(f.entry(number, &signed(&grant)));
    committed(peer.call(&grant).await.unwrap())
}

async fn revoke(f: &Fixture, peer: &mut Peer, number: u8, of: OpId, after: OpId) {
    let mut end = grant_op(f.repo, f.key(), number, [after].into());
    end.payload = Payload::Revocation(Revocation {
        grant: of,
        reason: RevocationReason::Revoked,
    });
    let end = Call::EntrySubmit(f.entry(number, &signed(&end)));
    committed(peer.call(&end).await.unwrap());
}

/// D128: the host does not know the request, has its key, and has another author by now, or
/// none. A command is given up, since no session that is opened now sends it. A signed entry
/// stays.
#[test]
fn a_command_of_another_author_can_be_given_up() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.create", true);
        let host = f.start();
        let mut peer = host.client().await.0;
        let (request, command) = lost(&lossy, &["doc", "create"], &["--path", "/a"]);
        lossy.back();
        let (front, seen) = (&lossy.front, &lossy.seen);
        let frame = grant(f.repo, SignerKey([3; 32]), 3, [f.genesis()].into());
        let frames = [&frame[..]];
        let signed = RequestV1::signed_entry(f.repo, &frames).unwrap();
        let grantee = Target {
            kind: TargetKind::Grantee,
            id: vec![3; 32],
        };
        let action = action(&f, "grant", Some(grantee), None);
        let signed = leave(front, &action, 7, None, signed.encode());
        let abandon = |entry: &str| tell(front, &["request", "abandon"], &[entry]);

        // A resend shows the way out, and changes nothing. So does the same command.
        let further = further_person(&f, &mut peer, 20).await;
        let told = tell(front, &["request", "resend"], &[&command]);
        assert_eq!((told.exit, told.code()), (3, "AuthorNotBound"));
        assert_eq!(told.last["result"], table([is(&command, "kept")]));
        let message = told.last["error"]["message"].as_str().unwrap();
        let way = "its author is not this device's author now, and `deve request abandon` clears it, together with its input. If it was sent before, the host may still carry it out";
        assert!(message.contains(way), "{message}");
        let same = tell(front, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((same.exit, same.code()), (1, "NeedsConfirmation"));
        assert!(only_new_action(&same, &command).contains(way), "{same:?}");
        let listed = result(ask(front, &["request", "list"], &["--status"]));
        let rows = listed["entries"].as_array().unwrap();
        let unknown = |row: &Value| row["status"] == "unknown";
        assert!(rows.len() == 2 && rows.iter().all(unknown), "{listed}");
        let told = abandon(&signed);
        assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        assert_eq!(told.last["result"], is(&signed, "kept"));

        // The device has its author again, and with it the command could still be sent.
        revoke(&f, &mut peer, 21, further, further).await;
        let told = abandon(&command);
        assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        let message = told.last["error"]["message"].as_str().unwrap();
        let way = format!("deve request resend {command}");
        assert!(message.contains(&way), "{message}");
        assert_eq!(entries(front).len(), 2);

        further_person(&f, &mut peer, 22).await;
        let before = seen.methods().len();
        let told = abandon(&command);
        assert_eq!(told.exit, 0, "{told:?}");
        assert!(told.settled.is_empty());
        assert_eq!(told.last["result"], removed_late(&command));
        assert_eq!(seen.methods()[before..], ["hello", "request.status"]);
        assert_eq!(entries(front), from_ref(&signed));

        // Nothing asks about it any more. It never reached the host, so nothing comes of it.
        let same = tell(front, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((same.exit, same.code()), (1, "AuthorNotBound"));
        let status = status_of(&f, &mut peer, &request).await;
        assert_eq!(status, StatusOutcome::Unknown);
        assert_eq!(listing(&mut peer, NodeId::ROOT).await, []);
        let told = tell(front, &["request", "resend"], &[&signed]);
        assert_eq!(told.exit, 0, "{told:?}");
    });
}

/// D145: giving up a command withdraws nothing. It was sent, and the host has not judged it
/// yet when its entry goes. It is then judged with the author of the session that sent it,
/// and commits as long as a grant that is not revoked names that one.
#[test]
fn a_command_that_was_given_up_can_still_commit() {
    with_cli(async {
        for revoked in [false, true] {
            let mut f = Fixture::initialized();
            let gate = Gate::new(&mut f, "doc.create");
            let host = f.start();
            let mut peer = host.client().await.0;
            let create = ask(&gate.front, &["doc", "create"], &["--path", "/a"]);
            let mut create = Running::spawn(create);
            gate.arrived();
            // The CLI dies. Its message waits, and the host still has its session.
            create.child().kill().unwrap();
            create.child().wait().unwrap();
            let entry = entries(&gate.front).remove(0);
            let request = request_of(&gate.front, &entry);

            let further = further_person(&f, &mut peer, 20).await;
            if revoked {
                revoke(&f, &mut peer, 21, f.genesis(), further).await;
            }
            let before = gate.seen.methods().len();
            let out = done(ask(&gate.front, &["request", "abandon"], &[&entry]));
            let late = "if it was sent before, the host may still carry it out";
            assert_eq!(out, format!("removed {entry}\n  {late}\n"));
            assert_eq!(gate.seen.methods()[before..], ["hello", "request.status"]);
            assert!(entries(&gate.front).is_empty());
            assert_eq!(listing(&mut peer, NodeId::ROOT).await, []);

            gate.open();
            let end = Instant::now() + WAIT;
            let receipt = loop {
                match status_of(&f, &mut peer, &request).await {
                    StatusOutcome::Receipt(receipt) => break receipt,
                    other => assert!(Instant::now() < end, "{other:?}"),
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            };
            let nodes = listing(&mut peer, NodeId::ROOT).await;
            match (&receipt.state, revoked) {
                (ReceiptState::Committed, false) => assert_eq!(names(&nodes), ["a"]),
                (ReceiptState::Rejected(rejection), true) => {
                    assert_eq!(rejection.code, Code::SigningRefusedRevoked);
                    assert_eq!(nodes, []);
                }
                _ => panic!("{receipt:?}"),
            }
            assert!(entries(&gate.front).is_empty());
        }
    });
}

/// One command meets two hosts, and the second one signs with another key. What it says of
/// an entry counts under its own key, whatever the first one's was.
#[test]
fn an_answer_counts_under_the_key_of_the_host_that_gave_it() {
    with_cli(async {
        for replace_key in [true, false] {
            let mut f = Fixture::initialized();
            let gate = Gate::new(&mut f, "request.status");
            let host = f.start();
            let mut peer = host.client().await.0;
            let new = other_key(&f, &mut peer).await;
            // Its key is the one that the store began with, and the CLI has it all the time.
            let entry = create_left(&gate.front, 9, "a", None);
            drop((peer, host));
            // The first query always uses the key that made the entry.
            let host = f.start();
            let mut line = ask(&gate.front, &["request", "abandon"], &[&entry]);
            line.arg("--json");
            let abandon = Running::spawn(line);
            gate.arrived();
            drop(host);
            if replace_key {
                exchange_keys(&f, &new);
            }
            let _host = f.start();
            gate.open();
            let told = abandon.output(Instant::now() + WAIT);
            let told = heard(
                told.status.code().unwrap(),
                &String::from_utf8(told.stdout).unwrap(),
            );
            let methods = gate.seen.methods();
            let asked = methods.iter().filter(|method| *method == "request.status");
            assert_eq!(
                asked.count(),
                if replace_key { 1 } else { 2 },
                "{methods:?}"
            );
            assert_eq!(methods.iter().filter(|m| *m == "hello").count(), 2);
            let (ends, state, left) = match replace_key {
                true => ((0, ""), "removed", vec![]),
                false => ((1, "NotAbandonable"), "kept", vec![entry.clone()]),
            };
            assert_eq!((told.exit, told.code()), ends, "{told:?}");
            assert_eq!(told.last["result"], is(&entry, state));
            assert_eq!(entries(&gate.front), left);
        }
    });
}

/// The host is another one, under another key, before it got the request. The command names
/// the one way that is left, and the entry.
#[test]
fn a_command_whose_host_has_another_key_now_names_one_way() {
    with_cli(async { host_changes_under_a_command(false).await })
}

/// The same when the new host holds the old key as an agent's, so that it would take the
/// command from that key's session (D116, D150).
#[test]
fn a_command_is_not_resent_to_a_host_that_holds_its_key_as_an_agent() {
    with_cli(async { host_changes_under_a_command(true).await })
}

async fn host_changes_under_a_command(held: bool) {
    let (mut f, first) = match held {
        false => {
            let f = Fixture::initialized();
            let first = f.genesis();
            (f, first)
        }
        true => agents_host(),
    };
    let gate = Gate::new(&mut f, "doc.create");
    let host = f.start();
    let mut peer = host.client().await.0;
    // The new host's key has the same author, and must not make it a person's.
    let new = other_key_by(&f, &mut peer, |key| match held {
        false => grant(f.repo, key, 2, [first].into()),
        true => agent_grant(&f, key, 2, [first].into()),
    })
    .await;
    let mut line = ask(&gate.front, &["doc", "create"], &["--path", "/a"]);
    line.arg("--json");
    let create = Running::spawn(line);
    gate.arrived();
    drop((peer, host));
    exchange_keys(&f, &new);
    if held {
        hold_as_agent(&f.device, &new);
    }
    let host = f.start();
    gate.open();
    let told = create.output(Instant::now() + WAIT);
    let told = heard(
        told.status.code().unwrap(),
        &String::from_utf8(told.stdout).unwrap(),
    );
    assert_eq!(
        (told.exit, told.code()),
        (3, "JournalKeyUnavailable"),
        "{told:?}"
    );
    let left = entries(&gate.front);
    assert_eq!(left.len(), 1);
    assert_eq!(sent(&gate.seen).len(), 1, "no resend under a successor key");
    let mut peer = host.client().await.0;
    assert_eq!(listing(&mut peer, NodeId::ROOT).await, []);
}

/// Of two earlier requests one can still be settled, so a resend is a way.
#[test]
fn a_resend_is_named_while_it_can_settle_one() {
    with_cli(async {
        for used in [8, 9] {
            let mut f = Fixture::initialized();
            let (front, _) = behind(&mut f, move |text| {
                let call: Value = serde_json::from_str(text).unwrap();
                match call["method"] == "doc.create" {
                    true => answered(text, &Error::ClockUnavailable(Empty {})),
                    false => Fate::Pass,
                }
            });
            let host = f.start();
            let mut peer = host.client().await.0;
            let left = [8, 9].map(|number| create_left(&front, number, "a", None));
            let other = Command::DirCreate {
                parent: NodeId::ROOT,
                base: base(used),
                name: "other",
            };
            let other = Call::Command(command(&f, used, other));
            committed(peer.call(&other).await.unwrap());
            let same = tell(&front, &["doc", "create"], &["--path", "/a"]);
            assert_eq!((same.exit, same.code()), (1, "NeedsConfirmation"));
            let message = same.last["error"]["message"].as_str().unwrap();
            for said in [&left[0], &left[1], "never settle", "resend` settles it"] {
                assert!(message.contains(said), "{message}");
            }
        }
    });
}

/// A signed entry waits for one that this store does not have.
#[test]
fn cli_journal_abandon_waiting() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let host = f.start();
        let mut peer = host.client().await.0;
        let parent = grant(f.repo, f.key(), 2, [f.genesis()].into());
        let missing = deve_ledger::op_id(deve_ledger::parse_frame(&parent).unwrap().body);
        let frame = grant(f.repo, f.key(), 3, [missing].into());
        let frames = [&frame[..]];
        let signed = RequestV1::signed_entry(f.repo, &frames).unwrap();
        let grantee = Target {
            kind: TargetKind::Grantee,
            id: f.key().0.to_vec(),
        };
        let action = action(&f, "grant", Some(grantee), None);
        let digest = signed.digest();
        let entry = leave(&front, &action, 7, Some(1_800_000_000), signed.encode());

        let told = tell(&front, &["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "RequestWaiting"));
        assert_eq!(told.last["error"]["detail"]["count"], 1, "{told:?}");
        assert_eq!(told.last["result"], table([is(&entry, "waiting")]));
        // The host has it by now, and says so before it is sent. It is sent all the same.
        let before = seen.methods().len();
        let told = tell(&front, &["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "RequestWaiting"));
        assert_eq!(told.last["error"]["detail"]["count"], 1, "{told:?}");
        assert_eq!(told.last["result"], table([is(&entry, "waiting")]));
        let again = ["hello", "request.status", "entry.submit"];
        assert_eq!(seen.methods()[before..], again);
        let listed = result(ask(&front, &["request", "list"], &["--status"]));
        let more = json!({"method": "grant", "created": "1800000000", "status": "waiting"});
        assert_eq!(listed, list([in_list(&entry, "orphaned", more)]));

        let before = seen.methods().len();
        let told = tell(&front, &["request", "abandon"], &[&entry]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert!(told.settled.is_empty());
        assert_eq!(told.last["result"], removed_late(&entry));
        assert_eq!(seen.methods()[before..], ["hello", "request.status"]);
        let listed = result(ask(&front, &["request", "list"], &["--all"]));
        assert_eq!(listed, list([]));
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

        // What it waits for comes, and then a resend that was on its way.
        let parent = Call::EntrySubmit(f.entry(2, &parent));
        committed(peer.call(&parent).await.unwrap());
        let late = Call::EntrySubmit(f.entry(7, &frame));
        committed(peer.call(&late).await.unwrap());
    });
}

#[test]
fn cli_journal_list() {
    with_cli(async {
        let mut f = Fixture::initialized();
        // Nothing is made for it, and no host is started.
        let none = result(ask(&f, &["request", "list"], &["--status"]));
        assert_eq!(none, list([]));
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
        let time = listed["entries"][0]["created"].as_str().unwrap();
        let row = in_list(&entry, "orphaned", json!({"created": time}));
        assert_eq!(listed, list([row]));
        assert!((before..=after).contains(&time.parse().unwrap()));
        assert_eq!(lossy.seen.methods().len(), hellos, "nobody was asked");

        // Beside it a damaged one, one that nobody sent, and one for a taken name, which the
        // host has rejected. Each has its own answer, and no result is given.
        lossy.back();
        let damaged = create_left(front, 0x31, "b", None);
        let mut bytes = fs::read(at(front, &damaged)).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(at(front, &damaged), bytes).unwrap();
        let fresh = create_left(front, 0x32, "c", None);
        let taken = create_left(front, 0x33, "a", None);
        tell(front, &["request", "resend"], &[&taken]);
        let written = sent(&lossy.seen).len();
        let told = tell(front, &["request", "list"], &["--status"]);
        assert_eq!((told.exit, told.settled.len()), (0, 0));
        let committed = json!({"created": time, "status": "committed"});
        let rejected = json!({"status": "rejected", "code": "NameExists"});
        let expected = [
            in_list(&entry, "orphaned", committed),
            in_list(&damaged, "corrupt", json!({})),
            in_list(&fresh, "orphaned", json!({"status": "unknown"})),
            in_list(&taken, "orphaned", rejected),
        ];
        assert_eq!(told.last["result"], list(expected));
        assert_eq!(sent(&lossy.seen).len(), written, "and nothing is sent");
        assert_eq!(entries(front).len(), 4, "they stay");
        let (_, out, _) = said(ask(front, &["request", "list"], &["--status"]));
        assert_eq!(out.lines().count(), 4, "nor for people: {out}");
        for left in [&damaged, &fresh, &taken] {
            fs::remove_file(at(front, left)).unwrap();
        }

        // What is not the journal's is named, and left alone.
        let journal = root(front).join("journal");
        fs::write(journal.join("notes\n.txt"), "mine").unwrap();
        common::private(&root(front).join("rejected"));
        fs::write(root(front).join("rejected/other"), "mine").unwrap();
        let listed = result(ask(front, &["request", "list"], &[]));
        let unknown = json!(["journal/notes\n.txt", "rejected/other"]);
        assert_eq!(listed["unknown_files"], unknown);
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
        let unheard = |mut command: std::process::Command| {
            let (reader, writer) = pipe().unwrap();
            drop(reader);
            command.stdout(writer).stderr(Stdio::piped());
            let out = command.spawn().unwrap().wait_with_output().unwrap();
            (out.status.code(), String::from_utf8(out.stderr).unwrap())
        };
        for (n, form) in [&["--json"][..], &[]].iter().enumerate() {
            let path = format!("/{n}");
            let mut create = ask(&f, &["doc", "create"], &["--path", &path]);
            create.args(*form);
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

        // Once it is deleted, its path leads nowhere. What became of the delete is said all
        // the same, since the journal is looked at before the path.
        let delete = || ask(&f, &["tree", "delete"], &["--path", "/0"]);
        assert_eq!(unheard(delete()).0, Some(3));
        let left = entries(&f);
        assert_eq!(left.len(), 1);
        assert_eq!(names(&listing(&mut peer, NodeId::ROOT).await), ["1"]);
        let again = common::writes::told(delete());
        assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
        let settled = again.earlier();
        assert_eq!(settled["request"]["request_id"], left[0][65..]);
        assert_eq!(settled["receipt"]["state"], "committed");
        assert!(entries(&f).is_empty());
        assert_eq!(common::writes::told(delete()).code(), "PathNotFound");
    });
}

/// A commit that reports an error, before it is durable or after, ends that opening of the
/// store. The same command asks the next one, in the same process, and sends its request
/// again only where it is not known.
#[test]
fn cli_journal_commit_error_resend() {
    with_cli(async {
        for error in COMMIT_ERRORS {
            let mut f = Fixture::initialized();
            let (front, seen) = behind(&mut f, |_| Fate::Pass);
            let host = commit_failing(&f, error);
            let mut line = ask(&front, &["doc", "create"], &["--path", "/a"]);
            line.arg("--json");
            let command = Running::spawn(line);
            let _ = host.failed_instance();
            let out = command.output(Instant::now() + WAIT);
            let told = heard(0, &String::from_utf8(out.stdout).unwrap());
            let settled = told.own();
            assert!(entries(&front).is_empty());

            // It asks first, and then sends what it sent before, if the host has nothing.
            let calls = seen.calls().into_iter();
            let mut calls: Vec<_> = calls
                .skip_while(|call| call["method"] != "doc.create")
                .map(|call| (call["method"].clone(), call["params"].clone()))
                .collect();
            let (_, first) = calls.remove(0);
            let status = json!({"request_id": first["request_id"], "digest": first["digest"]});
            assert_eq!(calls[0].0, "hello", "{error:?}");
            assert_eq!(calls[1], (json!("request.status"), status), "{error:?}");
            let again = match error {
                CommitError::Refused => vec![(json!("doc.create"), first)],
                CommitError::Published | CommitError::Returned => Vec::new(),
            };
            assert_eq!(calls[2..], again, "{error:?}");

            drop(host);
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
        assert_eq!(told.last["result"], table([is(&entry, "kept")]));
        let listed = result(ask(&front, &["request", "list"], &["--status"]));
        let row = in_list(&entry, "orphaned", json!({"status": "conflict"}));
        assert_eq!(listed, list([row]));
        let same = tell(&front, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((same.exit, same.code()), (1, "NeedsConfirmation"));
        only_new_action(&same, &entry);
        assert_eq!(sent(&seen), Vec::<String>::new());

        let published = fs::read(at(&front, &entry)).unwrap();
        let (exit, out, err) = said(ask(&front, &["request", "abandon"], &[&entry]));
        assert_eq!((exit, &err[..]), (0, ""), "it is no receipt: {out}");
        let records = files(&front, "rejected");
        assert_eq!(records.len(), 1);
        let record = root(&front).join("rejected").join(&records[0]);
        let expected = format!(
            "removed {entry}\n  RequestConflict, record {}\n",
            record.display()
        );
        assert_eq!(out, expected);
        // The entry as it was, and that another request had its ID.
        let record = fs::read(record).unwrap();
        let (kept, outcome) = record[6..record.len() - 32].split_at(published.len());
        assert!(kept == published && outcome == [2]);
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
        let again = ["hello", "request.status"].repeat(STATUSES);
        assert_eq!(methods[at.unwrap() + 1..], again);
        let names = |call: Value| ["request_id", "digest"].map(|name| call["params"][name].clone());
        let mut calls = lossy.seen.calls();
        calls.retain(|call| call["params"].get("digest").is_some());
        let about: Vec<_> = calls.into_iter().map(names).collect();
        assert_eq!(about.len(), 1 + STATUSES);
        assert!(about.iter().all(|one| *one == about[0]), "{about:?}");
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
        let (front, seen) = behind(&mut f, |text| match method(text) == "request.status" {
            true => Fate::Hold,
            false => Fate::Pass,
        });
        let _host = f.start();
        let entry = create_left(&front, 0x31, "a", None);
        let kept = fs::read(at(&front, &entry)).unwrap();
        let late = |words: &[&str], args: &[&str]| {
            tell(&front, words, &[args, &["--deadline-ms", "1500"]].concat())
        };
        let told = late(&["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "DeadlineExceeded"));
        assert_eq!(told.last["result"], table([is(&entry, "kept")]));
        let told = late(&["request", "abandon"], &[&entry]);
        assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        assert_eq!(told.last["result"], is(&entry, "kept"));
        // The command's own request is not made yet.
        let told = late(&["doc", "create"], &["--path", "/a"]);
        assert_eq!((told.exit, told.code()), (1, "DeadlineExceeded"));
        assert_eq!(entries(&front), from_ref(&entry));
        assert!(fs::read(at(&front, &entry)).unwrap() == kept);
        assert!(sent(&seen).is_empty());

        // It never came to the damaged one, and says that it is damaged all the same.
        let damaged = create_left(&front, 0x32, "b", None);
        let mut bytes = fs::read(at(&front, &damaged)).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(at(&front, &damaged), bytes).unwrap();
        let told = late(&["request", "resend"], &["--all"]);
        assert_eq!((told.exit, told.code()), (3, "DeadlineExceeded"));
        let rows = table([is(&entry, "kept"), is(&damaged, "corrupt")]);
        assert_eq!(told.last["result"], rows);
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
        let mut held: Vec<String> = [0x31, 0x32]
            .map(|n| create_left(&f, n, &format!("{n}"), None))
            .into();
        // One of another action, which has no other entry.
        let nobody = NodeId([0xfe; 32]);
        let delete = Command::TreeDelete {
            node: nobody,
            base: base(0x33),
        };
        let target = Target {
            kind: TargetKind::Node,
            id: nobody.0.to_vec(),
        };
        let one = action(&f, "tree.delete", Some(target), None);
        held.push(leave(&f, &one, 0x33, None, request(&f, delete)));
        // Locks that nobody gives back, as other processes would have them.
        let mut journals = [0; 3].map(|_| Journal::open(&state).unwrap());
        let works: Vec<_> = journals
            .iter_mut()
            .zip(&held)
            .map(|(journal, id)| {
                let id = EntryId::parse(id).unwrap();
                let mut work = journal.work(id, Role::Resend, Patience::For(Duration::ZERO));
                assert!(matches!(work.run().unwrap(), Want::Status(_)));
                work
            })
            .collect();
        // A deadline of the user's own takes its place, also where it is a longer one, for
        // one entry and for several.
        let started = Instant::now();
        let create = |more: &[&str]| {
            let args = [&["--path", "/a", "--json"], more].concat();
            Running::spawn(ask(&f, &["doc", "create"], &args))
        };
        let (short, long) = (create(&[]), create(&["--deadline-ms", "36000"]));
        let nobody = id(nobody);
        let args = ["--id", &nobody, "--json", "--deadline-ms", "36000"];
        let one = Running::spawn(ask(&f, &["tree", "delete"], &args));
        // Each with a clock of its own, so that one which ends early is seen.
        let ends = [(short, 30), (long, 36), (one, 36)].map(|(waits, seconds)| {
            std::thread::spawn(move || {
                let out = waits.output(started + Duration::from_secs(55));
                (out, started.elapsed(), seconds)
            })
        });
        for end in ends {
            let (out, took, seconds) = end.join().unwrap();
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            let out = String::from_utf8(out.stdout).unwrap();
            assert!(out.contains("RequestInFlight"), "{out}");
            let bound = Duration::from_secs(seconds);
            assert!(took >= bound && took < bound + WAIT / 2, "{took:?}");
        }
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
            (&file, 0o000, "StateInsecure"),
            // Another user could read it, or could have written it.
            (&file, 0o640, "StateInsecure"),
            (&file, 0o620, "StateInsecure"),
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
        let expected = table([settled(&good), settled(&taken)]);
        assert_eq!(told.last["result"], expected);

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
        // A rejected one after it, and a good one last.
        let next = create_left(&front, 0x34, "dir", None);
        let last = create_left(&front, 0x35, "b", None);
        let told = tell(&front, &["request", "resend"], &["--all"]);
        assert_eq!((told.exit, told.code()), (3, "ClockUnavailable"));
        // One that stays does not keep the next from its turn.
        let expected = table([
            settled(&good),
            settled(&taken),
            is(&open, "kept"),
            settled(&next),
            settled(&last),
        ]);
        assert_eq!(told.last["result"], expected);
        let number = |settled: &Value| settled["request"]["request_id"].clone();
        let given: Vec<_> = told.settled.iter().map(number).collect();
        assert_eq!(given, [&good, &taken, &next, &last].map(|id| &id[65..]));
        fs::remove_file(at(&front, &open)).unwrap();
        let told = tell(&front, &["request", "resend"], &["--all"]);
        assert_eq!(
            (told.exit, told.code()),
            (1, "NameExists"),
            "the last is good"
        );
        // A rejected one that is given up leaves its record.
        let told = tell(&front, &["request", "abandon"], &[&taken]);
        assert_eq!(told.exit, 0, "whatever its receipt said: {told:?}");
        assert_eq!(told.last["result"], is(&taken, "removed"));
        assert_eq!(files(&front, "rejected").len(), 1);
        assert_eq!(entries(&front).len(), 3);
    });
}
