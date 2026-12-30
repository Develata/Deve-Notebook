//! P7 part 4: a command whose output, files, time or host fails at a bad moment. What it
//! leaves, and what it says of that.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    cli::{Untouched, ask, asked, everything, in_places, result, root, said},
    private,
    relay::{Fate, answered, behind, method},
    writes::{
        base, commits, create_left, created, entries, files, heard, in_list, inside, inside_to, is,
        leave, list, listing, names, request, request_of, sent, settled, table, tell, told,
        with_cli,
    },
};
use deve_app::{
    journal::{EntryId, Journal, Target, TargetKind, Want},
    steps::break_syncs,
};
use deve_ledger::store::codec::RequestKey;
use deve_local::state::{self, StateRoot};
use deve_model::{
    NodeId,
    request::{Command, EditInput, Splice},
    wire::{
        Error, FatalDetail, FatalOutcome, IncompatibleDetail, IncompatibleReason, MESSAGE_BYTES,
        SupportedVersions,
    },
};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::symlink,
    process::Command as Process,
    slice::from_ref,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

fn create(f: &Fixture, path: &str) -> Process {
    let mut create = create_for_people(f, path);
    create.arg("--json");
    create
}

fn create_for_people(f: &Fixture, path: &str) -> Process {
    ask(f, &["doc", "create"], &["--path", path])
}

/// Change the last byte of what an entry holds.
fn damage(f: &Fixture, entry: &str) {
    let path = root(f).join("journal").join(format!("{entry}.req"));
    let mut bytes = fs::read(&path).unwrap();
    let last = bytes.len() - 33;
    bytes[last] ^= 1;
    fs::write(&path, bytes).unwrap();
}

/// Standard output ends before the receipt is out, or after it. Only the first is a request
/// without a result: after it the exit code is the receipt's, whatever becomes of the last
/// line. Each line is one write and one flush.
#[test]
fn a_result_that_was_given_decides_the_exit() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        for (rejected, calls) in [false, true]
            .into_iter()
            .flat_map(|rejected| (0..=4).map(move |calls| (rejected, calls)))
        {
            let path = format!("/{rejected}{calls}");
            if rejected {
                commits(&f, &["dir", "create"], &["--path", &path]);
            }
            let nodes = listing(&mut peer, NodeId::ROOT).await.len() + usize::from(!rejected);
            let made = inside_to(&create(&f, &path), calls, |_| {});
            let (exit, out) = made.join().unwrap();
            let given = calls >= 2;
            let class = if given { i32::from(rejected) } else { 3 };
            assert_eq!(exit, class, "{path}: {out}");
            assert_eq!(out.contains("settled"), calls > 0, "{path}: {out}");
            assert_eq!(entries(&f).len(), usize::from(!given), "{path}");
            let again = tell(&f, &["doc", "create"], &["--path", &path]);
            let code = match given {
                true => "NameExists",
                false => "RecoveredPending",
            };
            assert_eq!((again.exit, again.code()), (1, code), "{path}");
            assert_eq!(listing(&mut peer, NodeId::ROOT).await.len(), nodes);
        }
        // The same for the two commands that give a result of an earlier one.
        let mut n = 0x30;
        for command in ["resend", "abandon"] {
            for calls in 0..=4 {
                n += 1;
                let entry = create_left(&f, n, &format!("{n}"), None);
                tell(&f, &["request", "resend"], &[&entry]);
                let mut line = ask(&f, &["request", command], &[&entry]);
                line.arg("--json");
                let (exit, out) = inside_to(&line, calls, |_| {}).join().unwrap();
                let given = calls >= 2;
                assert_eq!(exit, if given { 0 } else { 3 }, "{command}{calls}: {out}");
                let gone = given && command == "abandon";
                assert_eq!(entries(&f).is_empty(), gone, "{command}{calls}");
                if !gone {
                    tell(&f, &["request", "abandon"], &[&entry]);
                }
            }
        }
        // People get the way to clear it with the receipt, and not after it.
        for (name, exit) in [("people", 0), ("0x", 0), ("people", 1)] {
            n += 1;
            let entry = create_left(&f, n, name, None);
            let line = ask(&f, &["request", "resend"], &[&entry]);
            for (calls, exit) in [(1, 3), (2, exit), (usize::MAX, exit)] {
                let (code, out) = inside_to(&line, calls, |_| {}).join().unwrap();
                assert_eq!(code, exit, "{calls}: {out}");
                let clear = format!("`deve request abandon {entry}`");
                assert!(out.contains(&clear), "{calls}: {out}");
            }
            tell(&f, &["request", "abandon"], &[&entry]);
        }
    });
}

