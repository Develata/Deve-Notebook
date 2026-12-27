//! P7 part 5: what a rejected `doc edit` leaves of its input, with the product binary, and
//! with the library's CLI where one is killed or a file fails.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    cli::{ask, root, said},
    host::Host,
    killed::killed,
    reads::{Peer, make, node, splice},
    relay::{Fate, answered, behind, method},
    streams::read_text,
    writes::{
        Told, action, base, commits, created, entries, files, heard, inside, leave, listing,
        request, status_of, tell, text, with_cli, with_cli_within,
    },
};
use deve_app::{
    drafts::Holds,
    journal::{Journal, Target, TargetKind, step::End},
    session::{Link, Place},
    steps,
};
use deve_ledger::store::codec::RequestKey;
use deve_local::state::StateRoot;
use deve_model::{
    BranchId, Frontier, NodeId, NodeKind, OpId,
    json::Encode,
    request::{Command, CommandBase, EditInput, Splice},
    wire::{At, Empty, Error, ReceiptState, StatusOutcome},
};
use serde_json::{Value, json};
use std::{
    fs::{self, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

#[test]
fn cli_child() {
    common::killed::child();
}

fn id(value: impl Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What the document of a [`Case`] has at the base of its edit.
const OLD: &str = "one 🙂two\r\nthree";
/// The same after another's edit, which took the first word away.
const NEW: &str = "1 🙂two\r\nthree";

/// The edit, and what each of its splices covers.
const EDIT: [(u32, u32, &str, &str); 4] = [
    (0, 3, "ONE", "one"),
    (4, 2, "", "🙂t"),
    (8, 0, "\n\"q\" \u{202e}\u{7}é", ""),
    (10, 5, "3", "three"),
];

/// A document whose edit is refused, for either reason and with either input.
struct Case {
    f: Fixture,
    doc: NodeId,
    /// The version that its edit is based on.
    old: OpId,
    /// The host has no room for an op, however small. Otherwise others changed the same text.
    narrow: bool,
}

impl Case {
    async fn new(narrow: bool) -> Self {
        let f = Fixture::initialized();
        let (doc, old) = {
            let host = f.start();
            let mut peer = host.client().await.0;
            let doc = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
            let old = splice(&f, &mut peer, 301, node(doc), doc, (0, 0), OLD).await;
            if !narrow {
                splice(&f, &mut peer, 302, node(doc), old, (0, 3), "1").await;
            }
            (node(doc), old)
        };
        Self {
            f,
            doc,
            old,
            narrow,
        }
    }

    /// Only the refusal for a body that cannot fit needs a test limit.
    fn start(&self) -> Host<'_> {
        if !self.narrow {
            return self.f.start();
        }
        self.f.start_with(|_, env| {
            env.tune_engine = Some(Box::new(|engine| engine.test_set_chunk_bound(1)));
        })
    }

    /// The document's text while none of its edits was taken.
    fn text(&self) -> &'static str {
        if self.narrow { OLD } else { NEW }
    }

    fn code(&self) -> &'static str {
        match self.narrow {
            true => "BaseNotRepresentable",
            false => "BaseConflict:RunBroken",
        }
    }

    /// How many ops the store has. Nobody serves it.
    fn ops(&self) -> usize {
        self.f.open().test_read().unwrap().ops().unwrap().len()
    }

    /// The arguments of `doc edit` with the splices of [`EDIT`].
    fn args(&self) -> Vec<String> {
        let base = format!("heads:{}", id(self.old));
        let edit = EDIT.map(|(pos, len, text, _)| (pos, len, text));
        let file = splices(&self.f, "input", &edit);
        ["--path", "/doc", "--base", &base, "--splices", &file]
            .map(str::to_owned)
            .into()
    }

    fn command<'a>(&self, input: EditInput<'a>) -> Command<'a> {
        Command::DocEdit {
            doc: self.doc,
            base: CommandBase {
                base: [self.old].into(),
                ..base(9)
            },
            merge: false,
            input,
        }
    }

    /// Leave an edit of the document that was never sent.
    fn left(&self, number: u8, input: EditInput<'_>) -> String {
        left(&self.f, self.doc, number, self.command(input))
    }

    /// The one draft that `settled` names, which is of its receipt and its request, and
    /// private. `was_there`: an earlier run made it.
    async fn draft(
        &self,
        peer: &mut Peer,
        settled: &Value,
        extension: &str,
        was_there: bool,
    ) -> PathBuf {
        let request = &settled["request"];
        let StatusOutcome::Receipt(receipt) = status_of(&self.f, peer, request).await else {
            panic!("a rejection is a receipt")
        };
        assert!(matches!(receipt.state, ReceiptState::Rejected(_)));
        let name = format!(
            "{}-{}-{}.{extension}",
            request["creating_key"].as_str().unwrap(),
            request["request_id"].as_str().unwrap(),
            hex(&receipt.fingerprint),
        );
        let path = root(&self.f).join("drafts").join(name);
        assert_eq!(settled["draft"], path.to_str().unwrap());
        assert!(settled.get("draft_without_old").is_none(), "{settled}");
        let said = was_there.then_some(&Value::Bool(true));
        assert_eq!(settled.get("draft_was_there"), said, "{settled}");
        assert!(
            settled.get("arguments").is_none(),
            "the draft has them: {settled}"
        );
        assert_eq!(path.metadata().unwrap().mode() & 0o7777, 0o600);
        path
    }

    /// The whole draft of [`EDIT`].
    fn recovery(&self, settled: &Value) -> Value {
        let splices = EDIT
            .map(|(pos, len, text, old)| json!({"pos": pos, "len": len, "text": text, "old": old}));
        json!({
            "format": "deve-draft",
            "version": 1,
            "repo": id(self.f.repo),
            "branch": "0".repeat(32),
            "doc": id(self.doc),
            "base": [id(self.old)],
            "units": "unicode scalar",
            "code": self.code(),
            "request_id": settled["request"]["request_id"],
            "splices": splices,
        })
    }
}

