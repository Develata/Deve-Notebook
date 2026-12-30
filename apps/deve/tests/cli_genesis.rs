//! P7 part 7: `deve init --recover-rejected`. No host is known to reject a first request, so
//! the ledger's test kit does it here.
#![cfg(all(unix, feature = "owner"))]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    cli::{everything, root, said},
    killed::killed_with,
    mode,
    owner::{
        LONG, PASS, configuration, frozen, frozen_entry, holding, inherits, initialize, owner,
        recover_rejected, reject, seal_root, tells, with_passphrase,
    },
    private,
    writes::{Told, end_host, heard, inside, inside_to, with_cli_within},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    os::{
        fd::IntoRawFd,
        unix::{fs::PermissionsExt, process::CommandExt},
    },
    process::{Command, Stdio},
};

#[test]
fn cli_child() {
    common::killed::child();
}

/// A configuration whose first request was rejected.
async fn rejected() -> Fixture {
    let f = Fixture::empty();
    seal_root(&f);
    frozen(&f);
    end_host(&f).await;
    reject(&f, "init.request");
    f
}

/// The records of a configuration, by name.
fn records(f: &Fixture) -> BTreeMap<String, Vec<u8>> {
    let files = fs::read_dir(configuration(f)).unwrap();
    files
        .map(|file| file.unwrap())
        .filter_map(|file| {
            let name = file.file_name().into_string().unwrap();
            (name.starts_with("init.")).then(|| (name, fs::read(file.path()).unwrap()))
        })
        .collect()
}

/// How many grants the ledger has, once its host is gone.
async fn grants(f: &Fixture) -> usize {
    if f.socket().exists() {
        end_host(f).await;
    }
    common::faults::op_count(f)
}

/// The receipt that a command gives of the rejected request in `record`.
fn gives_the_rejection(told: &Told, record: &[u8]) {
    assert_eq!(told.settled.len(), 1, "{told:?}");
    let settled = &told.settled[0];
    let id: String = frozen_entry(record)
        .request_id
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(settled["request"]["request_id"], id, "{told:?}");
    assert_eq!(settled["recovered"], true, "{told:?}");
    assert!(
        settled["receipt"]["state"]["rejected"].is_object(),
        "{told:?}"
    );
}

/// `init` that finds a rejected request says so and stops.
fn stays_rejected(f: &Fixture, record: &[u8]) {
    let told = initialize(f, &[]);
    assert_eq!(told.exit, 1, "{told:?}");
    gives_the_rejection(&told, record);
    let state = &told.settled[0]["receipt"]["state"]["rejected"];
    assert_eq!(told.code(), state["code"].as_str().unwrap(), "{told:?}");
}

/// Recover, and give the number of the new record.
fn recovers(f: &Fixture, rejected: &[u8]) -> u64 {
    let told = tells(recover_rejected(f));
    assert_eq!(told.exit, 0, "{told:?}");
    gives_the_rejection(&told, rejected);
    assert_eq!(told.last["result"]["repo"], f.pin());
    told.last["result"]["record"].as_u64().unwrap()
}