/// The last fsync of all fails: the result is given and the entry is gone, so that is how
/// the command ends. That the entry may come back is said beside it.
#[test]
fn a_failed_fsync_after_the_end_is_a_notice() {
    with_cli(async {
        let f = Fixture::initialized();
        let _host = f.start();
        let journal = root(&f).join("journal");
        let breaks = || {
            let journal = journal.clone();
            move |step: &str| {
                if step.starts_with("Unlink") {
                    break_syncs(&journal);
                }
            }
        };
        let abandoned = create_left(&f, 0x31, "b", None);
        tell(&f, &["request", "resend"], &[&abandoned]);
        let mut abandon = ask(&f, &["request", "abandon"], &[&abandoned]);
        abandon.arg("--json");
        // One that commits, one that is rejected, and one of an earlier command.
        for (line, exit) in [(abandon, 0), (create(&f, "/a"), 0), (create(&f, "/a"), 1)] {
            let (code, out) = inside(&line, breaks()).join().unwrap();
            let told = heard(code, &out);
            assert_eq!(told.exit, exit, "{told:?}");
            assert_eq!(told.settled.len(), 1, "{told:?}");
            let why = told.last["notices"]["unsynced"].as_str().unwrap();
            assert!(why.contains("with the same result: StateIo"), "{why}");
            assert!(entries(&f).is_empty());
        }
        // One that is given up has no result, and could not have the same one.
        let damaged = create_left(&f, 0x32, "d", None);
        damage(&f, &damaged);
        let mut abandon = ask(&f, &["request", "abandon"], &[&damaged]);
        abandon.arg("--json");
        let (code, out) = inside(&abandon, breaks()).join().unwrap();
        let told = heard(code, &out);
        assert_eq!((told.exit, told.settled.len()), (0, 0), "{told:?}");
        // Nobody can tell what it asked for, so nobody can rule it out.
        assert_eq!(told.last["result"]["may_still_commit"], true);
        let why = told.last["notices"]["unsynced"].as_str().unwrap();
        // Also if no host has it now: one could take it then.
        let expected = "a request that was given up may be back after a power loss, and may still be carried out: StateIo";
        assert!(why.starts_with(expected), "{why}");
        let told = tell(&f, &["doc", "create"], &["--path", "/c"]);
        assert_eq!(told.last["notices"], json!({"orphaned": 0}));
    });
}

/// The request has its name, and the fsync after that fails: it may be sent some day, so
/// the answer says which one it is. It does so also when another command was quicker, and
/// took the entry, settled it and removed it: the user would make the request again.
#[test]
fn a_request_that_may_be_there_is_named() {
    with_cli(async {
        for taken in [false, true] {
            let mut f = Fixture::initialized();
            let (front, seen) = behind(&mut f, |_| Fate::Pass);
            let _host = f.start();
            let journal = root(&front).join("journal");
            let aside = f.base.path().join("aside");
            let (directory, to) = (journal.clone(), aside.clone());
            let breaks = move |step: &str| {
                if step == "Link" {
                    break_syncs(&directory);
                    let entry = fs::read_dir(&directory).unwrap().next();
                    let entry = entry.unwrap().unwrap().path();
                    if taken {
                        fs::rename(&entry, &to).unwrap();
                    }
                }
            };
            let (exit, out) = inside(&create(&front, "/a"), breaks).join().unwrap();
            let told = heard(exit, &out);
            assert_eq!((told.exit, told.code()), (3, "StateIo"), "{told:?}");
            let request = names(&told.last["request"]);
            let id = ["creating_key", "request_id"].map(|name| request[name].as_str().unwrap());
            let entry = id.join("-");
            let file = journal.join(format!("{entry}.req"));
            if taken {
                assert!(!file.exists());
                fs::rename(&aside, &file).unwrap();
            }
            assert_eq!(request, request_of(&front, &entry));
            if taken {
                fs::remove_file(&file).unwrap();
            }
            assert_eq!(entries(&front).len(), usize::from(!taken));
            assert!(sent(&seen).is_empty());
            let told = tell(&front, &["doc", "create"], &["--path", "/a"]);
            if taken {
                assert_eq!(told.exit, 0, "{told:?}");
                continue;
            }
            assert_eq!(told.code(), "RecoveredPending");
            assert_eq!(told.earlier()["receipt"]["state"], "committed");
        }
    });
}