fn left(f: &Fixture, doc: NodeId, number: u8, command: Command<'_>) -> String {
    let target = Target {
        kind: TargetKind::Document,
        id: doc.0.to_vec(),
    };
    let action = action(f, "doc.edit", Some(target), Some("/doc"));
    leave(f, &action, number, None, request(f, command))
}

fn splices(f: &Fixture, name: &str, splices: &[(u32, u32, &str)]) -> String {
    let splices: Vec<Value> = splices
        .iter()
        .map(|(pos, len, text)| json!({"pos": pos, "len": len, "text": text}))
        .collect();
    let file = f.base.path().join(name);
    fs::write(&file, serde_json::to_string(&splices).unwrap()).unwrap();
    file.to_str().unwrap().to_owned()
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn refs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

/// For positional edits, together with `cli_refused_draft_no_write`.
#[test]
fn cli_draft_recovery() {
    with_cli(async {
        for narrow in [false, true] {
            let case = Case::new(narrow).await;
            let (f, ops) = (&case.f, case.ops());
            let host = case.start();
            let mut peer = host.client().await.0;
            let args = case.args();
            let args = refs(&args);

            let told = tell(f, &["doc", "edit"], &args);
            assert_eq!((told.exit, told.code()), (1, case.code()), "{told:?}");
            let settled = told.own();
            let draft = case.draft(&mut peer, settled, "json", false).await;
            assert_eq!(read(&draft), case.recovery(settled));
            assert_eq!(files(f, "drafts").len(), 1);
            assert!(entries(f).is_empty());
            // One splice on each line, for whoever reads it with their own eyes.
            let lines = fs::read_to_string(&draft).unwrap().lines().count();
            assert_eq!(lines, EDIT.len() + 2);

            // The same for people. It is another request, and so has a draft of its own.
            let (exit, out, err) = said(ask(f, &["doc", "edit"], &args));
            assert_eq!(exit, 1, "{err}");
            let named = out.lines().find_map(|line| line.strip_prefix("  draft "));
            let named = Path::new(named.unwrap_or_else(|| panic!("{out}")));
            assert_ne!(named, draft);
            let (mut again, first) = (read(named), read(&draft));
            again["request_id"] = first["request_id"].clone();
            assert_eq!(again, first);
            assert_eq!(files(f, "drafts").len(), 2);

            // Nothing of it is in the store, whoever looks.
            assert_eq!(text(&mut peer, case.doc).await, case.text());
            drop(peer);
            drop(host);
            assert_eq!(case.ops(), ops);
        }
    });
}

/// Recover a whole text left by an earlier command without its input file.
#[test]
fn cli_refused_draft_no_write() {
    const TEXT: &str = "ONE two 🙂\r\n\0\u{202e}\n\n";
    with_cli(async {
        for narrow in [false, true] {
            let case = Case::new(narrow).await;
            let (f, ops) = (&case.f, case.ops());
            let entry = case.left(0x41, EditInput::Whole(TEXT));
            let host = case.start();
            let mut peer = host.client().await.0;
            let (told, ends) = match narrow {
                false => {
                    let args = case.args();
                    let told = tell(f, &["doc", "edit"], &refs(&args));
                    (told, (1, "RecoveredPending"))
                }
                true => {
                    // The entry stays with its input, so nothing is made of it yet.
                    let sent = tell(f, &["request", "resend"], &[&entry]);
                    assert_eq!((sent.exit, sent.code()), (1, case.code()), "{sent:?}");
                    for member in ["draft", "record", "arguments"] {
                        assert!(sent.earlier().get(member).is_none(), "{sent:?}");
                    }
                    assert!(files(f, "drafts").is_empty());
                    (tell(f, &["request", "abandon"], &[&entry]), (0, ""))
                }
            };
            assert_eq!((told.exit, told.code()), ends, "{told:?}");
            let settled = told.earlier();
            assert!(settled["receipt"].to_string().contains(case.code()));
            let draft = case.draft(&mut peer, settled, "txt", false).await;
            assert_eq!(fs::read(&draft).unwrap(), TEXT.as_bytes());
            assert_eq!(files(f, "drafts").len(), 1);
            assert!(entries(f).is_empty());

            assert_eq!(text(&mut peer, case.doc).await, case.text());
            drop(peer);
            drop(host);
            assert_eq!(case.ops(), ops);
        }
    });
}

/// Exercise file changes and sync errors between submission and refusal
/// directly on the entry. The product CLI case follows.
#[test]
fn the_users_own_file_is_the_draft_while_it_holds_the_text() {
    const TEXT: &str = "ONE two";
    with_cli(async {
        let case = Case::new(false).await;
        let f = &case.f;
        let _host = case.start();
        let mine = f.base.path().canonicalize().unwrap().join("mine");
        fs::create_dir(&mine).unwrap();
        let own = mine.join("own");
        let root = StateRoot::open(&root(f)).unwrap();
        let mut journal = Journal::open(&root).unwrap();
        let place = Place {
            exe: common::deve().to_owned(),
            store: f.store.clone(),
            instance: f.instance(),
            repo: f.repo,
            device_dir: f.device.clone(),
            runtime_dir: Some(f.run.clone()),
            uid: f.store.metadata().unwrap().uid(),
            descriptor: None,
        };
        let mut link = Link::new(place, None);
        for (n, now, file, broken) in [
            (0x71, TEXT, Some(&*own), None),
            (0x72, "ONE two\n", Some(&*own), None),
            (0x73, TEXT, None, None),
            (0x74, TEXT, Some(&*own), Some(&own)),
            (0x75, TEXT, Some(&*own), Some(&mine)),
        ] {
            fs::write(&own, now).unwrap();
            let broken = broken.cloned();
            steps::observe(move |step| {
                if let ("own-file-read", Some(broken)) = (step, &broken) {
                    steps::break_syncs(broken);
                }
            });
            let key = RequestKey {
                creating_key: f.key(),
                request_id: [n; 16],
            };
            let bytes = request(f, case.command(EditInput::Whole(TEXT)));
            let action = action(f, "doc.edit", None, Some("/doc"));
            let mut work = journal.publish(&action, key, None, bytes).unwrap();
            let mut given = None;
            let worked = link.work(&mut work, file, |_, _, beside| {
                let draft = beside.draft.as_ref();
                given = draft.map(|draft| (draft.path.clone(), draft.holds));
                true
            });
            let worked = worked.await.unwrap();
            assert!(matches!(worked.end, End::Dequeued(_)), "{worked:?}");
            let (path, holds) = given.expect("a draft");
            assert_eq!(holds, Holds::Input, "it has no splices");
            assert_eq!(fs::read(&path).unwrap(), TEXT.as_bytes());
            // No copy is made of what the user has, and will still have after a power loss.
            assert_eq!(path == own, n == 0x71, "{n:x}");
            assert_eq!(files(f, "drafts").len(), usize::from(n - 0x71));
        }
    });
}

/// A real invocation can reuse a durable named input. A stdin reader has
/// to leave a private copy even if a file called "-" happens to exist.
#[test]
fn cli_whole_file_or_pipe_survives_refusal_and_retry() {
    use common::{Running, WAIT};
    use std::{io::Write, process::Stdio, time::Instant};

    const TEXT: &str = "ONE 🙂two\r\nthree";
    const RETRY: &str = "ONE 🙂two\r\nthree\n又改了一行\n";
    with_cli(async {
        for (narrow, pipe) in [(false, false), (false, true), (true, false), (true, true)] {
            let case = Case::new(narrow).await;
            let (f, ops) = (&case.f, case.ops());
            let mut dir = f.base.path().canonicalize().unwrap();
            dir.push("user files");
            fs::create_dir(&dir).unwrap();
            let path = dir.join(if pipe { "-" } else { "my draft.txt" });
            fs::write(&path, TEXT).unwrap();
            let host = case.start();
            let mut peer = host.client().await.0;
            let version = format!("heads:{}", id(case.old));
            let file = if pipe { "-" } else { path.to_str().unwrap() };
            let mut cmd = ask(
                f,
                &["doc", "edit"],
                &[
                    "--path", "/doc", "--base", &version, "--file", file, "--json",
                ],
            );
            cmd.current_dir(&dir);
            if pipe {
                cmd.stdin(Stdio::piped());
            }
            let mut child = Running::spawn(cmd);
            if pipe {
                child
                    .child()
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(TEXT.as_bytes())
                    .unwrap();
            }
            let output = child.output(Instant::now() + WAIT);
            assert!(output.stderr.is_empty(), "{output:?}");
            let told = heard(
                output.status.code().unwrap(),
                std::str::from_utf8(&output.stdout).unwrap(),
            );
            assert_eq!((told.exit, told.code()), (1, case.code()), "{told:?}");
            let settled = told.own();
            let draft = if pipe {
                case.draft(&mut peer, settled, "txt", false).await
            } else {
                assert_eq!(settled["draft"], path.to_str().unwrap());
                path.clone()
            };
            assert_eq!(files(f, "drafts").len(), usize::from(pipe));
            assert_eq!(fs::read(&draft).unwrap(), TEXT.as_bytes());
            assert!(entries(f).is_empty());
            assert_eq!(text(&mut peer, case.doc).await, case.text());
            drop((peer, host));
            assert_eq!(case.ops(), ops);

            fs::write(&draft, RETRY).unwrap();
            let host = f.start();
            commits(
                f,
                &["doc", "edit"],
                &[
                    "--path",
                    "/doc",
                    "--base",
                    "tip",
                    "--file",
                    draft.to_str().unwrap(),
                ],
            );
            assert!(entries(f).is_empty());
            drop(host);
            let host = f.start();
            let mut peer = host.client().await.0;
            assert_eq!(text(&mut peer, case.doc).await, RETRY);
            assert_eq!(fs::read(&draft).unwrap(), RETRY.as_bytes());
            if pipe {
                assert_eq!(fs::read(path).unwrap(), TEXT.as_bytes());
            }
        }
    });
}

/// From the draft to the edit that was meant, on the new base.
#[test]
fn cli_draft_retry() {
    with_cli(async {
        let case = Case::new(false).await;
        let f = &case.f;
        let host = case.start();
        let args = case.args();
        let told = tell(f, &["doc", "edit"], &refs(&args));
        let draft = PathBuf::from(told.own()["draft"].as_str().unwrap());

        // Its positions are of the old base, so nobody sends it back by mistake.
        let as_input = ["--path", "/doc", "--base", "tip"];
        let as_input = [&as_input[..], &["--splices", draft.to_str().unwrap()]].concat();
        let refused = tell(f, &["doc", "edit"], &as_input);
        assert_eq!((refused.exit, refused.code()), (1, "InputUnreadable"));
        assert!(entries(f).is_empty());

        // The user finds each place by what it had, here from the end on, as every text that
        // the draft names is there once. The first one is what the other edit changed.
        let recovered = read(&draft);
        let mut there = NEW;
        let mut retry = Vec::new();
        for splice in recovered["splices"].as_array().unwrap().iter().rev() {
            let old = splice["old"].as_str().unwrap();
            let (old, at) = match splice["pos"].as_u64().unwrap() {
                0 => ("1", 0),
                8 => ("", there.find("\r\n").unwrap() + "\r".len()),
                _ => (old, there.find(old).expect("it is still there")),
            };
            let pos = there[..at].chars().count() as u32;
            retry.push((
                pos,
                old.chars().count() as u32,
                splice["text"].as_str().unwrap(),
            ));
            there = &there[..at];
        }
        retry.reverse();
        let file = splices(f, "retry", &retry);
        let args = ["--path", "/doc", "--base", "tip", "--splices", &file];
        commits(f, &["doc", "edit"], &args);
        drop(host);
        let host = f.start();
        let mut peer = host.client().await.0;
        let meant = "ONE wo\r\n\"q\" \u{202e}\u{7}é\n3";
        assert_eq!(text(&mut peer, case.doc).await, meant);
        drop(peer);
        drop(host);

        // A whole draft is edited, and sent as the new text of the new base.
        let _host = case.start();
        let entry = case.left(0x51, EditInput::Whole("whole\r\n"));
        let told = tell(f, &["request", "resend"], &[&entry]);
        assert_eq!(told.exit, 1, "{told:?}");
        let told = tell(f, &["request", "abandon"], &[&entry]);
        let draft = fs::read_to_string(told.earlier()["draft"].as_str().unwrap()).unwrap();
        let mut peer = _host.client().await.0;
        let tip = tip(&mut peer, case.doc).await;
        let again = Command::DocEdit {
            doc: case.doc,
            base: CommandBase {
                base: tip,
                ..base(8)
            },
            merge: false,
            input: EditInput::Whole(&draft),
        };
        let entry = left(f, case.doc, 0x52, again);
        let told = tell(f, &["request", "resend"], &[&entry]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert_eq!(text(&mut peer, case.doc).await, "whole\r\n");
    });
}

/// The version that a document has now.
async fn tip(peer: &mut Peer, doc: NodeId) -> Frontier {
    let version = read_text(peer, doc, At::Tip).await;
    version.1.heads.expect("few heads").into_iter().collect()
}

/// A kill at any step leaves the entry or the draft, and with either the input. What the
/// user made of the draft since then stays.
#[test]
fn a_killed_cli_leaves_the_input() {
    // Each stop has a host of its own.
    with_cli_within(Duration::from_secs(300), async {
        let mut steps = Vec::new();
        for stop in 1.. {
            assert!(stop < 50, "{steps:?}");
            let case = Case::new(false).await;
            let f = &case.f;
            let host = case.start();
            let mut peer = host.client().await.0;
            let args = case.args();
            let mut line = ask(f, &["doc", "edit"], &refs(&args));
            line.arg("--json");
            let (mark, out) = (f.base.path().join("mark"), f.base.path().join("out"));
            let step = match killed(&line, stop, &mark, &out) {
                Ok(step) => step,
                Err(exit) => {
                    assert_eq!(exit, 1);
                    break;
                }
            };
            steps.push(step.clone());
            let unborn = steps.len() == 1;
            let given = fs::read_to_string(&out).unwrap().contains("{\"settled\"");
            let mut made = files(f, "drafts");
            made.retain(|name| !name.ends_with(".tmp"));
            let there = made.len() == 1;
            // It has its name before anybody is told of it, and before the entry goes.
            let linked = steps.iter().any(|step| step == "draft-linked");
            assert_eq!(there, linked, "{step}");
            let gone = step.starts_with("Unlink") || step.starts_with("SyncGone");
            assert_eq!(files(f, "journal").len(), usize::from(!gone), "{step}");
            assert!(!given || there, "{step}");
            assert!(!gone || given, "{step}");
            if there {
                fs::write(root(f).join("drafts").join(&made[0]), "edited since").unwrap();
            }
            if unborn {
                continue;
            }
            // The next command starts where that one died, whatever it is about.
            if !gone {
                let told = tell(f, &["doc", "edit"], &refs(&args));
                assert_eq!(told.code(), "RecoveredPending", "{step}: {told:?}");
                let draft = case.draft(&mut peer, told.earlier(), "json", there);
                let draft = draft.await;
                match there {
                    true => assert_eq!(fs::read(&draft).unwrap(), b"edited since", "{step}"),
                    false => assert_eq!(read(&draft), case.recovery(told.earlier()), "{step}"),
                }
            }
            assert_eq!(files(f, "drafts").len(), 1, "{step}: one, and no leftover");
            assert!(files(f, "journal").is_empty(), "{step}");
        }
        let names = steps.iter().map(|step| step.split('(').next().unwrap());
        let names: Vec<_> = names.skip_while(|step| *step != "SyncRecords").collect();
        let expected = [
            "SyncRecords",
            "temp-synced",
            "draft-linked",
            "draft-synced",
            "Give",
            "Unlink",
            "SyncGone",
        ];
        assert_eq!(names, expected);
    });
}

/// Without the text at the base there is a draft all the same, and the output says what is
/// missing in it. Time that runs out is no such answer: the entry stays for the next one.
#[test]
fn a_draft_does_without_what_nobody_can_read() {
    with_cli(async {
        for ends in ["cut", "refused", "late"] {
            let mut case = Case::new(false).await;
            let held = AtomicBool::new(false);
            let (front, seen) = behind(&mut case.f, move |text| match (method(text), ends) {
                (method, _) if method != "view.get" => Fate::Pass,
                (_, "cut") => Fate::Cut,
                (_, "refused") => answered(text, &Error::FrontierRefExpired(Empty {})),
                _ if held.swap(true, Ordering::SeqCst) => Fate::Pass,
                _ => Fate::Hold,
            });
            let _host = case.start();
            let args = case.args();
            let args = refs(&args);
            if ends == "late" {
                let timed = [&args[..], &["--deadline-ms", "8000"]].concat();
                let told = tell(&front, &["doc", "edit"], &timed);
                assert_eq!(
                    (told.exit, told.code()),
                    (3, "DeadlineExceeded"),
                    "{told:?}"
                );
                assert!(told.settled.is_empty(), "{told:?}");
                assert_eq!(
                    (entries(&front).len(), files(&front, "drafts").len()),
                    (1, 0)
                );
                let asked = seen.methods().contains(&"view.get".to_owned());
                assert!(asked, "the time ran out before the read");
                // The next one has an answer.
                let told = tell(&front, &["doc", "edit"], &args);
                assert_eq!(told.code(), "RecoveredPending", "{told:?}");
                let draft = told.earlier()["draft"].as_str().unwrap().to_owned();
                assert_eq!(read(Path::new(&draft)), case.recovery(told.earlier()));
                continue;
            }
            let told = tell(&front, &["doc", "edit"], &args);
            assert_eq!(
                (told.exit, told.code()),
                (1, case.code()),
                "{ends}: {told:?}"
            );
            let settled = told.own();
            assert_eq!(settled["draft_without_old"], true);
            let draft = read(Path::new(settled["draft"].as_str().unwrap()));
            let mut expected = case.recovery(settled);
            for splice in expected["splices"].as_array_mut().unwrap() {
                splice.as_object_mut().unwrap().remove("old");
            }
            assert_eq!(draft, expected);
            assert!(seen.methods().contains(&"view.get".to_owned()));
            let (_, out, _) = said(ask(&front, &["doc", "edit"], &args));
            let missing = "\n  the draft does not say what it was to replace: ";
            assert!(out.contains(missing), "{out}");
            assert!(entries(&front).is_empty());
        }
        // An edit that replaces nothing has nothing to read.
        let mut case = Case::new(true).await;
        let (front, seen) = behind(&mut case.f, |_| Fate::Pass);
        let _host = case.start();
        let base = format!("heads:{}", id(case.old));
        let file = splices(&front, "input", &[(3, 0, "x"), (4, 0, "y")]);
        let args = ["--path", "/doc", "--base", &base, "--splices", &file];
        let told = tell(&front, &["doc", "edit"], &args);
        assert_eq!(told.code(), case.code(), "{told:?}");
        let draft = read(Path::new(told.own()["draft"].as_str().unwrap()));
        assert_eq!(
            draft["splices"][1],
            json!({"pos": 4, "len": 0, "text": "y", "old": ""})
        );
        assert!(!seen.methods().contains(&"view.get".to_owned()));
    });
}

/// A run that could not read the base died once its draft had a name. The next one can read
/// it, but does not look into the file: it says what it knows of that.
#[test]
fn a_draft_of_an_earlier_run_is_named_as_one() {
    with_cli(async {
        for json in [true, false] {
            let mut case = Case::new(false).await;
            let refused = AtomicBool::new(false);
            let (front, _) = behind(&mut case.f, move |text| {
                match method(text) == "view.get" && !refused.swap(true, Ordering::SeqCst) {
                    true => answered(text, &Error::FrontierRefExpired(Empty {})),
                    false => Fate::Pass,
                }
            });
            let _host = case.start();
            let args = case.args();
            let edit = || ask(&front, &["doc", "edit"], &refs(&args));
            let (mark, out) = (front.base.path().join("mark"), Path::new("/dev/null"));
            let step = killed(&edit(), "draft-linked", &mark, out);
            assert_eq!(step.as_deref(), Ok("draft-linked"));
            let made = files(&front, "drafts");
            assert_eq!(made.len(), 1, "{made:?}");
            let made = root(&front).join("drafts").join(&made[0]);
            let kept = fs::read(&made).unwrap();
            assert!(read(&made)["splices"][0].get("old").is_none());
            if json {
                let told = tell(&front, &["doc", "edit"], &refs(&args));
                assert_eq!(told.code(), "RecoveredPending", "{told:?}");
                let settled = told.earlier();
                assert_eq!(settled["draft"], made.to_str().unwrap());
                assert_eq!(settled["draft_was_there"], true, "{settled}");
                assert!(settled.get("draft_without_old").is_none(), "{settled}");
            } else {
                let (_, out, _) = said(edit());
                let named = format!(
                    "\n  draft {}\n  the draft was there already, from an earlier run, and stayed as it was\n",
                    made.display()
                );
                assert!(out.contains(&named), "{out}");
            }
            assert!(fs::read(&made).unwrap() == kept);
            assert_eq!(files(&front, "drafts").len(), 1);
            assert!(entries(&front).is_empty());
        }
    });
}

/// An edit on another branch than main. Its draft names that branch, and what it was to
/// replace is only there.
#[test]
fn a_draft_is_of_the_branch_of_its_edit() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        splice(&f, &mut peer, 301, node(doc), doc, (0, 0), "one two").await;
        let work = id(BranchId([0x42; 16]));
        let edit = |base: &str, edit: &[(u32, u32, &str)]| {
            let file = splices(&f, "input", edit);
            let args = ["--path", "/doc", "--branch-id", &work, "--base", base];
            let args = [&args[..], &["--splices", &file]].concat();
            tell(&f, &["doc", "edit"], &args)
        };
        let first = edit("tip", &[(0, 3, "first")]);
        assert_eq!(first.exit, 0, "{first:?}");
        let first = first.own()["next_base"]["version"]["heads"].clone();
        assert_eq!(edit("tip", &[(0, 5, "1")]).exit, 0);
        let heads: Vec<&str> = first
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let base = format!("heads:{}", heads.join(","));
        let told = edit(&base, &[(0, 5, "1st"), (6, 3, "2")]);
        let code = "BaseConflict:RunBroken";
        assert_eq!((told.exit, told.code()), (1, code), "{told:?}");
        let settled = told.own();
        let expected = json!({
            "format": "deve-draft",
            "version": 1,
            "repo": id(f.repo),
            "branch": work,
            "doc": id(node(doc)),
            "base": first,
            "units": "unicode scalar",
            "code": code,
            "request_id": settled["request"]["request_id"],
            "splices": [
                {"pos": 0, "len": 5, "text": "1st", "old": "first"},
                {"pos": 6, "len": 3, "text": "2", "old": "two"},
            ],
        });
        let draft = Path::new(settled["draft"].as_str().unwrap());
        assert_eq!(read(draft), expected);
        assert_eq!(text(&mut peer, node(doc)).await, "one two", "of main");
    });
}