/// The whole way, twice over: each rejection gets the next record, and the first commit ends
/// the chain. No record is ever changed.
#[test]
fn a_rejected_first_request_is_replaced() {
    with_cli_within(LONG, async {
        let f = Fixture::empty();
        seal_root(&f);
        // Its labels are those of the first request, in every record.
        let mut command = owner(
            &f,
            &["init"],
            &["--person-label", "Ada", "--device-label", "desk"],
        );
        with_passphrase(&mut command);
        let full = fs::File::open("/dev/null").unwrap();
        inherits(&mut command, 101, full);
        command.args(["--card-fd", "101"]);
        assert_eq!(tells(command).code(), "CardRefused");
        end_host(&f).await;

        let mut before = records(&f);
        let mut last = before["init.request"].clone();
        for n in 1..=2_u32 {
            let name = match n {
                1 => "init.request".to_owned(),
                _ => format!("init.recovery.{}", n - 1),
            };
            reject(&f, &name);
            stays_rejected(&f, &last);
            assert_eq!(records(&f), before);
            assert_eq!(recovers(&f, &last), u64::from(n));
            end_host(&f).await;

            let mut now = records(&f);
            let new = now
                .remove(&format!("init.recovery.{n}"))
                .expect("the new record");
            assert_eq!(now, before);
            // Version 2, its number, and the digest of the whole file before it.
            let prev = Sha256::digest(&last);
            let start = [&[0, 2][..], &n.to_be_bytes(), &prev].concat();
            assert_eq!(&new[..38], start);
            let (old, entry) = (frozen_entry(&last), frozen_entry(&new));
            assert_eq!(entry.creating_key, old.creating_key);
            assert_ne!(entry.request_id, old.request_id);
            let grant = |entry: &deve_model::wire::EntrySubmit| {
                let frame = entry.frames.iter().next().unwrap();
                deve_ledger::decode_frame(frame).unwrap().0.op
            };
            let (old, op) = (grant(&old), grant(&entry));
            assert_ne!(op.intent, old.intent);
            let deve_model::Payload::Grant(grant) = op.payload else {
                panic!("a grant")
            };
            let mut labels: Vec<_> = grant.authors.iter().map(|a| &a.label[..]).collect();
            labels.sort_unstable();
            assert_eq!((labels, &grant.label[..]), (vec!["Ada", "desk"], "desk"));
            before.insert(format!("init.recovery.{n}"), new.clone());
            last = new;
        }

        // The request that is there now was never sent, so there is nothing to replace.
        let told = tells(recover_rejected(&f));
        assert_eq!((told.exit, told.code()), (1, "InitNotRejected"), "{told:?}");
        let told = initialize(&f, &[]);
        assert_eq!(
            (told.exit, &told.settled[0]["recovered"]),
            (0, &json!(true))
        );
        let told = tells(recover_rejected(&f));
        assert_eq!((told.exit, told.code()), (1, "InitNotRejected"), "{told:?}");
        assert_eq!(records(&f), before);
        end_host(&f).await;
        assert_eq!(common::faults::op_count(&f), 1);
    });
}

/// `cli_genesis_recovery_refusals`.
#[test]
fn a_recovery_that_may_not_be_changes_nothing() {
    with_cli_within(LONG, async {
        let refused = |f: &Fixture, code: &str, what: &str| {
            let before = everything(&configuration(f));
            let told = tells(recover_rejected(f));
            assert_eq!((told.exit, told.code()), (1, code), "{what}: {told:?}");
            assert!(told.settled.is_empty(), "{what}: {told:?}");
            assert_eq!(everything(&configuration(f)), before, "{what}");
        };

        // Without a configuration nothing at all is made.
        let f = Fixture::empty();
        seal_root(&f);
        let before = everything(f.base.path());
        let told = tells(recover_rejected(&f));
        assert_eq!((told.exit, told.code()), (1, "InitNoRecord"), "{told:?}");
        assert_eq!(everything(f.base.path()), before);
        // Nor where only the directory of this one is missing.
        private(&root(&f));
        private(&root(&f).join("repos"));
        let before = everything(f.base.path());
        let told = tells(recover_rejected(&f));
        assert_eq!((told.exit, told.code()), (1, "InitNoRecord"), "{told:?}");
        assert_eq!(everything(f.base.path()), before);

        // One that has made no request: it was adopted.
        f.create(Default::default());
        let mut adopt = owner(&f, &["init"], &["--adopt", &f.pin()]);
        with_passphrase(&mut adopt);
        assert_eq!(tells(adopt).exit, 0);
        refused(&f, "InitNoRecord", "no record");
        end_host(&f).await;

        // One that was never sent, and one that was committed.
        let f = Fixture::empty();
        seal_root(&f);
        frozen(&f);
        refused(&f, "InitNotRejected", "never sent");
        assert_eq!(initialize(&f, &[]).exit, 0);
        refused(&f, "InitNotRejected", "committed");
        end_host(&f).await;

        // Somebody else has initialized the store meanwhile.
        let f = rejected().await;
        f.grant_in(f.open());
        refused(&f, "InitLedgerNotEmpty", "initialized");
        end_host(&f).await;

        // A chain that is not whole.
        let f = rejected().await;
        let first = records(&f)["init.request"].clone();
        assert_eq!(recovers(&f, &first), 1);
        end_host(&f).await;
        reject(&f, "init.recovery.1");
        let good = records(&f);
        let second = good["init.recovery.1"].clone();
        let sealed = |mut fields: Vec<u8>| {
            fields.truncate(fields.len() - 32);
            let checksum = Sha256::digest(&fields);
            fields.extend_from_slice(&checksum);
            fields
        };
        let changed = |at: usize| {
            let mut bytes = second.clone();
            bytes[at] ^= 1;
            sealed(bytes)
        };
        let dir = configuration(&f);
        let damages: [(&str, &str, Option<Vec<u8>>); 9] = [
            ("a gap", "init.recovery.3", Some(second.clone())),
            ("another spelling", "init.recovery.02", Some(second.clone())),
            ("no number", "init.recovery.new", Some(second.clone())),
            ("no first record", "init.request", None),
            ("a bit of the last one", "init.recovery.1", {
                let mut bytes = second.clone();
                bytes[60] ^= 1;
                Some(bytes)
            }),
            ("its number", "init.recovery.1", Some(changed(5))),
            ("what came before it", "init.recovery.1", Some(changed(6))),
            (
                "a first record behind it",
                "init.recovery.1",
                Some(first.clone()),
            ),
            (
                "a later record as the first",
                "init.request",
                Some(second.clone()),
            ),
        ];
        for (what, name, bytes) in damages {
            match bytes {
                None => fs::remove_file(dir.join(name)).unwrap(),
                Some(bytes) => fs::write(dir.join(name), bytes).unwrap(),
            }
            if dir.join(name).exists() {
                mode(&dir.join(name), 0o600);
            }
            refused(&f, "InitRecordCorrupt", what);
            assert_eq!(initialize(&f, &[]).code(), "InitRecordCorrupt", "{what}");
            match good.get(name) {
                Some(good) => fs::write(dir.join(name), good).unwrap(),
                None => fs::remove_file(dir.join(name)).unwrap(),
            }
            mode(&dir.join(good.keys().next().unwrap()), 0o600);
        }
        // A later record as the first, with none after it that could show it.
        fs::remove_file(dir.join("init.recovery.1")).unwrap();
        fs::write(dir.join("init.request"), &second).unwrap();
        refused(&f, "InitRecordCorrupt", "a later record alone");
        assert_eq!(initialize(&f, &[]).code(), "InitRecordCorrupt");
        for (name, bytes) in &good {
            fs::write(dir.join(name), bytes).unwrap();
            mode(&dir.join(name), 0o600);
        }
        assert_eq!(records(&f), good);

        // The checks that `init` makes too, with nothing made on the way.
        let (key, away) = (f.device.join("device.key"), f.device.join("away"));
        fs::rename(&key, &away).unwrap();
        refused(&f, "InitDeviceChanged", "the key is gone");
        assert!(!key.exists());
        fs::rename(&away, &key).unwrap();
        let store = f.base.path().join("moved");
        fs::rename(f.store.join("ledger.redb"), &store).unwrap();
        refused(&f, "LedgerLost", "the ledger is gone");
        fs::rename(&store, f.store.join("ledger.redb")).unwrap();
        // The descriptor is not needed, and is not written.
        fs::remove_file(dir.join("repo.descriptor")).unwrap();
        assert_eq!(recovers(&f, &second), 2);
        assert!(!dir.join("repo.descriptor").exists());
        assert_eq!(initialize(&f, &[]).exit, 0);
        assert_eq!(grants(&f).await, 1);
    });
}