/// `cli_deadline`: the time is up while the command works on its files. What has no name in
/// the journal by then gets none, and what is not sent by then stays there.
#[test]
fn a_deadline_that_passes_at_the_files() {
    const LIMIT: Duration = Duration::from_secs(2);
    with_cli(async {
        for (at, exit) in [("temp-synced", 1), ("Sync", 3)] {
            let mut f = Fixture::initialized();
            let (front, seen) = behind(&mut f, |_| Fate::Pass);
            let _host = f.start();
            let mut line = create(&front, "/a");
            line.args(["--deadline-ms", &LIMIT.as_millis().to_string()]);
            let late = move |step: &str| {
                let now = Instant::now();
                while step == at && now.elapsed() <= LIMIT {
                    thread::sleep(LIMIT.saturating_sub(now.elapsed()));
                }
            };
            let (code, out) = inside(&line, late).join().unwrap();
            let told = heard(code, &out);
            assert_eq!((told.exit, told.code()), (exit, "DeadlineExceeded"), "{at}");
            assert_eq!(
                files(&front, "journal").len(),
                usize::from(exit == 3),
                "{at}"
            );
            assert_eq!(told.last.get("request").is_some(), exit == 3, "{at}");
            assert!(sent(&seen).is_empty(), "{at}");
            assert!(!seen.methods().contains(&"request.status".to_owned()));
        }
    });
}

/// A host that ends says why in its Close, where it has no answer to say it in. A damaged
/// store is worth one more host, and no more.
#[test]
fn a_damaged_store_is_reported_however_it_is_said() {
    // What the messages about the request get, the last for every later one too, how often
    // the CLI greets a host in all, and what it says in the end.
    type Says = fn(&str) -> Fate;
    let answers: Says = |text| {
        let outcome = (method(text) == "doc.create").then_some(FatalOutcome::Unknown);
        answered(text, &Error::StoreCorrupt(FatalDetail { outcome }))
    };
    let damaged: Says = |_| Fate::Close(1011, "StoreCorrupt");
    let failed: Says = |_| Fate::Close(1011, "StoreIo");
    let lost: Says = |_| Fate::Cut;
    let well: Says = |_| Fate::Pass;
    let cases: [(&[Says], usize, &'static str); 9] = [
        (&[damaged], 2, "StoreCorrupt"),
        (&[damaged, answers], 2, "StoreCorrupt"),
        (&[answers, damaged], 2, "StoreCorrupt"),
        // The damage is known, so another loss is not one more reason to try.
        (&[answers, lost], 2, "StoreCorrupt"),
        (&[damaged, lost], 2, "StoreCorrupt"),
        (&[damaged, well], 2, ""),
        (&[failed], 4, "RequestUnanswered"),
        // It is found when the CLI does not try again anyway.
        (&[lost, lost, lost, damaged], 4, "StoreCorrupt"),
        (&[lost, failed, lost, answers], 4, "StoreCorrupt"),
    ];
    let cases = cases.map(|(says, hosts, code)| (says.to_vec(), hosts, code));
    with_cli(async move {
        for (n, (says, hosts, code)) in cases.into_iter().enumerate() {
            let mut f = Fixture::initialized();
            let begun = Mutex::new(0);
            let (front, seen) = behind(&mut f, move |text| {
                if !["doc.create", "request.status"].contains(&&method(text)[..]) {
                    return Fate::Pass;
                }
                let mut begun = begun.lock().unwrap();
                *begun += 1;
                says[says.len().min(*begun) - 1](text)
            });
            let _host = f.start();
            let told = tell(&front, &["doc", "create"], &["--path", "/a"]);
            let exit = if code.is_empty() { 0 } else { 3 };
            assert_eq!((told.exit, told.code()), (exit, code), "{n}: {told:?}");
            let methods = seen.methods();
            let hellos = methods.iter().filter(|method| *method == "hello").count();
            assert_eq!(hellos, hosts, "{n}: {methods:?}");
            assert_eq!(entries(&front).len(), usize::from(exit == 3), "{n}");
            if code == "StoreCorrupt" {
                let message = told.last["error"]["message"].as_str().unwrap();
                assert!(message.contains("restore a backup"), "{message}");
                assert!(message.contains("deve recover --store"), "{message}");
            }
        }
    });
}

/// The damage that a host found at one request is no reason for what happens to the next,
/// once the first has its result.
#[test]
fn damage_is_forgotten_with_the_request_that_met_it() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let numbers = [0x31, 0x32].map(|n| format!("{n:02x}").repeat(16));
        let met = Mutex::new([false; 2]);
        let (front, _) = behind(&mut f, move |text| {
            for (n, number) in numbers.iter().enumerate() {
                if text.contains(number) && !std::mem::replace(&mut met.lock().unwrap()[n], true) {
                    return match n {
                        0 => Fate::Close(1011, "StoreCorrupt"),
                        _ => Fate::Cut,
                    };
                }
            }
            Fate::Pass
        });
        let _host = f.start();
        let left = [(0x31, "a"), (0x32, "b")].map(|(n, name)| create_left(&front, n, name, None));
        let told = tell(&front, &["request", "resend"], &["--all"]);
        assert_eq!((told.exit, told.settled.len()), (0, 2), "{told:?}");
        assert_eq!(told.last["result"], table(left.map(|id| settled(&id))));
    });
}

