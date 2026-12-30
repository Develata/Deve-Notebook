//! `deve recover` with the product binary: what it rebuilds, what it does not,
//! and the line after a refused start that names it.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

#[path = "cli_recover/check.rs"]
mod check;

use common::{
    Fixture, Running, WAIT, async_test, deve, failed,
    host::{grant::grant, raw_to, result},
    ready,
    recovery::{Unresolved, status},
    writes::end_host,
};
use deve_model::{
    json::{self, Incoming},
    request::RequestV1,
    wire::*,
};
use redb::{Database, ReadableTable, TableDefinition};
use std::{
    collections::BTreeSet,
    fs,
    process::{Command, Output},
    time::Instant,
};

const ADVICE: &str = "Copy the store directory first: opening a store can rewrite its header.\n";
const DONE: &str = "recovered: every derived table was rebuilt from the primary rows. This does \
    not prove the primary tables are whole: a damaged row the rebuild does not read is found only \
    when it is read. If the same error returns, restore a backup.\n";

/// An initialized store at a path a shell would split, and end early.
fn fixture() -> Fixture {
    let mut f = Fixture::initialized();
    let store = f.base.path().join("the user's store");
    fs::rename(&f.store, &store).unwrap();
    f.store = store;
    f
}

fn run(command: Command) -> Output {
    Running::spawn(command).output(Instant::now() + WAIT)
}

fn recover(f: &Fixture) -> Output {
    let mut command = Command::new(deve());
    command
        .args(["recover", "--store"])
        .arg(&f.store)
        .args(["--repo", &f.pin()]);
    run(command)
}

/// Run a printed command as it stands, the product's `deve` on the path.
fn as_printed(line: &str) -> Output {
    let mut shell = Command::new("/bin/sh");
    shell
        .args(["-c", line])
        .env_clear()
        .env("PATH", deve().parent().unwrap());
    run(shell)
}

fn succeeded(out: Output) {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(String::from_utf8(out.stderr).unwrap(), ADVICE);
    assert_eq!(String::from_utf8(out.stdout).unwrap(), DONE);
}

fn refused_recovery(out: Output, code: &str) {
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        format!("{ADVICE}deve recover: {code}\n")
    );
    assert!(out.stdout.is_empty());
}

/// Both ways to start are refused with the code and, on a second line, what to
/// do: the copy first, then the command. Gives that command.
fn refused_start(f: &Fixture, code: &str) -> String {
    let store = f.store.canonicalize().unwrap();
    let store = store.to_str().unwrap().replace('\'', r"'\''");
    let command = format!("deve recover --store '{store}' --repo {}", f.pin());
    let advice = format!("copy the store directory, then run `{command}`");
    let (line, _) = failed(f.command(&["repo", "status"]));
    assert_eq!(line, format!("deve repo status: {code}\n{advice}\n"));
    // The process it started goes on without this store, and has the device.
    async_test(end_host(f));
    let (line, _) = failed(f.command(&["host"]));
    assert_eq!(line, format!("deve host: {code}\n{advice}\n"));
    command
}

/// D138. A commit is confirmed, its receipt goes bad on the disk, and a read
/// reports it. Then nothing opens the store again: both ways to start, the
/// check and the recovery refuse, each time, and the table stays. Without it
/// the start could come back without the commit.
#[test]
fn a_store_that_reported_damage_does_not_start_again() {
    use deve_ledger::store::{StoreError, codec::RequestKey, damage::trace};
    use std::os::unix::fs::FileExt;
    let f = fixture();
    let call = entry(&f);
    let Call::EntrySubmit(sent) = &call else {
        unreachable!()
    };
    let frame = grant(f.repo, f.key(), 2, [f.genesis()].into());
    let key = RequestKey {
        creating_key: sent.creating_key,
        request_id: sent.request_id,
    };
    let ledger = f.store.join("ledger.redb");
    let receipt = |byte: u8| {
        let bytes = fs::read(&ledger).unwrap();
        let file = fs::File::options().write(true).open(&ledger).unwrap();
        let rest = &sent.digest[1..];
        let found = bytes.windows(rest.len()).enumerate();
        let places: Vec<_> = found
            .filter(|(_, b)| *b == rest)
            .map(|(i, _)| i as u64 - 1)
            .collect();
        assert!(!places.is_empty());
        for at in places {
            file.write_all_at(&[byte], at).unwrap();
        }
    };
    // A cold cache, so that the running store reads the page again.
    trace(&[], || {
        let mut store = f.open();
        store
            .settle_entry(key, f.repo, sent.digest, &[&frame], &|| Some(1))
            .unwrap();
        receipt(sent.digest[0] ^ 1);
        assert!(matches!(
            store.request_status(key, sent.digest),
            Err(StoreError::StoreCorrupt("changed ledger block"))
        ));
        assert!(store.close().is_err());
    });
    let table = f.store.join("ledger.sums");
    for _ in 0..2 {
        assert!(table.is_file());
        check::check(&f, Some("StoreCorrupt"));
        refused_start(&f, "StoreCorrupt");
        refused_recovery(recover(&f), "StoreCorrupt");
    }
    // With the right byte it opens, and the confirmed write is there.
    receipt(sent.digest[0]);
    check::check(&f, None);
    let host = ready(&f, deve());
    async_test(async {
        let mut raw = raw_to(&f).await;
        let found = status(&mut raw, &Unresolved::call(f.key(), &call)).await;
        assert!(matches!(found, StatusOutcome::Receipt(_)), "{found:?}");
    });
    stop(host);
}