/// The text at the base comes in pages, and a wide base has no name in one message.
#[test]
fn a_draft_of_a_long_text_and_a_wide_base() {
    const HEADS: u16 = 66;
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let host = f.start();
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        let long: &'static str = (0..40_000)
            .map(|n| char::from_u32(0x4e00 + n % 5000).unwrap())
            .collect::<String>()
            .leak();
        let first = splice(&f, &mut peer, 301, node(doc), doc, (0, 0), long).await;
        let mut heads = Vec::new();
        for n in 0..HEADS {
            // Concurrent with each other, each in a gap of its own.
            let at = (100 * u32::from(n + 1), 0);
            heads.push(splice(&f, &mut peer, 400 + n, node(doc), first, at, "+").await);
        }
        let doc = node(doc);
        let wide: Frontier = heads.iter().copied().collect();
        assert_eq!(wide.len(), usize::from(HEADS));
        // Somebody else takes away what the edit replaces.
        splice(&f, &mut peer, 500, doc, heads[0], (0, 10), "gone").await;
        let splice = |pos, len| Splice {
            pos,
            len,
            text: "new",
        };
        let edit = Command::DocEdit {
            doc,
            base: CommandBase {
                base: wide.clone(),
                ..base(9)
            },
            merge: false,
            input: EditInput::Splices(vec![splice(2, 1), splice(5, 39_990), splice(39_999, 20)]),
        };
        let entry = left(&front, doc, 0x61, edit);
        let told = tell(&front, &["request", "resend"], &[&entry]);
        assert!(told.code().starts_with("BaseConflict:"), "{told:?}");
        let told = tell(&front, &["request", "abandon"], &[&entry]);
        let settled = told.earlier();
        assert!(settled.get("draft_without_old").is_none(), "{settled}");
        let draft = read(Path::new(settled["draft"].as_str().unwrap()));
        let named: Vec<String> = wide.iter().map(id).collect();
        assert_eq!(draft["base"], json!(named));
        let mut whole: Vec<char> = long.chars().collect();
        for n in (0..usize::from(HEADS)).rev() {
            whole.insert(100 * (n + 1), '+');
        }
        for splice in draft["splices"].as_array().unwrap() {
            let [pos, len] = ["pos", "len"].map(|name| splice[name].as_u64().unwrap() as usize);
            let old: String = whole[pos..pos + len].iter().collect();
            assert!(splice["old"] == old, "{pos}");
        }
        let methods = seen.methods();
        let named = ["frontier.begin", "frontier.part", "frontier.finish"];
        let reads = [&named[..], &["view.get"; 3]].concat();
        assert_eq!(methods[methods.len() - reads.len()..], reads);
    });
}