/// What a failure says to do is said also where another one is the end of the command: one
/// that keeps an entry, and one that came after an entry in flight.
#[test]
fn what_to_do_is_said_however_the_command_ends() {
    with_cli(async {
        let f = Fixture::initialized();
        let entry = create_left(&f, 0x32, "a", None);
        fs::write(f.store.join("ledger.redb"), b"no database").unwrap();
        let advice = "deve recover --store";
        let told = tell(&f, &["request", "abandon"], &[&entry]);
        assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        assert_eq!(told.last["result"], is(&entry, "kept"));
        let message = told.last["error"]["message"].as_str().unwrap();
        for part in ["the request stays: StoreCorrupt", advice] {
            assert!(message.contains(part), "{part}: {message}");
        }
        let hint = told.last["notices"]["hint"].as_str().unwrap();
        assert!(hint.contains(advice), "{hint}");

        // This process works on an entry that comes first.
        let root = StateRoot::open(&state::root(&root(&f)).unwrap()).unwrap();
        let mut journal = Journal::open(&root).unwrap();
        let parent = Target {
            kind: TargetKind::Parent,
            id: NodeId::ROOT.0.to_vec(),
        };
        let action = common::writes::action(&f, "doc.create", Some(parent), Some("/b"));
        let key = RequestKey {
            creating_key: f.key(),
            request_id: [0x31; 16],
        };
        let make = Command::DocCreate {
            parent: NodeId::ROOT,
            base: base(0x31),
            name: "b",
        };
        fs::remove_file(root.path("journal").join(format!("{entry}.req"))).unwrap();
        let held = journal.publish(&action, key, None, request(&f, make));
        let mut held = held.unwrap();
        assert!(matches!(held.run().unwrap(), Want::Send(_)));
        let entry = create_left(&f, 0x32, "a", None);
        let told = tell(&f, &["request", "resend"], &["--all"]);
        assert_eq!((told.exit, told.code()), (3, "StoreCorrupt"), "{told:?}");
        let rows = [
            is(&EntryId(key).to_string(), "in_flight"),
            is(&entry, "kept"),
        ];
        assert_eq!(told.last["result"], table(rows));
        let hint = told.last["notices"]["hint"].as_str().unwrap();
        assert!(hint.contains(advice), "{hint}");
        common::writes::end_host(&f).await;
    });
}

