//! P7 part 4: a command whose output, files, time or host fails at a bad moment. What it
//! leaves, and what it says of that.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    cli::{Untouched, ask, everything, in_places, result, root, said},
    private,
    relay::{Fate, answered, behind, method},
    writes::{
        base, commits, create_left, created, entries, files, heard, in_list, inside, inside_to, is,
        leave, list, listing, names, request, request_of, sent, table, tell, told, with_cli,
    },
};
use deve_app::{
    journal::{Target, TargetKind},
    steps::break_syncs,
};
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
    let mut create = ask(f, &["doc", "create"], &["--path", path]);
    create.arg("--json");
    create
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
            assert!(why.contains("StateIo") || why.contains("journal"), "{why}");
            assert!(entries(&f).is_empty());
        }
        let told = tell(&f, &["doc", "create"], &["--path", "/c"]);
        assert_eq!(told.last["notices"], json!({"orphaned": 0}));
    });
}

/// The request has its name, and the fsync after that fails: it may be sent some day, so
/// the answer says which one it is.
#[test]
fn a_request_that_may_be_there_is_named() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let _host = f.start();
        let journal = root(&front).join("journal");
        let breaks = move |step: &str| {
            if step == "Link" {
                break_syncs(&journal);
            }
        };
        let (exit, out) = inside(&create(&front, "/a"), breaks).join().unwrap();
        let told = heard(exit, &out);
        assert_eq!((told.exit, told.code()), (3, "StateIo"), "{told:?}");
        let left = entries(&front);
        assert_eq!(left.len(), 1);
        let request = names(&told.last["request"]);
        assert_eq!(request, request_of(&front, &left[0]));
        assert!(sent(&seen).is_empty());
        let told = tell(&front, &["doc", "create"], &["--path", "/a"]);
        assert_eq!(told.code(), "RecoveredPending");
        assert_eq!(told.earlier()["receipt"]["state"], "committed");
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
    // What the first message about the request gets, what every later one gets, how often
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
    let cases: [(Says, Says, usize, &'static str); 7] = [
        (damaged, damaged, 2, "StoreCorrupt"),
        (damaged, answers, 2, "StoreCorrupt"),
        (answers, damaged, 2, "StoreCorrupt"),
        // The damage is known, so another loss is not one more reason to try.
        (answers, lost, 2, "StoreCorrupt"),
        (damaged, lost, 2, "StoreCorrupt"),
        (damaged, well, 2, ""),
        (failed, failed, 4, "RequestUnanswered"),
    ];
    with_cli(async move {
        for (n, (first, then, hosts, code)) in cases.into_iter().enumerate() {
            let mut f = Fixture::initialized();
            let begun = Mutex::new(false);
            let (front, seen) = behind(&mut f, move |text| {
                if !["doc.create", "request.status"].contains(&&method(text)[..]) {
                    return Fate::Pass;
                }
                match std::mem::replace(&mut *begun.lock().unwrap(), true) {
                    false => first(text),
                    true => then(text),
                }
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

/// A host may take less than the CLI makes. Such a request is not made there, and one of an
/// earlier host is not tried again and again.
#[test]
fn a_request_over_the_limit_of_this_host() {
    // Less than the CLI's own bound, and than one message.
    const LIMIT: u32 = 1 << 20;
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let _host = f.start_with(|config, _| config.limits.wire.request_bytes = LIMIT);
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
        let last = out.lines().last().unwrap();
        assert!(last.starts_with("  record /"), "{out}");
        assert!(last.contains("/st\\n\\tate/rejected/"), "{out}");
        let told = told(create());
        let record = told.own()["record"].as_str().unwrap();
        assert!(fs::exists(record).unwrap(), "for programs it is the path");
    });
}