/// The command in this process, whose passphrase is one of its own descriptors.
fn within(f: &Fixture) -> Command {
    let passphrase = holding(PASS).into_raw_fd().to_string();
    let args = [
        "--recover-rejected",
        "--json",
        "--passphrase-fd",
        &passphrase,
    ];
    owner(f, &["init"], &args)
}

/// The old receipt comes first. A recovery that cannot give it publishes nothing.
#[test]
fn a_recovery_whose_receipt_nobody_gets_publishes_nothing() {
    with_cli_within(LONG, async {
        for calls in 0..=4 {
            let f = rejected().await;
            let before = records(&f);
            let (exit, out) = inside_to(&within(&f), calls, |_| {}).join().unwrap();
            // Each line is one write and one flush.
            let given = calls >= 2;
            assert_eq!(exit, i32::from(!given), "{calls}: {out}");
            assert_eq!(
                records(&f).len(),
                before.len() + usize::from(given),
                "{calls}"
            );
            if !given {
                assert_eq!(records(&f), before);
                assert_eq!(recovers(&f, &before["init.request"]), 1);
            }
            assert_eq!(initialize(&f, &[]).exit, 0, "{calls}");
            assert_eq!(grants(&f).await, 1);
        }
    });
}

/// The new record cannot be written. The next command goes on from what was there.
/// `identity_tests::rejected` has an fsync that fails.
#[test]
fn a_recovery_that_cannot_write_its_record() {
    with_cli_within(LONG, async {
        let f = rejected().await;
        let (before, config) = (records(&f), configuration(&f));
        let made = inside(&within(&f), move |step| {
            if step == "receipt-given" {
                mode(&config, 0o500);
            }
        });
        let (exit, out) = made.join().unwrap();
        let lines: Vec<Value> = out
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!((exit, lines.len()), (1, 2), "{out}");
        assert_eq!(lines[1]["error"]["code"], "StateInsecure", "{out}");
        mode(&configuration(&f), 0o700);
        assert_eq!(records(&f), before);
        assert_eq!(recovers(&f, &before["init.request"]), 1);
        assert_eq!(initialize(&f, &[]).exit, 0);
        assert_eq!(grants(&f).await, 1);
    });
}