/// What the other end of a connection wrote is shown in one line, in a question too.
#[test]
fn a_reason_of_a_host_makes_no_lines_in_a_question() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, _) = behind(&mut f, |text| match method(text) == "request.status" {
            true => Fate::Close(1011, "gone\n\tNothing is left to do"),
            false => Fate::Pass,
        });
        let _host = f.start();
        let entry = create_left(&front, 0x31, "a", None);
        let ((exit, out, _), shown) = asked(create_for_people(&front, "/a"), "no\n");
        assert_eq!(exit, 1, "{out}");
        assert!(shown.contains(&entry), "{shown}");
        assert!(shown.contains("gone\\n\\tNothing is left to do"), "{shown}");
        assert!(!shown.contains("\tNothing"), "{shown}");
    });
}

/// What a command says of the journal it says whatever fails before a host answers. An
/// entry in flight is not counted.
#[test]
fn the_open_requests_are_counted_before_anything_else_fails() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |text| match method(text) == "hello" {
            true => answered(text, &incompatible()),
            false => Fate::Pass,
        });
        let _host = f.start();
        let entry = create_left(&front, 0x31, "a", None);
        let there = f.base.path().join("there");
        fs::write(&there, "mine").unwrap();
        let checkout = |file: &str| {
            let mut checkout = ask(&front, &["checkout"], &["--tree"]);
            checkout.arg("--output").arg(f.base.path().join(file));
            told(checkout)
        };
        for (file, code) in [
            ("there", "CheckoutRefused:Exists"),
            ("missing/new", "CheckoutIo"),
            ("new", "IncompatibleClient"),
        ] {
            let told = checkout(file);
            assert_eq!((told.exit, told.code()), (1, code));
            assert_eq!(told.last["notices"], json!({"orphaned": 1}), "{code}");
        }
        let written = tell(&front, &["doc", "create"], &["--path", "/b"]);
        assert_eq!((written.exit, written.code()), (1, "IncompatibleClient"));
        assert_eq!(written.named(), from_ref(&entry));
        assert!(seen.methods().iter().all(|method| method == "hello"));
        assert_eq!(fs::read_to_string(&there).unwrap(), "mine");
    });
}

/// A host may take less than the CLI makes. Such a request is not made there, and one of an
/// earlier host is not tried again and again.
#[test]
fn a_request_over_the_limit_of_this_host() {
    // Less than the CLI's own bound, and than one message of its own.
    const LIMIT: u32 = 1 << 20;
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let _host = f.start_with(|config, _| {
            let limits = &mut config.limits.wire;
            (limits.message_bytes, limits.request_bytes) = (LIMIT, LIMIT);
            limits.part_bytes = LIMIT / 2;
        });
        let doc = commits(&front, &["doc", "create"], &["--path", "/doc"]);
        let doc = created(&doc);
        let text: &'static str = "a".repeat(MESSAGE_BYTES).leak();
        let file = f.base.path().join("splices");
        let splices = json!([{"pos": 0, "len": 0, "text": text}]);
        fs::write(&file, splices.to_string()).unwrap();
        let file = file.to_str().unwrap();
        let args = ["--path", "/doc", "--base", "tip", "--splices", file];
        let written = sent(&seen).len();
        let told = tell(&front, &["doc", "edit"], &args);
        assert_eq!((told.exit, told.code()), (1, "RequestTooLarge"), "{told:?}");
        assert!(entries(&front).is_empty());

        let splice = Splice {
            pos: 0,
            len: 0,
            text,
        };
        let edit = Command::DocEdit {
            doc,
            base: base(0x31),
            merge: false,
            input: EditInput::Splices(vec![splice]),
        };
        let target = Target {
            kind: TargetKind::Document,
            id: doc.0.to_vec(),
        };
        let action = common::writes::action(&front, "doc.edit", Some(target), Some("/doc"));
        let entry = leave(&front, &action, 0x31, None, request(&f, edit));
        let before = seen.methods().len();
        let told = tell(&front, &["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, "RequestTooLarge"), "{told:?}");
        assert_eq!(told.last["result"], table([is(&entry, "kept")]));
        assert_eq!(seen.methods()[before..], ["hello", "request.status"]);
        assert_eq!(sent(&seen).len(), written);
    });
}