/// Another command's arguments go back to its user, as nothing else keeps them in the open.
#[test]
fn the_arguments_of_a_rejected_command_are_said_again() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let dir = created(&commits(&f, &["dir", "create"], &["--path", "/dir"]));
        let doc = created(&commits(&f, &["doc", "create"], &["--path", "/dir/a\tb"]));
        commits(&f, &["doc", "create"], &["--path", "/a\tb"]);
        let (dir, doc, root_id) = (id(dir), id(doc), id(NodeId::ROOT));
        let (other, third) = ("0b".repeat(16), "0e".repeat(16));
        commits(&f, &["branch", "put"], &["there", "--to", &other]);
        let author = "0c".repeat(32);
        let op = "0d".repeat(32);
        let unknown = format!("heads:{op}");
        let rows: [(&[&str], &[&str], Value, &str); 12] = [
            (
                &["doc", "create"],
                &["--parent-id", &dir, "--name", "a\tb"],
                json!({"parent": dir, "name": "a\tb"}),
                "\n  argument name \"a\\tb\"\n",
            ),
            (
                &["tree", "move"],
                &["--id", &doc, "--to-path", "/"],
                json!({"node": doc, "dst": root_id}),
                &format!("\n  argument dst \"{root_id}\"\n"),
            ),
            (
                &["tree", "restore"],
                &["--id", &doc, "--to-id", &dir],
                json!({"node": doc, "dst": dir}),
                &format!("\n  argument dst \"{dir}\"\n"),
            ),
            (
                &["undo"],
                &[&other, "--author", &author],
                json!({"target_author": author, "target_intent": other}),
                &format!("\n  argument target_author \"{author}\"\n"),
            ),
            (
                &["redo"],
                &[&op],
                json!({"targets": [op]}),
                &format!("\n  argument targets [\"{op}\"]\n"),
            ),
            (
                &["branch", "remove"],
                &["work", "--expected", &other],
                json!({"name": "work", "expected": other}),
                &format!("\n  argument expected \"{other}\"\n"),
            ),
            (
                &["branch", "put"],
                &["work", "--to", &third, "--expected", &other],
                json!({"name": "work", "to": third, "expected": other}),
                &format!("\n  argument to \"{third}\"\n  argument expected \"{other}\"\n"),
            ),
            (
                &["branch", "put"],
                &["there", "--to", &third],
                json!({"name": "there", "to": third}),
                &format!("\n  argument to \"{third}\"\n"),
            ),
            (
                &["dir", "create"],
                &["--parent-id", &dir, "--name", "a\tb"],
                json!({"parent": dir, "name": "a\tb"}),
                &format!("\n  argument parent \"{dir}\"\n"),
            ),
            (
                &["tree", "rename"],
                &["--id", &dir, "--name", "a\tb"],
                json!({"node": dir, "name": "a\tb"}),
                "\n  argument name \"a\\tb\"\n",
            ),
            (
                &["tree", "delete"],
                &["--id", &op],
                json!({"node": op}),
                &format!("\n  argument node \"{op}\"\n"),
            ),
            (
                &["anchor", "create"],
                &["v\t1", "--message", "m\n1", "--base", &unknown],
                json!({"name": "v\t1", "message": "m\n1"}),
                "\n  argument message \"m\\n1\"\n",
            ),
        ];
        for (words, args, mut expected, line) in rows {
            let told = tell(&f, words, args);
            assert_eq!(told.exit, 1, "{words:?}: {told:?}");
            let settled = told.own();
            assert!(settled["record"].is_string(), "{settled}");
            assert!(settled.get("draft").is_none(), "{settled}");
            let mut arguments = settled["arguments"].clone();
            if words[0] != "branch" {
                expected["branch"] = json!(id(BranchId::MAIN));
                let base = arguments.as_object_mut().unwrap().remove("base").unwrap();
                assert!(!base.as_array().unwrap().is_empty());
            }
            assert_eq!(arguments, expected, "{words:?}");
            let (exit, out, _) = said(ask(&f, words, args));
            assert_eq!(exit, 1, "{out}");
            assert!(format!("{out}\n").contains(line), "{words:?}: {out}");
        }
        // One that was done says nothing of it.
        let done = commits(&f, &["anchor", "create"], &["v1", "--message", "first"]);
        assert!(done.get("arguments").is_none(), "{done}");
        assert!(files(&f, "drafts").is_empty());
        assert_eq!(listing(&mut peer, NodeId::ROOT).await.len(), 2);
    });
}

