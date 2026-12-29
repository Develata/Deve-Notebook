//! P7 part 6: `init` and the commands of the root file, as a person and a script use them.
//! Every root key here is a public one of the tests, or made for the test and lost with it.
#![cfg(all(unix, feature = "owner"))]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, WAIT,
    cli::{at_terminal, everything, root, said},
    killed::killed_with,
    owner::{
        LONG, PASS, Paper, asks, configuration, converse, forged_record, frozen, frozen_entry,
        grant_rows, holding, inherits, initialize, owner, payload, root_path, script, scripted,
        seal_root, tells, with_card, with_passphrase,
    },
    until,
    writes::{Lossy, Told, end_host, files, told, with_cli_within},
};
use deve_app::{
    device::{DeviceKey, KeyStore},
    identity_ipc::HostPlace,
    identity_store::{Entry, IdentityStore, Opener},
    root_file,
    root_payload::RootPayload,
    steps::break_syncs,
};
use deve_ledger::store::codec::RequestKey;
use deve_model::{OpId, Payload, RepoId, json::Encode};
use serde_json::{Value, json};
use std::{
    fs,
    io::IsTerminal,
    os::{fd::IntoRawFd, unix::fs::symlink},
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

/// The screen is cleared with this.
const CLEAR: &str = "\u{1b}[H\u{1b}[2J\u{1b}[3J";

#[test]
fn cli_child() {
    common::killed::child();
}

/// Run the script behind "usable" (`2.md`, "Goal and exit") in `here`, with the program of
/// this build. The tools of `fake`, each a name and a script, stand before the system's own.
fn usable(here: &Path, fake: &[(&str, &str)]) -> (bool, String) {
    let tools = tempfile::tempdir().unwrap();
    for (name, script) in fake {
        let tool = tools.path().join(name);
        fs::write(&tool, format!("#!/bin/sh\n{script}\n")).unwrap();
        common::mode(&tool, 0o700);
    }
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/usable.sh");
    let path = std::env::var("PATH").unwrap();
    let ended = Command::new("bash")
        .arg(fs::canonicalize(script).unwrap())
        .current_dir(here)
        .env("PATH", format!("{}:{path}", tools.path().display()))
        .env("DEVE", env!("CARGO_BIN_EXE_deve"))
        .output()
        .unwrap();
    let said = String::from_utf8(ended.stderr).unwrap();
    (ended.status.success(), said)
}

#[test]
fn cli_usable_notebook() {
    let here = tempfile::tempdir().unwrap();
    let (good, said) = usable(here.path(), &[]);
    assert!(good, "{said}");
    let last = "usable: created, edited, reopened and read\n";
    assert!(said.ends_with(last), "{said}");
}

/// The script removes what it made and nothing else, whatever `mktemp` does: bash 3.2 takes
/// an empty name for the current directory. The `rm` of this test only notes that it was
/// asked, so a fault of the script does no harm here.
#[test]
fn the_usable_script_removes_only_what_it_made() {
    let base = tempfile::tempdir().unwrap();
    let (here, asked) = (base.path().join("here"), base.path().join("asked"));
    fs::create_dir(&here).unwrap();
    fs::write(here.join("kept"), "here").unwrap();
    let rm = format!("echo \"$@\" >> '{}'", asked.display());
    let names = format!("echo '{}'", here.display());
    let fails = format!("{names}; exit 1");
    // It is there, and its name begins as that of one that the script made.
    let another = tempfile::Builder::new()
        .prefix("deve-usable.")
        .suffix("-other")
        .tempdir_in("/tmp")
        .unwrap();
    let others = format!("echo '{}'", another.path().display());
    for mktemp in [
        "exit 1",
        "exit 0",
        &names,
        &fails,
        "echo /tmp/deve-usable.aaaaaa/..",
        "echo /tmp/deve-usable.",
        &others,
    ] {
        let (good, said) = usable(&here, &[("mktemp", mktemp), ("rm", &rm)]);
        assert!(!good, "{mktemp}: {said}");
        assert!(
            said.starts_with("FAIL: no temporary directory"),
            "{mktemp}: {said}"
        );
        assert!(
            !asked.exists(),
            "{mktemp}: {:?}",
            fs::read_to_string(&asked)
        );
        assert_eq!(fs::read_to_string(here.join("kept")).unwrap(), "here");
    }

    // Now it has a name that the script could have made. Nothing in it is asked to go but
    // what the script puts there, and here that is gone at the end.
    for mine in ["run", "d"] {
        let theirs = tempfile::Builder::new()
            .prefix("deve-usable.")
            .tempdir_in("/tmp")
            .unwrap();
        fs::create_dir(theirs.path().join(mine)).unwrap();
        fs::write(theirs.path().join(mine).join("kept"), "theirs").unwrap();
        let gives = format!("echo '{}'", theirs.path().display());
        let (good, said) = usable(&here, &[("mktemp", &gives)]);
        assert!(!good, "{said}");
        let kept = fs::read_to_string(theirs.path().join(mine).join("kept"));
        assert_eq!(kept.unwrap(), "theirs");
        assert_eq!(fs::read_dir(theirs.path()).unwrap().count(), 1, "{said}");
    }
}

/// A list of processes that cannot be read is not a list without a host. Only the third one
/// fails here: the first after the host was told to end.
#[test]
fn the_usable_script_fails_without_a_list_of_the_hosts() {
    let here = tempfile::tempdir().unwrap();
    let count = here.path().join("count");
    let ps = format!(
        "echo >> '{0}'; [ $(wc -l < '{0}') -eq 3 ] && exit 1; exec /bin/ps \"$@\"",
        count.display()
    );
    let (good, said) = usable(here.path(), &[("ps", &ps)]);
    assert!(!good, "{said}");
    assert!(
        said.ends_with("FAIL: the hosts cannot be listed\n"),
        "{said}"
    );
}

fn id(value: impl Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
}

fn grants_of(f: &Fixture) -> Vec<OpId> {
    let store = f.open();
    let ops = store.test_read().unwrap().ops().unwrap();
    store.close().unwrap();
    ops.into_iter().map(|(op, _)| op).collect()
}

/// The request that the first record of `f` holds.
fn request(f: &Fixture) -> Value {
    let entry = frozen_entry(&fs::read(configuration(f).join("init.request")).unwrap());
    let frame = entry.frames.iter().next().unwrap();
    let op = deve_ledger::decode_frame(frame).unwrap().0.op;
    json!({
        "creating_key": id(entry.creating_key),
        "request_id": id(entry.request_id),
        "digest": id(entry.digest),
        "intent": id(op.intent),
    })
}

/// The one receipt of an `init` that committed, and its result.
fn committed(told: &Told, recovered: bool) -> &Value {
    assert_eq!((told.exit, told.settled.len()), (0, 1), "{told:?}");
    let settled = &told.settled[0];
    assert_eq!(settled["method"], "init", "{told:?}");
    assert_eq!(settled["recovered"], recovered, "{told:?}");
    assert_eq!(settled["receipt"]["state"], "committed", "{told:?}");
    // A request is a command's own if that one made it.
    let own = (!recovered).then_some(&settled["request"]);
    assert_eq!(told.last.get("request"), own, "{told:?}");
    &told.last["result"]
}

/// `cli_init`: a person makes a root, copies the card, checks it, and writes.
#[test]
fn a_person_creates_a_repository_at_a_terminal() {
    with_cli_within(LONG, async {
        let mut f = Fixture::empty();
        f.device = f.base.path().join("new-device");
        let mut card = 0;
        let mut paper = None;
        let mut typed = Vec::new();
        let mut secrets = vec![PASS, PASS, "mistyped", "first-try"];
        let user = move |shown: &str| {
            let secret = [asks::NEW, asks::AGAIN, "New passphrase: "];
            if secret.iter().any(|question| shown.ends_with(question)) {
                return Some(format!("{}\n", secrets.pop().unwrap()));
            }
            if shown.ends_with(asks::WRITTEN) {
                card += 1;
                let copied = Paper::copied(shown);
                assert_eq!(shown.contains("CardRepoMismatch"), card == 2, "{shown}");
                assert!(shown.contains("Anyone who has this card owns the repository."));
                let mut misread = copied.clone();
                let other = if misread.nonce.starts_with('0') {
                    "1"
                } else {
                    "0"
                };
                misread.nonce.replace_range(..1, other);
                assert_eq!(*paper.get_or_insert(copied.clone()), copied);
                typed = (if card == 1 { misread } else { copied }).typed().into();
                return Some("yes\n".into());
            }
            if shown.ends_with(asks::CHECK) {
                return Some("yes\n".into());
            }
            let at = typed.iter().position(|(asked, _)| shown.ends_with(asked))?;
            // The words as they come from the paper: in lines, and with a capital.
            let answer = typed.remove(at).1;
            let words: Vec<_> = answer.split(' ').collect();
            Some(match words.len() {
                24 => words
                    .chunks(7)
                    .map(|line| line.join("  ").replacen('a', "A", 1) + "\n")
                    .collect(),
                _ => format!(" {answer}\n"),
            })
        };
        let ((exit, out, err), shown) = converse(owner(&f, &["init"], &[]), user);
        assert_eq!((exit, &err[..]), (0, ""), "{out}{shown}");
        for secret in [PASS, "mistyped", "first-try"] {
            assert!(!shown.contains(secret), "echo is off");
        }
        let paper = Paper::copied(&shown);
        // The words are gone from the screen before the last questions.
        assert!(!shown.rsplit(CLEAR).next().unwrap().contains(" 24 "));
        assert!(!out.contains(&paper.words) && !out.contains("recovery card"));

        let said = |what: &str| {
            let line = out.lines().find_map(|line| line.strip_prefix(what));
            line.unwrap_or_else(|| panic!("{what}: {out}")).to_owned()
        };
        let repo = said("repository ");
        assert_eq!(paper.repo.replace(' ', ""), repo);
        let digits = |n: usize| u8::from_str_radix(&repo[2 * n..2 * n + 2], 16).unwrap();
        f.repo = RepoId(std::array::from_fn(digits));
        let key = KeyStore::public_key(&DeviceKey::open(&f.device).unwrap());
        assert_eq!(said("device ").replace(' ', ""), id(key));
        assert!(said("device ").split(' ').all(|group| group.len() == 4));
        assert_ne!(said("person "), said("external editor "));

        // The configuration knows the repository, and a write is the person's.
        let mut create = common::cli::in_places(&f, &root(&f), &["doc", "create"], &[]);
        create.arg("--store").arg(&f.store).args(["--path", "/a"]);
        assert_eq!(told(create).exit, 0);
        end_host(&f).await;
        let host = f.start();
        let (mut client, hello) = host.client().await;
        assert_eq!(hello.author.map(id), Some(said("person ")));
        assert_eq!(grant_rows(&mut client).await.map_ids(), [said("grant ")]);
        drop(client);
        drop(host);
        assert_eq!(files(&f, "journal"), Vec::<String>::new());

        // The paper alone gives the root back, under another passphrase.
        let drill = |paper: &Paper| {
            let command = owner(&f, &["root", "drill"], &["--json"]);
            let ((exit, out, _), shown) = converse(command, script(paper.typed()));
            assert!(!shown.rsplit(CLEAR).next().unwrap().contains(&paper.words));
            (exit, serde_json::from_str::<Value>(&out).unwrap())
        };
        let (exit, line) = drill(&paper);
        let verified = json!({"repo": repo, "verified": true});
        assert_eq!((exit, &line["result"]), (0, &verified));
        let (exit, line) = drill(&Paper::of(&payload()));
        assert_eq!(
            (exit, &line["error"]["code"]),
            (1, &json!("RootPinMismatch"))
        );

        let mut restore = owner(&f, &["root", "restore"], &["--repo", &repo, "--card"]);
        restore.arg("--json");
        let restored = f.base.path().join("restored.age");
        let mut args: Vec<_> = restore.get_args().map(ToOwned::to_owned).collect();
        let at = args.iter().position(|arg| arg == "--root").unwrap() + 1;
        args[at] = restored.clone().into();
        let mut restore = common::cli::bare(&f, &[]);
        restore.args(args);
        let new = [
            (asks::NEW, "another".to_owned()),
            (asks::AGAIN, "another".to_owned()),
        ];
        let answers = paper.typed().into_iter().chain(new);
        let ((exit, out, err), _) = converse(restore, script(answers));
        assert_eq!((exit, &err[..]), (0, ""), "{out}");
        let open = |path: &Path, passphrase: &str| {
            root_file::open(path, passphrase.to_owned().into(), Default::default())
        };
        let old = open(&root_path(&f), PASS).unwrap();
        assert!(*open(&restored, "another").unwrap() == *old);
        assert!(open(&restored, PASS).is_err());
    });
}

trait Ids {
    fn map_ids(self) -> Vec<String>;
}

impl Ids for Vec<OpId> {
    fn map_ids(self) -> Vec<String> {
        self.into_iter().map(id).collect()
    }
}

#[test]
fn a_script_creates_a_repository_without_a_terminal() {
    with_cli_within(LONG, async {
        let f = Fixture::empty();
        seal_root(&f);
        let labels = ["--person-label", "Ada", "--device-label", "desk"];
        let (command, card) = scripted(&f, &labels);
        let first = tells(command);
        let result = committed(&first, false).clone();
        // The host runs on, and has no end of this pipe.
        let card = card.recv_timeout(WAIT).expect("the end of the card");
        assert_eq!(Paper::copied(&card), Paper::of(&payload()));
        assert_eq!(first.settled[0]["request"], request(&f));
        let members: Vec<_> = result.as_object().unwrap().keys().cloned().collect();
        let all = ["device", "external_editor", "grant", "person", "repo"];
        assert_eq!(members, all);
        assert_eq!(result["repo"], id(f.repo));

        // Once more is the same, and nobody is asked to look after a card again.
        let (command, card) = scripted(&f, &[]);
        assert_eq!(*committed(&tells(command), true), result);
        assert_eq!(card.recv_timeout(WAIT).unwrap(), "");

        let rows = common::cli::listed(common::cli::ask(&f, &["identity", "grants"], &[]));
        let rows: Vec<_> = rows
            .iter()
            .flat_map(|page| page["rows"].as_array().unwrap())
            .collect();
        assert_eq!(rows.len(), 1);
        let grant = &rows[0]["payload"]["grant"];
        let mut authors = grant["authors"].as_array().unwrap().clone();
        authors.sort_by_key(|author| author["kind"].to_string());
        assert_eq!(
            authors,
            [
                json!({"actor": result["external_editor"], "kind": "external_editor", "label": "desk"}),
                json!({"actor": result["person"], "kind": "person", "label": "Ada"}),
            ]
        );
        assert_eq!(files(&f, "journal"), Vec::<String>::new());
        end_host(&f).await;
        assert_eq!(grants_of(&f).map_ids(), [result["grant"].as_str().unwrap()]);
    });
}

/// `cli_local_refusals`: with nobody to ask, nothing is made.
#[test]
fn nobody_to_ask_changes_nothing() {
    with_cli_within(LONG, async {
        let f = Fixture::empty();
        let before = everything(f.base.path());
        let repo = f.pin();
        let from = f.base.path().join("backup.age");
        let from = from.to_str().unwrap();
        let cases: [(&[&str], &[&str], bool, bool); 10] = [
            (&["init"], &[], false, false),
            (&["init"], &[], true, false),
            (&["init"], &[], false, true),
            (&["init"], &["--adopt", &repo], false, false),
            (&["init"], &["--recover-rejected"], false, false),
            (&["root", "card"], &[], true, false),
            (&["root", "card"], &[], false, true),
            (&["root", "drill"], &[], false, false),
            (
                &["root", "restore"],
                &["--repo", &repo, "--card"],
                true,
                false,
            ),
            (
                &["root", "restore"],
                &["--repo", &repo, "--from", from],
                true,
                false,
            ),
        ];
        for (words, args, passphrase, card) in cases {
            let mut command = owner(&f, words, args);
            at_terminal(&mut command, None);
            if passphrase {
                with_passphrase(&mut command);
            }
            let card = card.then(|| with_card(&mut command));
            let told = tells(command);
            assert_eq!(
                (told.exit, told.code()),
                (1, "TerminalRequired"),
                "{words:?} {args:?}"
            );
            drop(card);
        }
        // A number that nobody opened is a mistake of the line.
        for option in ["--passphrase-fd", "--card-fd"] {
            let told = tells(owner(&f, &["init"], &[option, "98"]));
            assert_eq!((told.exit, told.code()), (2, "Usage"), "{option}");
        }
        assert_eq!(everything(f.base.path()), before);
    });
}

/// `cli_card_refused`.
#[test]
fn a_refused_card_sends_nothing_and_is_shown_again() {
    with_cli_within(LONG, async {
        let f = Fixture::empty();
        seal_root(&f);
        let with = |answers: Vec<(&'static str, String)>| {
            converse(owner(&f, &["init"], &["--json"]), script(answers))
        };
        let open = (asks::OLD, PASS.to_owned());
        for answer in ["no", "", "y", "yes please"] {
            let answers = vec![open.clone(), (asks::WRITTEN, answer.to_owned())];
            let ((exit, out, _), shown) = with(answers);
            assert_eq!(exit, 1, "{out}");
            assert!(out.contains("CardRefused"), "{out}");
            assert_eq!(Paper::copied(&shown), Paper::of(&payload()));
            assert!(shown.ends_with(CLEAR), "{shown:?}");
        }
        frozen(&f);
        end_host(&f).await;
        assert_eq!(grants_of(&f), []);
        let request = request(&f);
        // Asked once more, the drill is passed over.
        let answers = [(asks::WRITTEN, "yes"), (asks::CHECK, "")];
        let answers = answers.map(|(question, answer)| (question, answer.to_owned()));
        let ((exit, out, _), shown) = with([open].into_iter().chain(answers).collect());
        assert_eq!(exit, 0, "{out}");
        assert_eq!(Paper::copied(&shown), Paper::of(&payload()));
        let settled: Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
        assert_eq!(settled["settled"]["request"], request);
        assert_eq!(settled["settled"]["recovered"], true);
        end_host(&f).await;
        assert_eq!(grants_of(&f).len(), 1);
    });
}

/// While the card is on the screen, the host settles this very request, as after an `init`
/// that was killed once it had sent it. Or somebody else initializes the store.
#[test]
fn a_request_that_settles_while_the_card_is_shown() {
    with_cli_within(LONG, async {
        for own in [true, false] {
            let f = Fixture::empty();
            seal_root(&f);
            let mut place = Some(HostPlace {
                exe: common::deve().to_owned(),
                device_dir: f.device.clone(),
                runtime_dir: Some(f.run.clone()),
                until: None,
            });
            let (store, repo) = (f.store.clone(), f.repo);
            let record = configuration(&f).join("init.request");
            let mut answers = script([
                (asks::OLD, PASS.to_owned()),
                (asks::WRITTEN, "yes".to_owned()),
                (asks::CHECK, "no".to_owned()),
            ]);
            let user = move |shown: &str| {
                if shown.ends_with(asks::WRITTEN) {
                    let entry = frozen_entry(&fs::read(&record).unwrap());
                    let mut frames: Vec<_> = entry.frames.iter().map(<[u8]>::to_vec).collect();
                    let mut request_id = entry.request_id;
                    if !own {
                        request_id[0] ^= 1;
                        frames = vec![another_first_grant(&frames[0])];
                    }
                    let key = RequestKey {
                        creating_key: entry.creating_key,
                        request_id,
                    };
                    let entry = Entry::new(repo, key, frames).unwrap();
                    let mut host = place.take().unwrap().open(&store, repo).unwrap();
                    host.settle(&entry, &|| None).unwrap();
                    host.close().unwrap();
                }
                answers(shown)
            };
            let ((exit, out, _), _) = converse(owner(&f, &["init"], &["--json"]), user);
            let told = common::writes::heard(exit, &out);
            end_host(&f).await;
            let grants = grants_of(&f).map_ids();
            assert_eq!(grants.len(), 1);
            if own {
                assert_eq!(committed(&told, false)["grant"], grants[0]);
            } else {
                assert_eq!((exit, told.code()), (1, "InitLedgerNotEmpty"), "{told:?}");
                assert!(told.settled.is_empty());
            }
        }
    });
}

/// `cli_init_two_configurations`: another configuration initialized the store first, so the
/// frozen request of this one never counts.
#[test]
fn a_frozen_request_of_a_store_that_another_configuration_began() {
    with_cli_within(LONG, async {
        let f = round();
        frozen(&f);
        let (record, aside) = (
            configuration(&f).join("init.request"),
            f.base.path().join("a"),
        );
        let request = fs::read(&record).unwrap();
        fs::rename(root(&f), &aside).unwrap();
        committed(&initialize(&f, &[]), false);
        fs::rename(root(&f), f.base.path().join("b")).unwrap();
        fs::rename(&aside, root(&f)).unwrap();

        let (command, card) = scripted(&f, &[]);
        let told = tells(command);
        assert_eq!(
            (told.exit, told.code()),
            (1, "InitLedgerNotEmpty"),
            "{told:?}"
        );
        assert!(told.settled.is_empty());
        assert_ne!(
            card.recv_timeout(WAIT).unwrap(),
            "",
            "it was asked once more"
        );
        assert_eq!(fs::read(&record).unwrap(), request);
        end_host(&f).await;
        assert_eq!(grants_of(&f).len(), 1);
    });
}

/// A first grant for the same device, with an intent of its own.
fn another_first_grant(frame: &[u8]) -> Vec<u8> {
    let mut op = deve_ledger::decode_frame(frame).unwrap().0.op;
    op.intent.0[0] ^= 1;
    common::host::grant::signed(&op)
}

/// `cli_init_adopt`, up to the grant that lets the new device write.
#[test]
fn a_restored_machine_adopts_its_repository() {
    with_cli_within(LONG, async {
        let mut f = Fixture::empty();
        seal_root(&f);
        let first = initialize(&f, &[]);
        let first = committed(&first, false).clone();
        end_host(&f).await;
        let old_state = f.base.path().join("old-state");
        let ops = grants_of(&f);

        // Another machine: its ledger and its root file are restored, and nothing else.
        fs::rename(root(&f), &old_state).unwrap();
        f.device = f.base.path().join("new-device");
        let adopt = |json: bool| {
            let mut command = owner(&f, &["init"], &["--adopt", &f.pin()]);
            with_passphrase(&mut command);
            if json {
                command.arg("--json");
            }
            said(command)
        };
        let adopted = || {
            let (exit, out, err) = adopt(true);
            assert_eq!((exit, &err[..]), (0, ""), "{out}");
            serde_json::from_str::<Value>(&out).unwrap()["result"].take()
        };
        let result = adopted();
        let key = KeyStore::public_key(&DeviceKey::open(&f.device).unwrap());
        assert_eq!(
            result,
            json!({"repo": f.pin(), "device": id(key), "old_record": "absent"})
        );
        let (_, people, _) = adopt(false);
        let line = people.lines().find_map(|line| line.strip_prefix("device "));
        assert_eq!(line.unwrap().replace(' ', ""), id(key), "{people}");

        // With the old configuration, its record is told about.
        fs::remove_dir_all(root(&f)).unwrap();
        fs::rename(&old_state, root(&f)).unwrap();
        let old = json!({"person": first["person"], "grant": first["grant"], "admitted": true});
        assert_eq!(adopted()["old_record"], old);
        let told = initialize(&f, &[]);
        assert_eq!(
            (told.exit, told.code()),
            (1, "InitDeviceChanged"),
            "{told:?}"
        );
        for member in ["person", "grant", "admitted"] {
            assert!(
                told.last.to_string().contains(&old[member].to_string()),
                "{told:?}"
            );
        }
        let record = configuration(&f).join("init.request");
        let forged = forged_record(&f.store, f.repo, |op| match &mut op.payload {
            Payload::Grant(grant) => grant.main = false,
            _ => unreachable!(),
        });
        fs::write(&record, forged).unwrap();
        assert_eq!(adopted()["old_record"], "unreadable");

        // The original device cannot take the store until this one releases it.
        let restored = std::mem::replace(&mut f.device, f.base.path().join("device"));
        let mut rival = owner(&f, &["init"], &["--adopt", &f.pin()]);
        with_passphrase(&mut rival);
        let refused = tells(rival);
        assert_eq!(refused.code(), "StoreLocked", "{refused:?}");
        let original = std::mem::replace(&mut f.device, restored);
        end_host(&f).await;
        f.device = original;
        let mut command = owner(&f, &["init"], &["--adopt", &f.pin()]);
        with_passphrase(&mut command);
        assert_eq!(tells(command).last["result"]["author"], first["person"]);
        end_host(&f).await;
        assert_eq!(grants_of(&f), ops, "nothing was signed");
    });
}

/// O2: a repository that was adopted exists. If its ledger is lost, `init` makes no second one
/// under its ID, also when the disk failed under the adoption.
#[test]
fn an_adopted_repository_is_never_begun_again() {
    with_cli_within(LONG, async {
        for step in [None, Some("root-published"), Some("adoption-published")] {
            let f = round();
            f.create(Default::default());
            let mut adopt = owner(&f, &["init"], &["--adopt", &f.pin()]);
            let config = configuration(&f);
            let marker = config.join("repo.adopted");
            match step {
                None => {
                    with_passphrase(&mut adopt);
                    assert_eq!(tells(adopt).exit, 0);
                    end_host(&f).await;
                    assert_eq!(fs::read(&marker).unwrap(), f.repo.0);
                }
                Some(step) => {
                    let passphrase = holding(PASS).into_raw_fd().to_string();
                    adopt.args(["--json", "--passphrase-fd", &passphrase]);
                    let at = config.clone();
                    let made = common::writes::inside(&adopt, move |now| {
                        if now == step {
                            break_syncs(&at);
                        }
                    });
                    let (exit, out) = made.join().unwrap();
                    assert_eq!(exit, 1, "{step}: {out}");
                    assert!(!config.join("repo.pin").exists(), "{step}");
                    let kept = step == "adoption-published";
                    assert_eq!(marker.exists(), kept, "{step}");
                    if !kept {
                        // No marker and no pin: nothing here knows of that repository.
                        continue;
                    }
                }
            }
            for gone in ["ledger.redb", ""] {
                let lost = f.store.join(gone);
                match gone {
                    "" => fs::remove_dir_all(&lost).unwrap(),
                    _ => fs::remove_file(&lost).unwrap(),
                }
                let told = initialize(&f, &[]);
                assert_eq!((told.exit, told.code()), (1, "LedgerLost"), "{told:?}");
                assert!(!lost.exists() && !config.join("init.request").exists());
            }
            end_host(&f).await;
        }
    });
}

/// D107: the directory of the root file can be new, and the root is nowhere else. If it
/// cannot be made durable where it lies, no root is made or restored, and the text names it.
#[test]
fn the_only_root_is_not_put_where_a_power_loss_takes_it() {
    with_cli_within(LONG, async {
        let f = round();
        let from = root_path(&f);
        let repo = f.pin();
        let (passphrase, old) = (|| holding(PASS).into_raw_fd().to_string(), "--from");
        for restore in [false, true] {
            let keys = f.base.path().join(format!("keys-{restore}"));
            common::private(&keys);
            let file = keys.join("root.age");
            let card = fs::File::create(f.base.path().join("card")).unwrap();
            let card = card.into_raw_fd().to_string();
            let new = passphrase();
            let words: &[&str] = if restore {
                &["root", "restore"]
            } else {
                &["init"]
            };
            let mut line = common::cli::in_places(&f, &root(&f), words, &["--json"]);
            line.arg("--store").arg(&f.store).arg("--root").arg(&file);
            line.args(["--passphrase-fd", &new]);
            if restore {
                line.args(["--repo", &repo, "--from-passphrase-fd", &passphrase()]);
                line.arg(old).arg(&from);
            } else {
                line.args(["--card-fd", &card]);
            }
            let above = f.base.path().to_owned();
            let made = common::writes::inside(&line, move |step| {
                if step == "directory-above" {
                    break_syncs(&above);
                }
            });
            let (exit, out) = made.join().unwrap();
            let told = common::writes::heard(exit, &out);
            assert_eq!((told.exit, told.code()), (1, "KeyFileIo"), "{told:?}");
            let message = told.last["error"]["message"].as_str().unwrap();
            assert!(message.contains(keys.to_str().unwrap()), "{message}");
            assert!(!file.exists());
        }
        assert!(!configuration(&f).join("repo.pin").exists());
    });
}

/// A new place for one round of a test.
fn round() -> Fixture {
    let f = Fixture::empty();
    seal_root(&f);
    f
}

/// `init` in a process that ends at one of its steps. Gives the step, or its exit code.
fn killed_init(f: &Fixture, stop: usize) -> Result<String, u8> {
    let mut line = owner(f, &["init"], &["--json"]);
    line.args(["--passphrase-fd", "100", "--card-fd", "101"]);
    let (mark, out) = (f.base.path().join("mark"), f.base.path().join("out"));
    let card = fs::File::create(f.base.path().join("card")).unwrap();
    killed_with(&line, stop, &mark, &out, |child| {
        inherits(child, 100, holding(PASS));
        inherits(child, 101, card);
    })
}

/// `cli_init_resume`: a kill after any step leaves what the next run finishes, with the same
/// request and one grant.
#[test]
fn a_killed_init_is_finished_by_the_next() {
    with_cli_within(LONG, async {
        let mut steps = Vec::new();
        for stop in 1.. {
            assert!(stop < 40, "{steps:?}");
            let f = round();
            let step = match killed_init(&f, stop) {
                Ok(step) => step,
                Err(exit) => {
                    assert_eq!(exit, 0);
                    end_host(&f).await;
                    break;
                }
            };
            let record = configuration(&f).join("init.request");
            let there = fs::read(&record).ok();
            let request = there.is_some().then(|| request(&f));
            let sent = step == "settled";
            assert!(!sent || there.is_some(), "{step}");
            if f.socket().exists() {
                end_host(&f).await;
            }
            if f.store.join("ledger.redb").exists() {
                assert_eq!(grants_of(&f).len(), usize::from(sent), "{step}");
            }

            let told = initialize(&f, &[]);
            let result = committed(&told, there.is_some());
            if let Some(request) = request {
                assert_eq!(told.settled[0]["request"], request, "{step}");
                assert_eq!(fs::read(&record).unwrap(), there.unwrap(), "{step}");
            }
            assert_eq!(files(&f, "journal"), Vec::<String>::new(), "{step}");
            end_host(&f).await;
            assert_eq!(
                grants_of(&f).map_ids(),
                [result["grant"].as_str().unwrap()],
                "{step}"
            );
            // The root file that was made first is the one that counts.
            let pin = fs::read(configuration(&f).join("repo.pin")).unwrap();
            assert_eq!(pin, f.repo.0);
            steps.push(step);
        }
        let expected = [
            "config-directory",
            "init-lock",
            "device-published",
            "directory-above",
            "root-published",
            "pin-published",
            "store-directory",
            "store-open",
            "record-published",
            "card-returned",
            "record-synced",
            "settled",
        ];
        assert_eq!(steps, expected);
    });
}

/// The disk fails from one step on: no later one is taken, and nothing is sent on a record
/// that a power loss could take away.
#[test]
fn a_disk_that_fails_under_init() {
    with_cli_within(LONG, async {
        for step in [
            "init-lock",
            "device-published",
            "root-published",
            "pin-published",
            "store-open",
            "card-returned",
        ] {
            let f = round();
            let config = configuration(&f);
            let passphrase = holding(PASS).into_raw_fd().to_string();
            let card = fs::File::create(f.base.path().join("card")).unwrap();
            let card = card.into_raw_fd().to_string();
            let line = owner(
                &f,
                &["init"],
                &["--json", "--passphrase-fd", &passphrase, "--card-fd", &card],
            );
            let made = common::writes::inside(&line, move |at| {
                if at == step {
                    break_syncs(&config);
                }
            });
            let (exit, out) = made.join().unwrap();
            assert_eq!(exit, 1, "{step}: {out}");
            assert!(!out.contains("settled"), "{step}: {out}");
            if f.socket().exists() {
                end_host(&f).await;
                assert_eq!(grants_of(&f), [], "{step}");
            }
            let there = configuration(&f).join("init.request").exists();
            assert_eq!(there, step == "card-returned", "{step}");
            let told = initialize(&f, &[]);
            committed(&told, there);
            end_host(&f).await;
            assert_eq!(grants_of(&f).len(), 1, "{step}");
        }
    });
}

/// Two at once: one makes the request, and the other finds it.
#[test]
fn two_inits_at_once_make_one_grant() {
    with_cli_within(LONG, async {
        let f = round();
        let start = || {
            let (mut command, card) = scripted(&f, &["--json"]);
            command.stdout(std::process::Stdio::piped());
            (command.spawn().unwrap(), card)
        };
        let started = [start(), start()];
        let grants = started.map(|(child, _card)| {
            let out = child.wait_with_output().unwrap();
            let out = String::from_utf8(out.stdout).unwrap();
            let told = common::writes::heard(0, &out);
            (
                told.settled[0]["recovered"].clone(),
                told.last["result"]["grant"].clone(),
            )
        });
        assert_eq!(grants[0].1, grants[1].1);
        assert_ne!(grants[0].0, grants[1].0, "{grants:?}");
        end_host(&f).await;
        assert_eq!(grants_of(&f).len(), 1);
    });
}

/// A lock that another process holds is waited for within the time that the user gives.
#[test]
fn the_time_of_init_is_bounded() {
    with_cli_within(LONG, async {
        let f = round();
        frozen(&f);
        let lock = fs::File::open(configuration(&f).join(".init.lock")).unwrap();
        lock.lock().unwrap();
        // More time than the rest of the command takes, or it would run out without the lock.
        let time = Duration::from_secs(5);
        for extra in [&[][..], &["--recover-rejected"]] {
            let mut command = owner(&f, &["init"], extra);
            with_passphrase(&mut command);
            if extra.is_empty() {
                drop(with_card(&mut command));
            }
            command.args(["--deadline-ms", &time.as_millis().to_string()]);
            let began = Instant::now();
            let told = tells(command);
            assert_eq!(
                (told.exit, told.code()),
                (1, "DeadlineExceeded"),
                "{extra:?}"
            );
            assert!(began.elapsed() >= time);
        }
        drop(lock);
        // Another repository makes the device's key, which they share.
        let g = round();
        fs::create_dir_all(&g.device).unwrap();
        common::mode(&g.device, 0o700);
        let lock = fs::File::create(g.device.join(".device.key.lock")).unwrap();
        common::mode(&g.device.join(".device.key.lock"), 0o600);
        lock.lock().unwrap();
        for adopt in [None, Some(g.pin())] {
            let mut command = owner(&g, &["init"], &[]);
            with_passphrase(&mut command);
            match &adopt {
                None => drop(with_card(&mut command)),
                Some(repo) => drop(command.args(["--adopt", repo])),
            }
            command.args(["--deadline-ms", &time.as_millis().to_string()]);
            let told = tells(command);
            let ended = (told.exit, told.code());
            assert_eq!(ended, (1, "DeadlineExceeded"), "{adopt:?}");
        }
        drop(lock);
        // Over before anything was done, and while a person thinks.
        let g = round();
        let base = g.base.path().canonicalize().unwrap();
        let before = everything(&base);
        let (mut command, card) = scripted(&g, &[]);
        command.args(["--deadline-ms", "0"]);
        assert_eq!(tells(command).code(), "DeadlineExceeded");
        drop(card);
        let after = everything(&base);
        assert!(
            after
                .keys()
                .all(|path| before.contains_key(path) || path.starts_with(root(&g)))
        );
        assert!(!configuration(&g).exists());
        let command = owner(&g, &["init"], &["--json", "--deadline-ms", "2500"]);
        let ((exit, out, _), shown) = converse(command, |_| None);
        assert_eq!(exit, 1, "{shown}");
        assert!(out.contains("DeadlineExceeded"), "{out}");
        assert!(!configuration(&g).join("repo.pin").exists());
        end_host(&f).await;
    });
}

/// The reply is lost, or the request never arrives. Either way `init` fails, says so, and is
/// run again.
#[test]
fn an_init_whose_reply_is_lost_is_run_again() {
    with_cli_within(LONG, async {
        for before in [true, false] {
            let mut f = Fixture::empty();
            f.create(Default::default());
            let lossy = Lossy::new(&mut f, "entry.submit", before);
            seal_root(&lossy.front);
            let _host = f.start();
            let lost = initialize(&lossy.front, &[]);
            assert_eq!((lost.exit, lost.code()), (1, "HostIo"), "{lost:?}");
            assert!(lost.settled.is_empty(), "{lost:?}");
            lossy.back();
            let told = initialize(&lossy.front, &[]);
            let grant = committed(&told, true)["grant"].clone();
            let submits = lossy.seen.methods();
            let submits = submits
                .iter()
                .filter(|name| *name == "entry.submit")
                .count();
            assert_eq!(submits, 1 + usize::from(before));
            let (mut client, _) = _host.client().await;
            assert_eq!(
                grant_rows(&mut client).await.map_ids(),
                [grant.as_str().unwrap()]
            );
        }
    });
}

/// Standard output is closed: the receipt cannot be given, and the next run gives it.
#[test]
fn an_init_whose_result_nobody_gets_fails() {
    with_cli_within(LONG, async {
        for calls in 0..=4 {
            let f = round();
            let passphrase = holding(PASS).into_raw_fd().to_string();
            let card = fs::File::create(f.base.path().join("card")).unwrap();
            let card = card.into_raw_fd().to_string();
            let args = ["--json", "--passphrase-fd", &passphrase, "--card-fd", &card];
            let line = owner(&f, &["init"], &args);
            let (exit, out) = common::writes::inside_to(&line, calls, |_| {})
                .join()
                .unwrap();
            // Each line is one write and one flush. After the receipt the exit is its own.
            assert_eq!(exit, i32::from(calls < 2), "{calls}: {out}");
            committed(&initialize(&f, &[]), true);
            end_host(&f).await;
            assert_eq!(grants_of(&f).len(), 1);
        }
    });
}

/// `root card` for this root file. It opens the file and changes nothing.
fn opened(f: &Fixture, file: &Path, passphrase: &str, extra: &[&str]) -> Told {
    let mut args = extra.to_vec();
    args.extend(["--passphrase-fd", "100"]);
    let mut command = common::cli::in_places(f, &root(f), &["root", "card"], &args);
    command.arg("--store").arg(&f.store).arg("--root").arg(file);
    inherits(&mut command, 100, holding(passphrase));
    drop(with_card(&mut command));
    tells(command)
}

/// A root file that opens and holds no root, and the places of the keys.
#[test]
fn what_a_root_file_holds_has_its_code() {
    with_cli_within(LONG, async {
        let f = round();
        committed(&initialize(&f, &[]), false);
        end_host(&f).await;
        let good = payload().encode();
        let changed = |at: usize| {
            let mut bytes = good.to_vec();
            bytes[at] ^= 1;
            bytes
        };
        let file = f.base.path().join("held.age");
        for (holds, code) in [
            (good[1..].to_vec(), "RootPayloadMalformed:length"),
            (changed(0), "RootPayloadMalformed:magic"),
            (changed(24), "RootPayloadMalformed:version"),
            (changed(good.len() - 1), "RootPayloadInconsistent"),
        ] {
            let _ = fs::remove_file(&file);
            root_file::seal(&file, &holds, PASS.to_owned().into()).unwrap();
            let told = opened(&f, &file, PASS, &[]);
            assert_eq!((told.exit, told.code()), (1, code), "{told:?}");
        }
        // No root file of ours is that long, so another program made it.
        let mut recipient = age::scrypt::Recipient::new(PASS.to_owned().into());
        recipient.set_work_factor(10);
        let long = age::encrypt(&recipient, &[7; root_file::MAX_PAYLOAD_BYTES + 1]).unwrap();
        fs::write(&file, long).unwrap();
        assert_eq!(opened(&f, &file, PASS, &[]).code(), "RootPayloadTooLarge");
        // A file that its user may not read is no refused path: the system says no.
        common::mode(&file, 0);
        assert_eq!(opened(&f, &file, PASS, &[]).code(), "KeyFileIo");

        let other = "0a".repeat(32);
        let mut command = owner(&f, &["init"], &["--adopt", &other]);
        with_passphrase(&mut command);
        let told = tells(command);
        assert_eq!((told.exit, told.code()), (1, "IdentityConflict"));

        common::mode(&f.device, 0o755);
        let told = initialize(&f, &[]);
        let ended = (told.exit, told.code());
        assert_eq!(ended, (1, "DeviceKeyInsecureDirectory"), "{told:?}");
        common::mode(&f.device, 0o700);
        let key = f.device.join("device.key");
        let kept = fs::read(&key).unwrap();
        fs::write(&key, "no key").unwrap();
        assert_eq!(initialize(&f, &[]).code(), "DeviceKeyInvalid");
        fs::write(&key, kept).unwrap();
        committed(&initialize(&f, &[]), true);
        end_host(&f).await;
    });
}

/// `cli_key_file_codes`: what is wrong with a root file, a card or a place, and its code.
#[test]
fn each_failure_of_a_key_file_has_its_code() {
    with_cli_within(LONG, async {
        let f = round();
        committed(&initialize(&f, &[]), false);
        end_host(&f).await;
        let good = fs::read(root_path(&f)).unwrap();
        let dir = f.base.path().to_owned();
        let sealed = |root: &RootPayload| {
            let path = dir.join("sealed.age");
            let _ = fs::remove_file(&path);
            root_file::seal(&path, &root.encode(), PASS.to_owned().into()).unwrap();
            fs::read(path).unwrap()
        };
        let other = sealed(&RootPayload::from_seed(&[7; 32], [2; 16]));
        let damaged = {
            let mut bytes = good.clone();
            *bytes.last_mut().unwrap() ^= 1;
            bytes
        };
        let costly = {
            let start = b"age-encryption.org/v1\n-> scrypt ".len();
            let end = start + good[start..].iter().position(|b| *b == b'\n').unwrap();
            let mut bytes = good.clone();
            assert_eq!(&bytes[end - 2..end], b"17");
            bytes[end - 1] = b'9';
            bytes
        };
        let go = include_bytes!("fixtures/go-logn18.age");
        let go_pass = include_str!("fixtures/go-logn18.passphrase").trim_end();

        let place = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            fs::write(&path, bytes).unwrap();
            common::mode(&path, 0o600);
            path
        };
        let link = dir.join("link.age");
        symlink(root_path(&f), &link).unwrap();
        let pipe = dir.join("pipe.age");
        assert!(
            Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        let around = dir.join("around");
        symlink(&around, &around).unwrap();

        let card =
            |file: &Path, passphrase: &str, extra: &[&str]| opened(&f, file, passphrase, extra);
        let cases = [
            (
                place("wrong.age", &good),
                "wrong",
                "RootWrongPassphraseOrDamaged",
            ),
            (
                place("damaged.age", &damaged),
                PASS,
                "RootDamagedAfterUnwrap",
            ),
            (place("cut.age", &good[..20]), PASS, "RootMalformedHeader"),
            (
                place("long.age", &[b'x'; 8193]),
                PASS,
                "RootCiphertextTooLarge",
            ),
            (place("other.age", &other), PASS, "RootPinMismatch"),
            (place("costly.age", &costly), PASS, "RootWorkFactorAboveCap"),
            (place("go.age", go), go_pass, "RootWorkFactorAboveCap"),
            (dir.join("missing.age"), PASS, "IdentityNeedsRestore"),
            (link, PASS, "KeyPathRefused"),
            (pipe, PASS, "KeyPathRefused"),
            (dir.join(".."), PASS, "KeyPathRefused"),
            (around.join("root.age"), PASS, "UnsafePath"),
        ];
        for (file, passphrase, code) in &cases {
            let told = card(file, passphrase, &[]);
            assert_eq!((told.exit, told.code()), (1, *code), "{file:?}: {told:?}");
        }
        // Only the factor that one may ask for names its option, and that lets it through.
        let detail = |told: &Told| told.last["error"]["detail"].clone();
        let hint = json!({"log_n": 18, "cap": 17, "hint": "--allow-logn-18"});
        assert_eq!(detail(&card(&cases[6].0, go_pass, &[])), hint);
        assert_eq!(
            detail(&card(&cases[5].0, PASS, &[])),
            json!({"log_n": 19, "cap": 17})
        );
        let let_in = card(&cases[6].0, go_pass, &["--allow-logn-18"]);
        assert_eq!(let_in.code(), "RootPinMismatch", "{let_in:?}");
        // A passphrase that is no text.
        let told = {
            let mut command = owner(&f, &["root", "card"], &["--passphrase-fd", "100"]);
            let file = fs::File::open(place("bytes", b"\xff\n")).unwrap();
            inherits(&mut command, 100, file);
            drop(with_card(&mut command));
            tells(command)
        };
        assert_eq!(told.code(), "InputUnreadable");

        // Where a root file may not lie.
        for inside in [f.store.join("root.age"), root(&f).join("root.age")] {
            let mut command = common::cli::in_places(&f, &root(&f), &["init"], &[]);
            command
                .arg("--store")
                .arg(&f.store)
                .arg("--root")
                .arg(&inside);
            with_passphrase(&mut command);
            drop(with_card(&mut command));
            let told = tells(command);
            assert_eq!(
                (told.exit, told.code()),
                (1, "KeyPathRefused"),
                "{inside:?}"
            );
            assert!(!inside.exists());
        }

        // A restore: from the file to a new one, and never over another.
        let restore = |from: &Path, to: &Path, repo: &str, passphrase: &str, new: &str| {
            let mut command =
                common::cli::in_places(&f, &root(&f), &["root", "restore"], &["--repo", repo]);
            command.arg("--store").arg(&f.store).arg("--root").arg(to);
            command.arg("--from").arg(from);
            command.args(["--from-passphrase-fd", "102", "--passphrase-fd", "100"]);
            inherits(&mut command, 102, holding(passphrase));
            inherits(&mut command, 100, holding(new));
            tells(command)
        };
        for inside in [f.store.join("root.age"), root(&f).join("root.age")] {
            let told = restore(&root_path(&f), &inside, &f.pin(), PASS, "another");
            assert_eq!((told.exit, told.code()), (1, "KeyPathRefused"));
            assert!(!inside.exists());
        }
        let backups = dir.join("backups");
        common::private(&backups);
        let backup = backups.join("root (1).age");
        fs::write(&backup, &good).unwrap();
        let (to, repo) = (dir.join("restored.age"), f.pin());
        let elsewhere = "0a".repeat(32);
        for (to, repo, old, new, code) in [
            (&to, &repo, "wrong", "new", "RootWrongPassphraseOrDamaged"),
            (&to, &elsewhere, PASS, "new", "PinMismatch"),
            (&to, &repo, PASS, "", "EmptyPassphrase"),
            (
                &dir.join("other.age"),
                &repo,
                PASS,
                PASS,
                "RootFileConflict",
            ),
        ] {
            let told = restore(&backup, to, repo, old, new);
            assert_eq!((told.exit, told.code()), (1, code), "{told:?}");
        }
        assert!(!to.exists());
        let missing = restore(&backups.join("none.age"), &to, &repo, PASS, "new");
        assert_eq!(missing.code(), "RootFileMissing");
        let foreign = backups.join("foreign.age");
        fs::write(&foreign, &other).unwrap();
        let foreign = restore(&foreign, &to, &repo, PASS, "new");
        assert_eq!((foreign.exit, foreign.code()), (1, "RootPinMismatch"));
        assert!(!to.exists());
        assert_eq!(restore(&backup, &to, &repo, PASS, "new").exit, 0);
        let again = root_file::open(&to, "new".to_owned().into(), Default::default());
        assert!(*again.unwrap() == *payload().encode());

        // What is wrong with a card.
        let paper = Paper::of(&payload());
        let with = |change: &dyn Fn(&mut Paper)| {
            let mut paper = paper.clone();
            change(&mut paper);
            let command = owner(&f, &["root", "drill"], &["--json"]);
            // A line without a word ends the words.
            let answers = paper.typed().map(|(question, answer)| match question {
                asks::WORDS => (question, answer + "\n"),
                _ => (question, answer),
            });
            let ((exit, out, _), _) = converse(command, script(answers));
            common::writes::heard(exit, &out)
        };
        let word = paper.words.split(' ').next().unwrap().to_owned();
        for (change, code) in [
            (
                &(|p: &mut Paper| p.version = "2".into()) as &dyn Fn(&mut Paper),
                "CardMalformed:version",
            ),
            (
                &|p: &mut Paper| p.version = "one".into(),
                "CardMalformed:version",
            ),
            (
                &|p: &mut Paper| p.words = "abandon ability".into(),
                "CardMalformed:word_count",
            ),
            (
                &|p: &mut Paper| p.words = p.words.replacen(&word, "deve", 1),
                "CardMalformed:unknown_word",
            ),
            (
                &|p: &mut Paper| p.words = ["abandon"; 24].join(" "),
                "CardMalformed:checksum",
            ),
            (
                &|p: &mut Paper| p.nonce = "12".into(),
                "CardMalformed:nonce",
            ),
            (&|p: &mut Paper| p.repo = "x".into(), "CardMalformed:repo"),
            (
                &|p: &mut Paper| p.repo = "0a".repeat(32),
                "CardRepoMismatch",
            ),
            (
                &|p: &mut Paper| *p = Paper::of(&RootPayload::from_seed(&[7; 32], [2; 16])),
                "RootPinMismatch",
            ),
        ] {
            let told = with(change);
            assert_eq!((told.exit, told.code()), (1, code), "{told:?}");
        }
        assert_eq!(with(&|_| {}).last["result"]["verified"], true);

        // The files of the configuration.
        let config = configuration(&f);
        let descriptor = fs::read(config.join("repo.descriptor")).unwrap();
        fs::remove_file(config.join("repo.descriptor")).unwrap();
        assert_eq!(with(&|_| {}).code(), "RepoConfigCorrupt");
        fs::write(config.join("repo.descriptor"), &descriptor).unwrap();
        fs::rename(root_path(&f), dir.join("away.age")).unwrap();
        let told = initialize(&f, &[]);
        assert_eq!(told.code(), "IdentityNeedsRestore", "{told:?}");
        assert!(!root_path(&f).exists(), "no new root for an old repository");
        fs::rename(dir.join("away.age"), root_path(&f)).unwrap();

        // The device key, whose own table is this one too.
        let key = f.device.join("device.key");
        let saved = f.device.join("saved");
        fs::rename(&key, &saved).unwrap();
        symlink(&saved, &key).unwrap();
        assert_eq!(initialize(&f, &[]).code(), "DeviceKeyInsecureFile");
        fs::remove_file(&key).unwrap();
        fs::write(&key, "no key").unwrap();
        common::mode(&key, 0o600);
        assert_eq!(initialize(&f, &[]).code(), "DeviceKeyInvalid");
    });
}

/// `--card-fd` and the terminal show the same card, and `root card` changes nothing.
#[test]
fn the_card_is_shown_again() {
    with_cli_within(LONG, async {
        let f = round();
        committed(&initialize(&f, &[]), false);
        end_host(&f).await;
        let mut command = owner(&f, &["root", "card"], &[]);
        with_passphrase(&mut command);
        let card = with_card(&mut command);
        let before = everything(f.base.path());
        let told = tells(command);
        let expected = json!({"repo": f.pin(), "verified": false});
        assert_eq!(
            (told.exit, &told.last["result"]),
            (0, &expected),
            "{told:?}"
        );
        let written = card.recv_timeout(WAIT).unwrap();
        assert_eq!(Paper::copied(&written), Paper::of(&payload()));

        let answers = [
            (asks::OLD, PASS.to_owned()),
            (asks::WRITTEN, "yes".to_owned()),
            (asks::CHECK, "yes".to_owned()),
        ];
        let answers = answers.into_iter().chain(Paper::of(&payload()).typed());
        let command = owner(&f, &["root", "card"], &["--json"]);
        let ((exit, out, _), shown) = converse(command, script(answers));
        assert_eq!(exit, 0, "{out}");
        assert!(out.contains(r#""verified":true"#), "{out}");
        assert!(shown.replace("\r\n", "\n").contains(&written));
        // The unlock has its lock file, and the descriptor's own card is no file at all.
        let after = everything(f.base.path());
        let new: Vec<_> = after
            .keys()
            .filter(|path| !before.contains_key(*path))
            .collect();
        assert!(
            new.iter().all(|path| path.ends_with("unlock.lock")),
            "{new:?}"
        );
    });
}

/// The terminal shows what is typed again, however the command ends.
#[test]
fn the_echo_comes_back() {
    common::deve();
    let f = round();
    let (user, program) = common::cli::terminal();
    let echo = |of: &fs::File| {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open, and the pointer is to one termios.
        #[allow(unsafe_code)]
        unsafe {
            let mut now: libc::termios = std::mem::zeroed();
            assert_eq!(libc::tcgetattr(of.as_raw_fd(), &mut now), 0);
            now.c_lflag & libc::ECHO != 0
        }
    };
    assert!(program.is_terminal() && echo(&program));
    let mut command = owner(&f, &["init"], &["--deadline-ms", "1500"]);
    at_terminal(&mut command, Some(&program));
    // From the user's end: on macOS the program's own is closed for all once its session ends.
    let seen = user.try_clone().unwrap();
    let ran = thread::spawn(move || said(command));
    until(Instant::now() + WAIT, || !echo(&seen));
    // Its question is read, or on macOS its end would wait for it.
    let shown = common::cli::types(user, "");
    let (exit, _, err) = ran.join().unwrap();
    assert_eq!(exit, 1, "{err}");
    assert!(echo(&seen));
    drop((program, seen));
    assert!(shown.recv_timeout(WAIT).unwrap().ends_with("age: "));
}