/// Stop a host and see it end cleanly.
fn stop(mut host: Running) {
    let pid = host.child().id() as i32;
    // SAFETY: a running child of this process keeps its ID until reaped.
    #[allow(unsafe_code)]
    let sent = unsafe { libc::kill(pid, libc::SIGTERM) };
    assert_eq!(sent, 0);
    let out = host.output(Instant::now() + WAIT);
    assert!(out.status.success(), "{out:?}");
}

/// A grant of the test's own, so that the store holds a receipt to ask for.
fn entry(f: &Fixture) -> Call<'static> {
    let frame = grant(f.repo, f.key(), 2, [f.genesis()].into());
    let frames = [frame.as_slice()];
    Call::EntrySubmit(EntrySubmit {
        repo: f.repo,
        creating_key: f.key(),
        request_id: [2; 16],
        digest: RequestV1::signed_entry(f.repo, &frames).unwrap().digest(),
        frames: Frames::new(frames).unwrap(),
    })
}

/// Send `call` to a running host and give its receipt.
fn written(f: &Fixture, call: &Call<'_>) -> Receipt {
    let host = ready(f, deve());
    let mut receipt = None;
    async_test(async {
        let mut raw = raw_to(f).await;
        raw.call("w", call).await;
        let text = raw.text().await;
        let Reply::EntrySubmit(answer) = result(&text, "w", Method::EntrySubmit) else {
            unreachable!()
        };
        let WriteOutcome::Receipt(found) = answer.outcome else {
            panic!("the grant settles")
        };
        receipt = Some(*found);
    });
    stop(host);
    receipt.unwrap()
}

/// The host starts again, and answers for the write as before.
fn serves(f: &Fixture, call: &Call<'_>, receipt: &Receipt) {
    let host = ready(f, deve());
    async_test(async {
        let mut raw = raw_to(f).await;
        let found = status(&mut raw, &Unresolved::call(f.key(), call)).await;
        assert_eq!(found, StatusOutcome::Receipt(Box::new(receipt.clone())));
    });
    stop(host);
}

fn edit_store(f: &Fixture, edit: impl FnOnce(&redb::WriteTransaction)) {
    // This edit models what a writer could commit through redb alone.
    let sums = f.store.join("ledger.sums");
    if sums.try_exists().unwrap() {
        std::fs::remove_file(sums).unwrap();
    }
    let db = Database::open(f.store.join("ledger.redb")).unwrap();
    let txn = db.begin_write().unwrap();
    edit(&txn);
    txn.commit().unwrap();
}

const CHUNKS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("request_chunks");

fn chunk_keys(f: &Fixture) -> BTreeSet<Vec<u8>> {
    let mut keys = BTreeSet::new();
    edit_store(f, |txn| {
        let table = txn.open_table(CHUNKS).unwrap();
        for row in table.iter().unwrap() {
            keys.insert(row.unwrap().0.value().to_vec());
        }
    });
    keys
}

#[test]
fn cli_recover_malformed_generation_preserves_receipt() {
    let f = fixture();
    let call = entry(&f);
    let receipt = written(&f, &call);
    edit_store(&f, |txn| {
        let counters = TableDefinition::<&[u8], &[u8]>::new("counters");
        let mut table = txn.open_table(counters).unwrap();
        let old = table.insert(b"generation".as_slice(), &[1, 2][..]).unwrap();
        assert_eq!(old.unwrap().value().len(), 17);
    });
    succeeded(recover(&f));
    serves(&f, &call, &receipt);
}