/// A draft that cannot be made keeps the entry, and with it the input. Nothing is repaired.
#[test]
fn an_entry_stays_until_its_draft_is_durable() {
    with_cli(async {
        let case = Case::new(false).await;
        let f = &case.f;
        let _host = case.start();
        let args = case.args();
        let drafts = root(f).join("drafts");
        let stays = |told: Told, exit: i32, code: &str| {
            assert_eq!((told.exit, told.code()), (exit, code), "{told:?}");
            assert!(told.settled.is_empty(), "{told:?}");
            assert_eq!(entries(f).len(), 1);
        };
        common::private(&root(f));
        common::private(&drafts);
        fs::set_permissions(&drafts, Permissions::from_mode(0o755)).unwrap();
        let told = tell(f, &["doc", "edit"], &refs(&args));
        stays(told, 3, "StateInsecure");
        assert!(files(f, "drafts").is_empty());
        fs::set_permissions(&drafts, Permissions::from_mode(0o700)).unwrap();
        // The entry is an earlier command's now. The second of these finds a draft whose name
        // may not last, as its maker stopped at the fsync.
        for _ in 0..2 {
            let mut line = ask(f, &["doc", "edit"], &refs(&args));
            line.arg("--json");
            let directory = drafts.clone();
            let edit = inside(&line, move |step| {
                if step == "draft-linked" {
                    steps::break_syncs(&directory);
                }
            });
            let (exit, out) = edit.join().unwrap();
            stays(heard(exit, &out), 1, "StateIo");
            assert_eq!(files(f, "drafts").len(), 1);
        }
        let told = tell(f, &["doc", "edit"], &refs(&args));
        assert_eq!(told.code(), "RecoveredPending", "{told:?}");
        assert_eq!(told.earlier()["draft_was_there"], true, "{told:?}");
        let draft = told.earlier()["draft"].as_str().unwrap();
        assert_eq!(read(Path::new(draft)), case.recovery(told.earlier()));
        assert_eq!(files(f, "drafts").len(), 1);
        assert!(entries(f).is_empty());
    });
}