/// Of two earlier requests of the action the first has its result, and the second no answer
/// in time. That one was given is what the answer is about.
#[test]
fn a_result_comes_before_what_failed_after_it() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let second = format!("\"{}\"", "32".repeat(16));
        let (front, _) = behind(&mut f, move |text| match text.contains(&second) {
            true => Fate::Hold,
            false => Fate::Pass,
        });
        let _host = f.start();
        let first = create_left(&front, 0x31, "a", None);
        let second = create_left(&front, 0x32, "b", None);
        let args = ["--path", "/c", "--deadline-ms", "3000"];
        let told = tell(&front, &["doc", "create"], &args);
        assert_eq!(
            (told.exit, told.code()),
            (1, "RecoveredPending"),
            "{told:?}"
        );
        assert_eq!(told.earlier()["request"]["request_id"], first[65..]);
        let message = told.last["error"]["message"].as_str().unwrap();
        assert!(message.contains(&second), "{message}");
        assert_eq!(told.named(), from_ref(&second));
        assert_eq!(entries(&front), from_ref(&second));
    });
}

fn incompatible() -> Error<'static> {
    let versions = SupportedVersions { supported: vec![2] };
    Error::IncompatibleClient(IncompatibleDetail {
        reason: IncompatibleReason::Version(versions),
    })
}

/// `request list --status` without a host that answers: what can be listed is, and the
/// error is the host's.
#[test]
fn a_listing_says_what_it_can() {
    with_cli(async {
        for refused in ["hello", "request.status"] {
            let mut f = Fixture::initialized();
            let (front, seen) = behind(&mut f, move |text| {
                // The second entry is the one that gets no answer.
                match method(text) == refused {
                    true if refused == "hello" => answered(text, &incompatible()),
                    true if text.contains(&"32".repeat(16)) => Fate::Cut,
                    _ => Fate::Pass,
                }
            });
            let _host = f.start();
            let left = [0x31, 0x32, 0x33].map(|n| create_left(&front, n, "a", None));
            let told = tell(&front, &["request", "list"], &["--status"]);
            let code = match refused {
                "hello" => "IncompatibleClient",
                _ => "RequestUnanswered",
            };
            assert_eq!((told.exit, told.code()), (1, code));
            let status = (refused != "hello").then_some("unknown");
            let expected = [
                in_list(&left[0], "orphaned", json!({"status": status})),
                in_list(&left[1], "orphaned", json!({})),
                in_list(&left[2], "orphaned", json!({})),
            ];
            assert_eq!(told.last["result"], list(expected), "{refused}");
            let asked = seen.messages();
            let third = asked.iter().any(|text| text.contains(&"33".repeat(16)));
            assert!(!third, "without a host nobody else is asked about");
            let (exit, out, err) = said(ask(&front, &["request", "list"], &["--status"]));
            assert_eq!((exit, out.lines().count()), (1, 3), "{out}");
            assert!(err.starts_with(&format!("deve request list: {code}\n")));
        }
    });
}

/// The journal outlives its store, so its entries are listed where that is gone.
#[test]
fn the_requests_of_a_store_that_is_gone_are_listed() {
    let f = Fixture::initialized();
    common::deve();
    let entry = create_left(&f, 0x31, "a", None);
    let untouched = Untouched::new(&f);
    let gone = f.base.path().join("gone");
    fs::rename(&f.store, &gone).unwrap();
    let rows = || list([in_list(&entry, "orphaned", json!({}))]);
    for file in [false, true] {
        if file {
            fs::write(&f.store, "no store").unwrap();
        }
        for all in [&[][..], &["--all"]] {
            assert_eq!(result(ask(&f, &["request", "list"], all)), rows());
        }
        let code = if file { "StoreIo" } else { "StoreMissing" };
        let told = tell(&f, &["request", "list"], &["--status"]);
        assert_eq!((told.exit, told.code()), (1, code));
        assert_eq!(told.last["result"], rows());
        // Only the store could say what became of it.
        let told = tell(&f, &["request", "resend"], &[&entry]);
        assert_eq!((told.exit, told.code()), (3, code));
        assert_eq!(told.last["result"], table([is(&entry, "kept")]));
        let told = tell(&f, &["request", "abandon"], &[&entry]);
        assert_eq!((told.exit, told.code()), (1, "NotAbandonable"));
        let told = tell(&f, &["repo", "status"], &[]);
        assert_eq!((told.exit, told.code()), (1, code));
        assert_eq!(told.last["notices"], json!({"orphaned": 1}));
    }
    untouched.check();
}