#[test]
fn cli_recover_derived() {
    // A store from before P5 lacks the three admission tables. The other one
    // lacks a table of the reachability index.
    for (tables, code) in [
        (
            &["heights", "history_order", "intents"][..],
            "DerivedMissing",
        ),
        (&["reach_L_node"][..], "StoreCorrupt"),
    ] {
        let f = fixture();
        let call = entry(&f);
        let receipt = written(&f, &call);
        edit_store(&f, |txn| {
            for name in tables {
                let table = TableDefinition::<&[u8], &[u8]>::new(name);
                assert!(txn.delete_table(table).unwrap(), "{name}");
            }
        });
        let command = refused_start(&f, code);
        succeeded(as_printed(&command));
        serves(&f, &call, &receipt);
    }

    // A page of a receipt is primary data: the command does not repair it, and
    // says that its success proves nothing about such a row.
    let f = fixture();
    let call = entry(&f);
    let before = chunk_keys(&f);
    written(&f, &call);
    let pages: Vec<_> = chunk_keys(&f).difference(&before).cloned().collect();
    assert!(!pages.is_empty(), "the receipt has pages of its own");
    edit_store(&f, |txn| {
        let mut table = txn.open_table(CHUNKS).unwrap();
        for key in &pages {
            assert!(table.remove(key.as_slice()).unwrap().is_some());
        }
    });
    succeeded(recover(&f));
    let host = ready(&f, deve());
    async_test(async {
        let mut raw = raw_to(&f).await;
        let (id, digest) = common::faults::request(&call);
        let ask = Call::RequestStatus(RequestStatus {
            request_id: id,
            digest,
        });
        raw.call("status", &ask).await;
        let text = raw.text().await;
        let Incoming::Error(_, error) = json::incoming(&text).unwrap() else {
            panic!("{text}")
        };
        assert!(
            format!("{error:?}").starts_with("StoreCorrupt"),
            "{error:?}"
        );
    });
    // Only this store ends. The process says so, and stops when it is told to.
    common::until(Instant::now() + WAIT, || {
        f.process_log().contains("store_failed cause=StoreCorrupt ")
    });
    stop(host);

    // A damaged primary row that the rebuild reads stops it, with that code.
    let f = fixture();
    written(&f, &entry(&f));
    edit_store(&f, |txn| {
        let mut ops = txn
            .open_table(TableDefinition::<&[u8], &[u8]>::new("ops"))
            .unwrap();
        let (key, mut value) = {
            let (key, value) = ops.first().unwrap().unwrap();
            (key.value().to_vec(), value.value().to_vec())
        };
        let middle = value.len() / 2;
        value[middle] ^= 1;
        ops.insert(key.as_slice(), value.as_slice()).unwrap();
    });
    refused_recovery(recover(&f), "StoreCorrupt");

    // A running host holds the store, and a directory without one has none.
    let f = fixture();
    let host = ready(&f, deve());
    refused_recovery(recover(&f), "StoreLocked");
    stop(host);
    fs::rename(&f.store, f.base.path().join("aside")).unwrap();
    refused_recovery(recover(&f), "StoreMissing");
    // Where nothing is, no host is asked. Another code of a refused start names no command.
    let refused = |why: &str| {
        let (line, _) = failed(f.command(&["repo", "status"]));
        assert_eq!(line, format!("deve repo status: StoreMissing\n{why}\n"));
    };
    refused(&format!("nothing is at {:?}", f.store));
    fs::create_dir(&f.store).unwrap();
    refused("there is no ledger at this path");
    assert_eq!(fs::read_dir(&f.store).unwrap().count(), 0);
    async_test(end_host(&f));
}

/// ADR 0029 §5, as its user meets it: the command names the way out, and the
/// process that refused has the device until it is stopped.
#[test]
fn a_store_blamed_for_three_crashes_opens_when_a_host_names_it() {
    use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};
    let f = fixture();
    let store = f.store.canonicalize().unwrap();
    let blamed = serde_json::json!([
        { "path": store.as_os_str().as_bytes(), "strikes": 3, "opening": false }
    ]);
    let note = f.device.join(".deve-suspects.json");
    fs::write(&note, blamed.to_string()).unwrap();
    fs::set_permissions(&note, fs::Permissions::from_mode(0o600)).unwrap();
    let (line, _) = failed(f.command(&["repo", "status"]));
    assert_eq!(
        line,
        "deve repo status: RepeatedCrash\nthis store has been involved in three crashes. Stop \
         the device host and start deve host with --store and --repo to open it explicitly\n"
    );
    let (line, _) = failed(f.command(&["host"]));
    assert!(line.starts_with("deve host: DeviceLocked\n"), "{line}");
    async_test(end_host(&f));
    let host = ready(&f, deve());
    let out = run(f.command(&["repo", "status"]));
    assert!(out.status.success(), "{out:?}");
    stop(host);
}