/// A draft is a step with an effect, so the clock is read before it, also where nothing had to
/// be asked for it.
#[test]
fn a_draft_is_not_made_out_of_time() {
    const LIMIT: Duration = Duration::from_secs(8);
    with_cli(async {
        let case = Case::new(true).await;
        let f = &case.f;
        let _host = case.start();
        let base = format!("heads:{}", id(case.old));
        let file = splices(f, "input", &[(3, 0, "x")]);
        let args = ["--path", "/doc", "--base", &base, "--splices", &file];
        let limit = LIMIT.as_millis().to_string();
        let mut line = ask(f, &["doc", "edit"], &args);
        line.args(["--json", "--deadline-ms", &limit]);
        let reached = Arc::new(AtomicBool::new(false));
        let mark = reached.clone();
        let edit = inside(&line, move |step| {
            if step.starts_with("SyncRecords") {
                mark.store(true, Ordering::SeqCst);
                thread::sleep(LIMIT);
            }
        });
        let (exit, out) = edit.join().unwrap();
        let told = heard(exit, &out);
        let reached = reached.load(Ordering::SeqCst);
        assert!(reached, "the time ran out before the record: {told:?}");
        assert_eq!(
            (told.exit, told.code()),
            (3, "DeadlineExceeded"),
            "{told:?}"
        );
        assert!(told.settled.is_empty(), "{told:?}");
        assert_eq!((entries(f).len(), files(f, "drafts").len()), (1, 0));
        let told = tell(f, &["doc", "edit"], &args);
        assert_eq!(told.code(), "RecoveredPending", "{told:?}");
        assert_eq!(files(f, "drafts").len(), 1);
    });
}