/// A record stays when its entry goes, so a foreign file beside it is found without a
/// journal, which the reading does not make.
#[test]
fn a_foreign_file_is_listed_without_a_journal() {
    let f = Fixture::initialized();
    common::deve();
    for directory in [root(&f), root(&f).join("rejected")] {
        private(&directory);
    }
    fs::write(root(&f).join("rejected/notes"), "mine").unwrap();
    let listed = result(ask(&f, &["request", "list"], &[]));
    let expected = json!({"entries": [], "unknown_files": ["rejected/notes"]});
    assert_eq!(listed, expected);
    assert!(!root(&f).join("journal").exists());
}

/// Whoever replaces the store would take the journal with it (S2 §1.8).
#[test]
fn a_state_root_inside_the_store_is_refused() {
    let f = Fixture::initialized();
    common::deve();
    let untouched = Untouched::new(&f);
    private(&f.store.join("state"));
    symlink(&f.store, f.base.path().join("link")).unwrap();
    let before = everything(&f.store);
    for place in [
        f.store.join("state"),
        f.store.join("state/new"),
        f.base.path().join("link/state"),
        f.store.clone(),
    ] {
        for (words, args) in [
            (&["doc", "create"][..], &["--path", "/a"][..]),
            (&["request", "list"], &[]),
            (&["repo", "status"], &[]),
        ] {
            let mut command = in_places(&f, &place, words, args);
            command
                .arg("--store")
                .arg(&f.store)
                .arg("--repo")
                .arg(f.pin());
            let told = told(command);
            assert_eq!((told.exit, told.code()), (1, "StateInsecure"), "{place:?}");
            let message = told.last["error"]["message"].as_str().unwrap();
            assert!(message.contains("inside the store"), "{message}");
        }
    }
    assert_eq!(everything(&f.store), before);
    untouched.check();
}

/// Nor can the store be one of the directories that outlive it. It would take the entries, or
/// the records, with it.
#[test]
fn a_store_in_the_place_of_the_journal_is_refused() {
    let f = Fixture::initialized();
    common::deve();
    let untouched = Untouched::new(&f);
    let place = f.base.path().join("place");
    private(&place);
    for directory in ["journal", "rejected"] {
        let store = place.join(directory);
        fs::rename(&f.store, &store).unwrap();
        let before = everything(&place);
        for (words, args) in [
            (&["doc", "create"][..], &["--path", "/a"][..]),
            (&["request", "list"], &[]),
            (&["repo", "status"], &[]),
        ] {
            let mut command = in_places(&f, &place, words, args);
            command
                .arg("--store")
                .arg(&store)
                .arg("--repo")
                .arg(f.pin());
            let told = told(command);
            assert_eq!((told.exit, told.code()), (1, "StateInsecure"), "{told:?}");
        }
        assert_eq!(everything(&place), before);
        fs::rename(&store, &f.store).unwrap();
    }
    untouched.check();
}

/// A path of the file system is one line for people, whatever is in it.
#[test]
fn the_path_of_a_record_is_one_line() {
    with_cli(async {
        let f = Fixture::initialized();
        let _host = f.start();
        let place = f.base.path().canonicalize().unwrap().join("st\n\tate");
        let create = || {
            let mut create = in_places(&f, &place, &["doc", "create"], &["--path", "/a"]);
            create
                .arg("--store")
                .arg(&f.store)
                .arg("--repo")
                .arg(f.pin());
            create
        };
        assert_eq!(said(create()).0, 0);
        let (exit, out, _) = said(create());
        assert_eq!(exit, 1);
        let mut lines = out.lines();
        let record = lines.find(|line| line.starts_with("  record /")).unwrap();
        assert!(record.contains("/st\\n\\tate/rejected/"), "{out}");
        let told = told(create());
        let record = told.own()["record"].as_str().unwrap();
        assert!(fs::exists(record).unwrap(), "for programs it is the path");
    });
}