/// `cli_genesis_recovery_kill`, under the umask that would leave a file unreadable.
#[test]
fn a_killed_recovery_leaves_a_chain_to_go_on_from() {
    with_cli_within(LONG, async {
        let mut steps = Vec::new();
        for stop in 1.. {
            assert!(stop < 20, "{steps:?}");
            let f = rejected().await;
            let first = records(&f)["init.request"].clone();
            let line = owner(
                &f,
                &["init"],
                &["--recover-rejected", "--json", "--passphrase-fd", "100"],
            );
            let (mark, out) = (f.base.path().join("mark"), f.base.path().join("out"));
            let step = killed_with(&line, stop, &mark, &out, |child| {
                inherits(child, 100, holding(PASS));
            });
            let step = match step {
                Ok(step) => step,
                Err(exit) => {
                    assert_eq!(exit, 0);
                    end_host(&f).await;
                    break;
                }
            };
            let now = records(&f);
            assert_eq!(now["init.request"], first, "{step}");
            let there = step == "recovery-published";
            assert_eq!(now.len(), 1 + usize::from(there), "{step}");
            let given = fs::read_to_string(&out).unwrap().contains(r#"{"settled""#);
            assert_eq!(given, there || step == "receipt-given", "{step}");
            match there {
                false => {
                    stays_rejected(&f, &first);
                    assert_eq!(recovers(&f, &first), 1, "{step}");
                }
                // It was never sent, so it cannot be replaced.
                true => assert_eq!(tells(recover_rejected(&f)).code(), "InitNotRejected"),
            }
            let told = initialize(&f, &[]);
            assert_eq!(told.exit, 0, "{step}: {told:?}");
            assert_eq!(records(&f).len(), 2, "{step}");
            assert_eq!(grants(&f).await, 1, "{step}");
            steps.push(step);
        }
        assert_eq!(
            steps,
            ["instance-checked", "receipt-given", "recovery-published"]
        );
    });
}

/// Everything that a recovery makes is its user's to read, whatever umask it inherits.
#[test]
fn a_recovery_under_an_umask_that_takes_the_right_to_write() {
    with_cli_within(LONG, async {
        let f = rejected().await;
        let first = records(&f)["init.request"].clone();
        fs::remove_file(configuration(&f).join(".init.lock")).unwrap();
        let mut command = recover_rejected(&f);
        // SAFETY: umask is async-signal-safe, and acts on the child alone.
        #[allow(unsafe_code)]
        unsafe {
            command.pre_exec(|| {
                libc::umask(0o200);
                Ok(())
            });
        }
        command.arg("--json");
        let (exit, out, err) = said(command);
        assert_eq!((exit, &err[..]), (0, ""), "{out}");
        gives_the_rejection(&heard(exit, &out), &first);
        for file in fs::read_dir(configuration(&f)).unwrap() {
            let file = file.unwrap();
            let bits = file.metadata().unwrap().permissions().mode() & 0o7777;
            assert_eq!(bits, 0o600, "{:?}", file.file_name());
        }
        assert_eq!(initialize(&f, &[]).exit, 0);
        assert_eq!(grants(&f).await, 1);
    });
}

/// Two at once: one publishes a record, and the other finds it.
#[test]
fn two_recoveries_at_once_publish_one_record() {
    with_cli_within(LONG, async {
        let f = rejected().await;
        let first = records(&f)["init.request"].clone();
        let start = || {
            let mut command = recover_rejected(&f);
            command.arg("--json").stdout(Stdio::piped());
            command.spawn().unwrap()
        };
        let started = [start(), start()];
        let mut ended = started.map(|child| {
            let out = child.wait_with_output().unwrap();
            let text = String::from_utf8(out.stdout).unwrap();
            heard(out.status.code().unwrap(), &text)
        });
        ended.sort_by_key(|told| told.exit);
        gives_the_rejection(&ended[0], &first);
        assert_eq!(ended[1].code(), "InitNotRejected", "{ended:?}");
        assert_eq!(records(&f).len(), 2);
        assert_eq!(initialize(&f, &[]).exit, 0);
        assert_eq!(grants(&f).await, 1);
    });
}