/// Drafts have to survive the store, so they are not in it.
#[test]
fn drafts_are_outside_the_store() {
    with_cli(async {
        let case = Case::new(false).await;
        let f = &case.f;
        let _host = case.start();
        commits(f, &["dir", "create"], &["--path", "/dir"]);
        let inside = f.store.join("drafts");
        common::private(&inside);
        std::os::unix::fs::symlink(&inside, root(f).join("drafts")).unwrap();
        let args = case.args();
        let told = tell(f, &["doc", "edit"], &refs(&args));
        assert_eq!((told.exit, told.code()), (1, "StateInsecure"), "{told:?}");
        assert!(entries(f).is_empty());
        assert!(files(f, "rejected").is_empty());
    });
}

/// D137: an edit of more than 10,000 ops is refused whole. The CLI says what to do, and
/// keeps the input as after every rejection.
#[test]
fn an_edit_of_too_many_changes_is_refused_and_kept() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        let old = splice(&f, &mut peer, 301, node(doc), doc, (0, 0), "old").await;
        let file = splices(&f, "input", &[(0, 0, "x"); 10_001]);
        let base = format!("heads:{}", id(old));
        let args = ["--path", "/doc", "--base", &base, "--splices", &file];

        let told = tell(&f, &["doc", "edit"], &args);
        assert_eq!((told.exit, told.code()), (1, "TooManyChanges"), "{told:?}");
        // A program has the code. The message is the last line's text, as general.
        assert_eq!(
            told.last["error"]["message"],
            "the host rejected the request"
        );
        let draft = read(Path::new(told.own()["draft"].as_str().unwrap()));
        assert_eq!(draft["code"], "TooManyChanges");
        assert_eq!(draft["splices"].as_array().unwrap().len(), 10_001);
        assert!(entries(&f).is_empty());

        // Once, with the receipt. The last line stays general.
        let (exit, out, err) = said(ask(&f, &["doc", "edit"], &args));
        assert_eq!(exit, 1, "{err}");
        assert_eq!(advised(&out), 1, "{out}");
        assert!(!err.contains("in parts"), "{err}");
        assert_eq!(text(&mut peer, node(doc)).await, "old");
        let (_, help, _) = said(ask(&f, &["doc", "edit"], &["--help"]));
        assert!(help.contains("at most 10,000 operations"), "{help}");
    });
}

/// What people are told beside a receipt that says `TooManyChanges` (D137).
const SPLIT: &str = "  the edit takes more than 10,000 operations: send the change in parts";

/// How often `out` says it. Two such lines in a row count as two.
fn advised(out: &str) -> usize {
    out.lines().filter(|line| *line == SPLIT).count()
}

/// D137: a refusal that only a later run is told of says what to do, as a first one does.
#[test]
fn a_recovered_refusal_of_too_many_changes_says_what_to_do() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        let old = splice(&f, &mut peer, 301, node(doc), doc, (0, 0), "old").await;

        // The host has recorded the refusal, and the CLI dies before it gives it.
        let file = splices(&f, "input", &[(0, 0, "x"); 10_001]);
        let base = format!("heads:{}", id(old));
        let args = ["--path", "/doc", "--base", &base, "--splices", &file];
        let (mark, out) = (f.base.path().join("mark"), Path::new("/dev/null"));
        let step = killed(&ask(&f, &["doc", "edit"], &args), "Send", &mark, out);
        assert_eq!(step.as_deref(), Ok("Send"));
        assert_eq!(entries(&f).len(), 1);
        let (exit, out, err) = said(ask(&f, &["request", "list"], &["--status"]));
        assert_eq!(exit, 0, "{err}");
        assert!(out.contains("rejected TooManyChanges"), "{out}");
        assert_eq!(advised(&out), 1, "{out}");
        assert!(!err.contains("in parts"), "{err}");
        assert_eq!(entries(&f).len(), 1);
        let (exit, out, err) = said(ask(&f, &["doc", "edit"], &args));
        assert_eq!(exit, 1, "{err}");
        assert!(err.contains("RecoveredPending"), "{err}");
        assert_eq!(advised(&out), 1, "{out}");
        assert!(!err.contains("in parts"), "{err}");
        assert!(entries(&f).is_empty());
    });
}

/// `resend --all` ends with the words of the first refusal, so each one says its own.
#[test]
fn a_resend_says_what_to_do_about_a_later_refusal_too() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        let old = splice(&f, &mut peer, 301, node(doc), doc, (0, 0), "old").await;
        let many = vec![(0, "x"); 10_001];
        for (number, splices) in [(0x41, vec![(100, "x")]), (0x42, many)] {
            let splices = splices
                .into_iter()
                .map(|(pos, text)| Splice { pos, len: 0, text });
            let edit = Command::DocEdit {
                doc: node(doc),
                base: CommandBase {
                    base: [old].into(),
                    ..common::writes::base(9)
                },
                merge: false,
                input: EditInput::Splices(splices.collect()),
            };
            left(&f, node(doc), number, edit);
        }
        let (exit, out, err) = said(ask(&f, &["request", "resend"], &["--all"]));
        assert_eq!(exit, 1, "{err}");
        assert!(err.contains("OutOfRange"), "{err}");
        assert!(out.contains("rejected as TooManyChanges"), "{out}");
        assert_eq!(advised(&out), 1, "{out}");
        assert!(!err.contains("in parts"), "{err}");
    });
}
