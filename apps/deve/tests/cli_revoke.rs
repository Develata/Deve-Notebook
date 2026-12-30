//! P7 part 6: `revoke device --batch` through the real CLI (S2 §6.2), with a host that takes
//! two revocations in one request. Every root key here is a public one of the tests.
#![cfg(all(unix, feature = "owner"))]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    cli::root,
    host::grant::{grant_op, signed},
    owner::{
        LONG, PASS, commit, device, holding, id, initialize, killed_signing, ledger, live, owner,
        reject_request, rights, seal_root, signs, waiting, with_passphrase,
    },
    relay::{Fate, Seen, answered, behind, method},
    writes::{Gate, Lossy, Told, files, inside, inside_to, tell, with_cli_within},
};
use deve_app::{
    device::DeviceKey,
    journal::{EntryId, Journal},
    steps,
};
use deve_ledger::{op_id, parse_frame};
use deve_local::state::{self, StateRoot};
use deve_model::{
    IntentId, Op, OpId, Payload, RepoId, RevocationReason, SignerKey,
    code::Code,
    json::Encode,
    wire::{
        Bytes, Error, InvalidParamsDetail, ParamRule, Receipt, ReceiptState, Rejection,
        WriteAnswer, WriteOutcome,
    },
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::BTreeSet,
    fs,
    os::fd::IntoRawFd,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

/// Two revocations on one parent each fit, and three do not.
const LIMIT: u32 = 39 + 2 * 278;

#[test]
fn cli_child() {
    common::killed::child();
}

/// A repository that `init` made, whose host says that it takes so little. `with` puts a
/// relay between the two. Gives the host's side and the commands' side.
fn small(with: impl FnOnce(&mut Fixture) -> (Fixture, Seen)) -> (Fixture, Fixture) {
    let mut f = Fixture::empty();
    f.create(Default::default());
    let (front, seen) = with(&mut f);
    seal_root(&front);
    let host = f.start();
    assert_eq!(initialize(&front, &[]).exit, 0);
    drop(host);
    seen.limit_requests(LIMIT);
    (f, front)
}

fn founded() -> (Fixture, Fixture) {
    small(|f| behind(f, |_| Fate::Pass))
}

/// Grant a device rights so many times, one after the other, and without the CLI: this is
/// not what is tested here. Gives the grants in the order of their IDs.
fn granted(f: &Fixture, device: SignerKey, numbers: std::ops::Range<u8>) -> Vec<OpId> {
    let made = numbers.flat_map(|n| granted_at_once(f, device, n..n + 1));
    let mut grants: Vec<_> = made.collect();
    grants.sort();
    grants
}

/// The same with grants that do not know each other, so that each is a head.
fn granted_at_once(f: &Fixture, device: SignerKey, numbers: std::ops::Range<u8>) -> Vec<OpId> {
    let before = ledger(f);
    let governance = |op: &Op| matches!(op.payload, Payload::Grant(_) | Payload::Revocation(_));
    let is_head = |of: &OpId| before.values().all(|op| !op.parents.contains(of));
    let heads = before
        .iter()
        .filter(|(id, op)| governance(op) && is_head(id));
    let heads: deve_model::Frontier = heads.map(|(id, _)| *id).collect();
    let mut grants: Vec<_> = numbers
        .map(|n| {
            let mut op = grant_op(f.repo, device, n, heads.clone());
            op.intent = IntentId([n; 16]);
            let frame = signed(&op);
            commit(f, [n; 16], &[&frame]);
            op_id(parse_frame(&frame).unwrap().body)
        })
        .collect();
    grants.sort();
    grants
}

fn revoke(f: &Fixture, device: &str, more: &[&str]) -> Told {
    let args = [&[device, "--batch"][..], more].concat();
    signs(f, &["revoke", "device"], &args)
}

/// The files of recorded revocations, by what follows their action's name.
fn records(f: &Fixture) -> Vec<String> {
    let names = files(f, "journal").into_iter();
    names.filter(|name| name.contains(".cut")).collect()
}

fn cut_file(f: &Fixture) -> PathBuf {
    let names: Vec<_> = records(f)
        .into_iter()
        .filter(|name| name.ends_with(".cut"))
        .collect();
    let [name] = &names[..] else {
        panic!("{names:?}")
    };
    root(f).join("journal").join(name)
}

/// What programs get of the batches: their grants, and how far each is.
fn batches(told: &Told) -> Vec<(Vec<String>, String)> {
    let batches = told.last["result"]["batches"].as_array().unwrap();
    let batch = |batch: &Value| {
        let grants = batch["grants"].as_array().unwrap().iter();
        let grants = grants.map(|grant| grant.as_str().unwrap().to_owned());
        let state = batch["state"].as_str().unwrap().to_owned();
        (grants.collect(), state)
    };
    batches.iter().map(batch).collect()
}

/// The grants in pairs, each in this state.
fn pairs(grants: &[OpId], states: &[&str]) -> Vec<(Vec<String>, String)> {
    let pairs = grants.chunks(2).zip(states);
    pairs
        .map(|(pair, state)| (pair.iter().map(id).collect(), (*state).to_owned()))
        .collect()
}

/// `grants` are revoked once each, in this order, by one chain with one intent. It begins at
/// the heads that they are.
fn is_one_chain(f: &Fixture, grants: &[OpId], reason: RevocationReason) {
    let ops = ledger(f);
    let is_head = |of: &&OpId| grants.iter().all(|by| !ops[by].parents.contains(of));
    let mut tail: BTreeSet<OpId> = grants.iter().filter(is_head).copied().collect();
    let mut intents = BTreeSet::new();
    for grant in grants {
        let by: Vec<_> = ops
            .iter()
            .filter(|(_, op)| matches!(&op.payload, Payload::Revocation(r) if r.grant == *grant))
            .collect();
        let [(id, op)] = by[..] else {
            panic!("{grant:?} has {} revocations", by.len())
        };
        let Payload::Revocation(revocation) = &op.payload else {
            unreachable!()
        };
        assert_eq!(revocation.reason, reason);
        assert_eq!(op.parents.iter().copied().collect::<BTreeSet<_>>(), tail);
        intents.insert(op.intent);
        tail = [*id].into();
    }
    assert_eq!(intents.len(), 1, "one action");
}

const COMMITTED: [&str; 3] = ["committed"; 3];

/// The step after which the second batch is durably in the journal, and was not sent.
const SECOND: usize = 3 + 10 + 6;

/// A whole run: a request for each pair, on one chain.
#[test]
fn a_revocation_in_batches() {
    with_cli_within(LONG, async {
        let submitted = Arc::new(AtomicUsize::new(0));
        let count = submitted.clone();
        let (f, front) = small(|f| {
            behind(f, move |text| {
                count.fetch_add(
                    usize::from(method(text) == "entry.submit"),
                    Ordering::SeqCst,
                );
                Fate::Pass
            })
        });
        let submits = || submitted.load(Ordering::SeqCst);
        let (key, target) = device(0x81);
        let grants = granted(&f, key, 1..6);
        let host = f.start();
        let told = revoke(&front, &target, &["--reason", "lease_expired"]);
        assert_eq!((told.exit, told.settled.len()), (0, 3), "{told:?}");
        for settled in &told.settled {
            assert_eq!(settled["method"], "revoke device");
            assert_eq!(settled["recovered"], false);
            assert_eq!(settled["receipt"]["state"], "committed");
        }
        assert_eq!(batches(&told), pairs(&grants, &COMMITTED));
        let result = &told.last["result"];
        assert_eq!(result["outside"], json!([]));
        assert_eq!(result["journal"], json!([]));
        assert_eq!(result["cut"].as_array().unwrap().len(), 1);
        assert!(live(&f, key).await.is_empty());
        assert!(files(&front, "journal").is_empty());

        // With nothing left there is no action, and no file.
        let again = revoke(&front, &target, &[]);
        assert_eq!((again.exit, again.settled.len()), (0, 0), "{again:?}");
        assert!(batches(&again).is_empty() && files(&front, "journal").is_empty());
        drop(host);
        is_one_chain(&f, &grants, RevocationReason::LeaseExpired);

        // One that fits is one batch, and people read the same. One whose cut has more heads
        // has less place in its first batch.
        for (at_once, requests) in [(false, 1), (true, 2)] {
            let more = match at_once {
                false => granted(&f, key, 6..8),
                true => granted_at_once(&f, key, 8..11),
            };
            let host = f.start();
            let submitted = submits();
            let mut command = owner(&front, &["revoke", "device"], &[&target, "--batch"]);
            with_passphrase(&mut command);
            let people = common::cli::done(command);
            let n = more.len();
            let said = format!("{n} of {n} grants of the device are revoked");
            assert!(people.contains(&said), "{people}");
            assert_eq!(submits() - submitted, requests, "{people}");
            drop(host);
            is_one_chain(&f, &more, RevocationReason::Revoked);
        }
    });
}

/// `cli_revoke_batch_resume`: a run killed at any step is finished by the next, at its cut
/// and on its chain. A grant to the key that nobody sent is settled meanwhile and listed.
#[test]
fn cli_revoke_batch_resume() {
    with_cli_within(LONG, async {
        let mut seen = Vec::new();
        let (f, front) = founded();
        for stop in 1.. {
            assert!(stop < 60, "{seen:?}");
            let (key, target) = device(100 + stop);
            let grants = granted(&f, key, 3 * stop..3 * stop + 3);
            let host = f.start();
            let words = ["revoke", "device"];
            let killed = killed_signing(&front, &words, &[&target, "--batch"], stop);
            let step = match killed {
                Ok(step) => step,
                Err(exit) => {
                    assert_eq!(exit, 0);
                    drop(host);
                    is_one_chain(&f, &grants, RevocationReason::Revoked);
                    break;
                }
            };
            seen.push(step.clone());
            let begun = !records(&front).iter().all(|name| !name.ends_with(".cut"));
            let left = live(&f, key).await.len();
            assert!([3, 1, 0].contains(&left), "{step}");

            // Meanwhile somebody granted the device more, and that was not sent.
            let person = ["--author", "new:person:P", "--caps", "text", "--label", "L"];
            let grant = [&["--device", &target][..], &person].concat();
            let unsent = killed_signing(&front, &["grant"], &grant, "Sync");
            assert_eq!(unsent.as_deref(), Ok("Sync"), "{step}");
            let told = revoke(&front, &target, &[]);
            let is_grant = |settled: &&Value| settled["method"] == "grant";
            let of_grant: Vec<_> = told.settled.iter().filter(is_grant).collect();
            assert_eq!(of_grant.len(), 1, "{step}: {told:?}");
            assert_eq!(of_grant[0]["receipt"]["state"], "committed");
            let late: OpId = {
                let op = &of_grant[0]["receipt"]["ops"][0]["op"];
                OpId(common::writes::node(op).0)
            };
            // Between the steps of a request that is the only one of its action, S2's rule
            // for every write holds: its result is given, and nothing else is done.
            let told = match told.code() {
                "RecoveredPending" => {
                    assert!(!begun, "{step}: {told:?}");
                    revoke(&front, &target, &[])
                }
                _ => told,
            };
            assert_eq!(told.exit, 0, "{step}: {told:?}");
            let result = &told.last["result"];
            assert!(records(&front).is_empty(), "{step}");
            if begun {
                assert_eq!(result["outside"], json!([id(late)]), "{step}");
                assert_eq!(live(&f, key).await, [late], "{step}");
                assert_eq!(batches(&told), pairs(&grants, &COMMITTED[..2]), "{step}");
            } else {
                // The first run ended, or never began: this is another action.
                assert_eq!(result["outside"], json!([]), "{step}");
                assert!(live(&f, key).await.is_empty(), "{step}");
            }
            assert_eq!(result["journal"], json!([]), "{step}");
            drop(host);
            if begun || left == 0 {
                is_one_chain(&f, &grants, RevocationReason::Revoked);
            }
        }
        let entry = [
            "temp-synced",
            "batch-linked",
            "batch-synced",
            "temp-synced",
            "Link",
            "Sync",
            "Send",
            "Give(Committed)",
            "Unlink(Some(Committed))",
            "SyncGone(Some(Committed))",
        ];
        let end = ["cut-removed", "cut-gone", "batch-removed", "batch-removed"];
        let cut = ["temp-synced", "cut-linked", "cut-synced"];
        assert_eq!(cut.len() + entry.len() + 6, SECOND);
        let expected = [&cut[..], &entry, &entry, &end].concat();
        assert_eq!(seen, expected);
    });
}

/// The disk of the journal fails from one step on. No batch is sent whose record or entry a
/// power loss could take away, and the next run finishes on the same chain.
#[test]
fn a_disk_that_fails_under_a_batch() {
    with_cli_within(LONG, async {
        // Where it fails, how the run ends then, and how many batches were sent. The first
        // three `temp-synced` are of the cut, the batch and its entry.
        let (f, front) = founded();
        for (n, (step, time, exit, sent)) in [
            ("temp-synced", 1, 1, 0),
            ("cut-linked", 1, 1, 0),
            ("cut-synced", 1, 1, 0),
            ("temp-synced", 2, 1, 0),
            ("batch-linked", 1, 1, 0),
            ("batch-synced", 1, 1, 0),
            ("temp-synced", 3, 1, 0),
            ("Link", 1, 3, 0),
            // The result is given, and the entry cannot be removed.
            ("Sync", 1, 3, 1),
            ("Give(Committed)", 1, 3, 1),
            ("Unlink(Some(Committed))", 1, 1, 1),
            ("SyncGone(Some(Committed))", 1, 1, 1),
            ("cut-removed", 1, 1, 2),
        ]
        .into_iter()
        .enumerate()
        {
            let n = 1 + n as u8;
            let (key, target) = device(100 + n);
            let grants = granted(&f, key, 3 * n..3 * n + 3);
            let host = f.start();
            let passphrase = holding(PASS).into_raw_fd().to_string();
            let args = [
                &target[..],
                "--batch",
                "--json",
                "--passphrase-fd",
                &passphrase,
            ];
            let line = owner(&front, &["revoke", "device"], &args);
            let disk = root(&front).join("journal");
            let left = Cell::new(time);
            let made = inside(&line, move |at| {
                if at == step && left.replace(left.get() - 1) == 1 {
                    steps::break_syncs(&disk);
                }
            });
            let (ended, out) = made.join().unwrap();
            assert_eq!(ended, exit, "{step} {time}: {out}");
            assert!(out.contains("StateIo"), "{step}: {out}");
            let receipts = out.matches("\"settled\"").count();
            assert_eq!(receipts, sent, "{step}: {out}");
            let left = live(&f, key).await.len();
            assert_eq!(left, [3, 1, 0][sent], "{step}: {out}");

            let told = revoke(&front, &target, &[]);
            assert_eq!(told.exit, 0, "{step}: {told:?}");
            assert!(live(&f, key).await.is_empty(), "{step}");
            // With nothing left to revoke no action begins, and it is the next one that
            // removes the batch records of one that is over.
            let rest = files(&front, "journal");
            assert_eq!(rest.is_empty(), sent < 2, "{step}");
            assert!(rest.iter().all(|name| name.contains(".cut-")), "{rest:?}");
            drop(host);
            is_one_chain(&f, &grants, RevocationReason::Revoked);
        }
    });
}

/// The receipt of a batch cannot be written. Its entry stays, and the next run gives it and
/// goes on.
#[test]
fn a_batch_whose_result_nobody_gets() {
    with_cli_within(LONG, async {
        for calls in [0, 2] {
            let (f, front) = founded();
            let (key, target) = device(0x84);
            let grants = granted(&f, key, 1..4);
            let host = f.start();
            let passphrase = holding(PASS).into_raw_fd().to_string();
            let args = [
                &target[..],
                "--batch",
                "--json",
                "--passphrase-fd",
                &passphrase,
            ];
            let line = owner(&front, &["revoke", "device"], &args);
            let (exit, _) = inside_to(&line, calls, |_| {}).join().unwrap();
            assert_eq!((exit, waiting(&front).len()), (3, 1));
            let told = revoke(&front, &target, &[]);
            assert_eq!(told.exit, 0, "{told:?}");
            assert_eq!(told.settled[0]["recovered"], true);
            assert_eq!(told.settled.len(), 2 - calls / 2);
            assert_eq!(batches(&told), pairs(&grants, &COMMITTED[..2]));
            assert!(files(&front, "journal").is_empty());
            drop(host);
            is_one_chain(&f, &grants, RevocationReason::Revoked);
        }
    });
}

/// `cli_revoke_batch_resume`: while one run works on an action, another one stops, whether
/// the first has a request under way or is between two.
#[test]
fn two_runs_never_continue_one_revocation() {
    // The first request is `init`'s, and then there is one for each batch. Between two, the
    // run has the lock of the cut file and no other.
    let gates: [fn(&mut Fixture) -> Gate; 2] = [
        |f| Gate::nth(f, "entry.submit", 3),
        |f| Gate::after(f, "entry.submit", 2, "request.status"),
    ];
    with_cli_within(LONG, async {
        for (gate, under_way) in gates.into_iter().zip([1, 0]) {
            two_runs(gate, under_way).await;
        }
    });
}

async fn two_runs(gate: fn(&mut Fixture) -> Gate, under_way: usize) {
    let mut made = None;
    let (f, front) = small(|f| {
        let mut gate = gate(f);
        let front = std::mem::replace(&mut gate.front, Fixture::empty());
        let seen = gate.seen.clone();
        made = Some(gate);
        (front, seen)
    });
    let gate = made.unwrap();
    let (key, target) = device(0x85);
    let grants = granted(&f, key, 1..6);
    let host = f.start();
    let mut first = owner(&front, &["revoke", "device"], &[&target, "--batch"]);
    with_passphrase(&mut first);
    let first = first.arg("--json").stdout(Stdio::piped()).spawn().unwrap();
    gate.arrived();

    let there = files(&front, "journal");
    let requests = there.iter().filter(|name| name.ends_with(".req"));
    assert_eq!(requests.count(), under_way);
    let second = revoke(&front, &target, &[]);
    assert_eq!(
        (second.exit, second.code()),
        (1, "RequestInFlight"),
        "{second:?}"
    );
    assert!(second.settled.is_empty());
    assert_eq!(files(&front, "journal"), there);
    assert_eq!(live(&f, key).await.len(), 3);
    gate.open();
    let out = String::from_utf8(first.wait_with_output().unwrap().stdout).unwrap();
    let first = common::writes::heard(0, &out);
    assert_eq!(batches(&first), pairs(&grants, &COMMITTED));
    drop(host);
    is_one_chain(&f, &grants, RevocationReason::Revoked);
}

/// A host that does not take even one revocation at this cut. Then there is no action: its cut
/// is not even published, since with enough heads no run could ask for it again. One that was
/// published for a host that took more is removed, and the next run has a cut of its own.
#[test]
fn a_first_batch_that_cannot_be_sent_ends_its_action() {
    with_cli_within(LONG, async {
        let mut limits = None;
        let (f, front) = small(|f| {
            let made = behind(f, |_| Fate::Pass);
            limits = Some(made.1.clone());
            made
        });
        let limits = limits.unwrap();
        let (key, target) = device(0x8f);
        let grants = granted(&f, key, 1..4);
        let host = f.start();
        let (words, args) = (["revoke", "device"], [&target[..], "--batch"]);
        for published in [false, true] {
            if published {
                limits.limit_requests(LIMIT);
                killed_signing(&front, &words, &args, "cut-synced").unwrap();
                assert!(cut_file(&front).exists());
            }
            limits.limit_requests(39 + 200);
            if !published {
                let run = killed_signing(&front, &words, &args, "cut-linked");
                assert_eq!(run, Err(1), "it ended by itself");
            }
            let told = revoke(&front, &target, &[]);
            assert_eq!((told.exit, told.code()), (1, "RevocationTooLarge"));
            assert!(told.settled.is_empty(), "{told:?}");
            assert_eq!(files(&front, "journal"), [""; 0]);
            assert_eq!(live(&f, key).await, grants);
        }
        limits.limit_requests(LIMIT);
        // Another reason would not go with the cut that was given up.
        let told = revoke(&front, &target, &["--reason", "lease_expired"]);
        assert_eq!(told.exit, 0, "{told:?}");
        drop(host);
        is_one_chain(&f, &grants, RevocationReason::LeaseExpired);
    });
}

/// A later batch that the host does not take ends the run and not the action: what was sent
/// is a part of it, and the next run goes on at the same cut.
#[test]
fn a_later_batch_that_cannot_be_sent_keeps_its_action() {
    with_cli_within(LONG, async {
        let mut limits = None;
        let (f, front) = small(|f| {
            let made = behind(f, |_| Fate::Pass);
            limits = Some(made.1.clone());
            made
        });
        let limits = limits.unwrap();
        let (key, target) = device(0x90);
        let grants = granted(&f, key, 1..4);
        let host = f.start();
        let (words, args) = (["revoke", "device"], [&target[..], "--batch"]);
        killed_signing(&front, &words, &args, "SyncGone(Some(Committed))").unwrap();
        let (left, cut) = (live(&f, key).await, fs::read(cut_file(&front)).unwrap());
        assert_eq!(left.len(), 1);
        limits.limit_requests(39 + 200);
        let told = revoke(&front, &target, &[]);
        assert_eq!((told.exit, told.code()), (1, "RevocationTooLarge"));
        assert!(fs::read(cut_file(&front)).unwrap() == cut, "{told:?}");
        assert_eq!(live(&f, key).await, left);
        limits.limit_requests(LIMIT);
        let told = revoke(&front, &target, &[]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert_eq!(batches(&told), pairs(&grants, &COMMITTED[..2]));
        assert!(records(&front).is_empty());
        drop(host);
        is_one_chain(&f, &grants, RevocationReason::Revoked);
    });
}

/// Without an answer the run says how far it is, and the next one goes on.
#[test]
fn a_batch_without_an_answer() {
    with_cli_within(LONG, async {
        for before in [true, false] {
            let mut lossy = None;
            let (f, front) = small(|f| {
                let mut made = Lossy::new(f, "entry.submit", before);
                made.back();
                let front = std::mem::replace(&mut made.front, Fixture::empty());
                let seen = made.seen.clone();
                lossy = Some(made);
                (front, seen)
            });
            let lossy = lossy.unwrap();
            let (key, target) = device(0x86);
            let grants = granted(&f, key, 1..6);
            let host = f.start();
            lossy.arm();
            let lost = revoke(&front, &target, &[]);
            assert_eq!(
                (lost.exit, lost.code()),
                (3, "RequestUnanswered"),
                "{lost:?}"
            );
            assert_eq!(
                batches(&lost),
                pairs(&grants, &["pending", "unsent", "unsent"])
            );
            let result = &lost.last["result"];
            assert!(result.get("outside").is_none() && result.get("journal").is_none());
            assert_eq!(live(&f, key).await.len(), if before { 5 } else { 3 });
            lossy.back();
            let told = revoke(&front, &target, &[]);
            assert_eq!((told.exit, told.settled.len()), (0, 3), "{told:?}");
            assert_eq!(told.settled[0]["recovered"], true);
            assert_eq!(told.settled[0]["request"], lost.last["request"]);
            assert_eq!(told.settled[1]["recovered"], false);
            assert_eq!(batches(&told), pairs(&grants, &COMMITTED));
            drop(host);
            is_one_chain(&f, &grants, RevocationReason::Revoked);
        }
    });
}

/// What a host behind [`deaf`] does not answer.
#[derive(Clone, Default)]
struct Deaf {
    /// Nothing but `hello`.
    all: Arc<AtomicBool>,
    /// What is asked or sent of a request.
    requests: Arc<AtomicBool>,
    /// It refuses those instead, and takes them again as soon as the grants are read, which
    /// comes after the look at the journal.
    until_read: Arc<AtomicBool>,
    /// How many of them had no answer.
    lost: Arc<AtomicUsize>,
}

fn deaf() -> (Fixture, Fixture, Deaf) {
    let deaf = Deaf::default();
    let to = deaf.clone();
    let (f, front) = small(|f| {
        behind(f, move |text| {
            let is = |switch: &AtomicBool| switch.load(Ordering::SeqCst);
            match &method(text)[..] {
                "hello" => Fate::Pass,
                _ if is(&to.all) => Fate::Cut,
                "request.status" | "entry.submit" if is(&to.requests) => {
                    if is(&to.until_read) {
                        let refused = InvalidParamsDetail {
                            field: "digest".into(),
                            rule: ParamRule::Type,
                        };
                        return answered(text, &Error::InvalidParams(refused));
                    }
                    to.lost.fetch_add(1, Ordering::SeqCst);
                    Fate::Cut
                }
                "identity.grants" if is(&to.until_read) => {
                    to.requests.store(false, Ordering::SeqCst);
                    Fate::Pass
                }
                _ => Fate::Pass,
            }
        })
    });
    (f, front, deaf)
}

/// The entry of a batch is there, and its status cannot be had. The run ends after three
/// reconnections. Nothing is signed for it, and it gets no three more.
#[test]
fn a_batch_that_nobody_answers_for_is_not_signed_again() {
    with_cli_within(LONG, async {
        let (f, front, deaf) = deaf();
        let (key, target) = device(0x8e);
        let grants = granted(&f, key, 1..6);
        let host = f.start();
        deaf.requests.store(true, Ordering::SeqCst);
        let first = revoke(&front, &target, &[]);
        assert_eq!((first.exit, first.code()), (3, "RequestUnanswered"));
        let request = first.last["request"].clone();
        let there = files(&front, "journal");
        deaf.lost.store(0, Ordering::SeqCst);
        let again = revoke(&front, &target, &[]);
        assert_eq!(deaf.lost.load(Ordering::SeqCst), 1 + 3);
        assert_eq!(
            (again.exit, again.code()),
            (3, "RequestUnanswered"),
            "{again:?}"
        );
        assert!(again.last.get("request").is_none(), "{again:?}");
        let message = again.last["error"]["message"].as_str().unwrap();
        assert!(message.contains("deve request resend"), "{message}");
        assert_eq!(batches(&again)[0], batches(&first)[0]);
        assert_eq!(files(&front, "journal"), there);
        assert_eq!(live(&f, key).await.len(), 5);
        deaf.requests.store(false, Ordering::SeqCst);
        let told = revoke(&front, &target, &[]);
        assert_eq!((told.exit, told.settled.len()), (0, 3), "{told:?}");
        assert_eq!(told.settled[0]["request"], request);
        drop(host);
        is_one_chain(&f, &grants, RevocationReason::Revoked);
    });
}

/// The receipt of a batch was given, and nothing can be read after that. The end says of the
/// batch what its receipt says, whether this run sent it first or found its entry.
#[test]
fn a_batch_is_committed_as_soon_as_its_receipt_is_given() {
    with_cli_within(LONG, async {
        for recovered in [false, true] {
            let (f, front, deaf) = deaf();
            let (key, target) = device(0x90);
            let grants = granted(&f, key, 1..6);
            let host = f.start();
            let words = ["revoke", "device"];
            let args = [&target[..], "--batch"];
            if recovered {
                killed_signing(&front, &words, &args, "Give(Committed)").unwrap();
                deaf.requests.store(true, Ordering::SeqCst);
                deaf.until_read.store(true, Ordering::SeqCst);
            }
            let passphrase = holding(PASS).into_raw_fd().to_string();
            let mut line = owner(&front, &words, &args);
            line.args(["--json", "--passphrase-fd", &passphrase]);
            let all = deaf.all.clone();
            let made = inside(&line, move |step| {
                if step == "SyncGone(Some(Committed))" {
                    all.store(true, Ordering::SeqCst);
                }
            });
            let (exit, out) = made.join().unwrap();
            let told = common::writes::heard(exit, &out);
            assert_ne!(told.exit, 0, "{told:?}");
            assert_eq!(told.settled.len(), 1, "{told:?}");
            assert_eq!(told.settled[0]["recovered"], recovered);
            let states: Vec<_> = batches(&told).into_iter().map(|(_, state)| state).collect();
            assert_eq!(states[0], "committed", "{told:?}");
            assert!(states[1..].iter().all(|state| state == "unsent"));
            deaf.all.store(false, Ordering::SeqCst);
            assert_eq!(revoke(&front, &target, &[]).exit, 0);
            drop(host);
            is_one_chain(&f, &grants, RevocationReason::Revoked);
        }
    });
}

/// The entries in the journal, as the library reads them.
fn heads(f: &Fixture) -> Vec<(EntryId, [u8; 32])> {
    let root = StateRoot::open(&state::root(&root(f)).unwrap()).unwrap();
    let journal = Journal::open(&root).unwrap();
    let entries = journal.look().unwrap().entries.into_iter();
    entries
        .map(|listed| (listed.id, listed.head.unwrap().digest))
        .collect()
}

/// `cli_revoke_batch_rejected`: a rejected batch ends its action, once its result is given,
/// and the next run takes a new cut. So it is after a kill at any step in between.
#[test]
fn cli_revoke_batch_rejected() {
    with_cli_within(LONG, async {
        // Without a kill first.
        let mut seen = Vec::new();
        let (f, front) = founded();
        for stop in 0.. {
            assert!(stop < 40, "{seen:?}");
            let (key, target) = device(100 + stop);
            let grants = granted(&f, key, 5 * stop + 1..5 * stop + 6);
            let host = f.start();
            // The second batch is in the journal, and was not sent.
            let words = ["revoke", "device"];
            let args = [&target[..], "--batch"];
            let killed = killed_signing(&front, &words, &args, SECOND);
            assert_eq!(killed.as_deref(), Ok("Sync"));
            drop(host);
            let [(rejected, digest)] = heads(&front)[..] else {
                panic!()
            };
            reject_request(&f, rejected.0, digest);
            let host = f.start();
            assert_eq!(live(&f, key).await, grants[2..]);

            let given = |told: &Told| {
                assert_eq!((told.exit, told.settled.len()), (1, 1), "{told:?}");
                let settled = told.earlier();
                let rejected_with = &settled["receipt"]["state"]["rejected"]["code"];
                assert_eq!(settled["request"]["request_id"], rejected.to_string()[65..]);
                assert_eq!(told.code(), rejected_with.as_str().unwrap());
                assert_eq!(batches(told), pairs(&grants[..2], &["committed"]));
                // The final check was made, and none of these is outside the cut.
                assert_eq!(told.last["result"]["outside"], json!([]));
            };
            if stop == 0 {
                given(&revoke(&front, &target, &[]));
                assert!(records(&front).is_empty());
                assert_eq!(live(&f, key).await, grants[2..], "nothing more was sent");
            } else {
                match killed_signing(&front, &words, &args, stop) {
                    Ok(step) => seen.push(step),
                    Err(exit) => {
                        assert_eq!(exit, 1);
                        drop(host);
                        break;
                    }
                }
                let step = seen.last().unwrap();
                // Who removed it gave it first.
                if !waiting(&front).is_empty() {
                    given(&revoke(&front, &target, &[]));
                } else {
                    let out = fs::read_to_string(front.base.path().join("out")).unwrap();
                    assert!(out.contains("\"rejected\""), "{step}: {out}");
                }
            }
            // A new cut, at which three are live.
            let told = revoke(&front, &target, &[]);
            assert_eq!(
                (told.exit, told.settled.len()),
                (0, 2),
                "{seen:?}: {told:?}"
            );
            assert_eq!(batches(&told), pairs(&grants[2..], &COMMITTED[..2]));
            assert_eq!(told.last["result"]["cut"].as_array().unwrap().len(), 1);
            assert!(live(&f, key).await.is_empty());
            assert!(files(&front, "journal").is_empty());
            assert!(rights(&f, key).await.values().all(|by| by.len() == 1));
            drop(host);
        }
        let expected = [
            "Open",
            "WaitLock",
            "CheckName",
            "Sync",
            "Check",
            "Ask",
            "temp-synced",
            "Record(Rejected)",
            "SyncRecords(Rejected)",
            "Give(Rejected)",
            "Unlink(Some(Rejected))",
            "SyncGone(Some(Rejected))",
            "cut-removed",
            "cut-gone",
            "batch-removed",
            "batch-removed",
        ];
        assert_eq!(seen, expected);
    });
}

/// A rejection that the run's own request gets ends the action too.
#[test]
fn a_batch_that_the_host_rejects() {
    with_cli_within(LONG, async {
        let count = AtomicUsize::new(0);
        let rejects = move |text: &str| {
            if method(text) != "entry.submit" {
                return Fate::Pass;
            }
            match count.fetch_add(1, Ordering::SeqCst) {
                2 => rejection(text),
                _ => Fate::Pass,
            }
        };
        let (f, front) = small(|f| behind(f, rejects));
        let (key, target) = device(0x88);
        let grants = granted(&f, key, 1..6);
        let host = f.start();
        let told = revoke(&front, &target, &[]);
        assert_eq!((told.exit, told.code()), (1, "Malformed{size}"), "{told:?}");
        assert_eq!(told.settled.len(), 2);
        assert_eq!(told.settled[1]["recovered"], false);
        assert_eq!(batches(&told), pairs(&grants[..2], &["committed"]));
        assert_eq!(told.last["result"]["outside"], json!([]));
        assert!(files(&front, "journal").is_empty());
        assert_eq!(live(&f, key).await, grants[2..]);
        let told = revoke(&front, &target, &[]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert!(live(&f, key).await.is_empty());
        drop(host);
    });
}

/// The status of a batch is refused when the journal is looked at, and then it is a
/// rejection. The batch before it has its receipt, so the end says that it committed.
#[test]
fn a_late_rejection_leaves_what_had_committed() {
    with_cli_within(LONG, async {
        let (f, front, deaf) = deaf();
        let (key, target) = device(0x93);
        let grants = granted(&f, key, 1..6);
        let host = f.start();
        let (words, args) = (["revoke", "device"], [&target[..], "--batch"]);
        killed_signing(&front, &words, &args, SECOND).unwrap();
        drop(host);
        let [(rejected, digest)] = heads(&front)[..] else {
            panic!()
        };
        reject_request(&f, rejected.0, digest);
        let host = f.start();
        deaf.requests.store(true, Ordering::SeqCst);
        deaf.until_read.store(true, Ordering::SeqCst);
        let told = revoke(&front, &target, &[]);
        assert_eq!((told.exit, told.settled.len()), (1, 1), "{told:?}");
        let code = &told.earlier()["receipt"]["state"]["rejected"]["code"];
        assert_eq!(told.code(), code.as_str().unwrap());
        assert_eq!(batches(&told), pairs(&grants[..2], &["committed"]));
        assert_eq!(live(&f, key).await, grants[2..]);
        drop(host);
    });
}

/// Run `revoke device --batch`. When it comes to `step`, its host ends, `meanwhile` happens,
/// and a new host starts.
fn restored(
    f: &Fixture,
    front: &Fixture,
    target: &str,
    step: &'static str,
    meanwhile: impl FnOnce(),
) -> Told {
    let host = f.start();
    let passphrase = holding(PASS).into_raw_fd().to_string();
    let mut line = owner(front, &["revoke", "device"], &[target, "--batch"]);
    line.args(["--json", "--passphrase-fd", &passphrase]);
    let (here, arrived) = std::sync::mpsc::channel();
    let (go, on) = std::sync::mpsc::channel();
    let run = inside(&line, move |at| {
        if at == step {
            here.send(()).unwrap();
            on.recv().unwrap();
        }
    });
    arrived.recv_timeout(LONG).expect("the step");
    drop(host);
    meanwhile();
    let _host = f.start();
    go.send(()).unwrap();
    let (exit, out) = run.join().unwrap();
    common::writes::heard(exit, &out)
}

/// The first batch committed, and another command revoked the rest. The next run finds
/// nothing to revoke, and then the store goes back to where only the first one is done. No
/// batch of this action had those grants, and they are named all the same.
#[test]
fn a_grant_that_somebody_else_revoked_is_named_when_it_is_back() {
    with_cli_within(LONG, async {
        let (f, front) = founded();
        let (key, target) = device(0x91);
        let grants = granted(&f, key, 1..5);
        let host = f.start();
        let (words, args) = (["revoke", "device"], [&target[..], "--batch"]);
        killed_signing(&front, &words, &args, "SyncGone(Some(Committed))").unwrap();
        drop(host);
        let before = f.backup();
        let host = f.start();
        for grant in &grants[2..] {
            let told = signs(&front, &["revoke", "grant"], &[&id(grant)]);
            assert_eq!(told.exit, 0, "{told:?}");
        }
        assert!(live(&f, key).await.is_empty());
        drop(host);

        let told = restored(&f, &front, &target, "cut-gone", || f.restore(&before));
        assert_eq!((told.exit, told.code()), (1, "RevocationLost"), "{told:?}");
        let result = &told.last["result"];
        let back: Vec<_> = grants[2..].iter().map(id).collect();
        assert_eq!(result["live_again"], json!(back));
        assert_eq!(result["outside"], json!([]));
        assert_eq!(batches(&told), pairs(&grants[..2], &["committed"]));
        let _host = f.start();
        assert_eq!(live(&f, key).await, grants[2..]);
    });
}

/// The first batch committed, the second is rejected, and the store goes back to before both.
/// The rejection has its receipt in the output, and what is lost is the end of the command.
/// The grants of the rejected batch are live as they should be.
#[test]
fn what_is_lost_comes_before_a_rejection() {
    with_cli_within(LONG, async {
        let count = AtomicUsize::new(0);
        let rejects = move |text: &str| match method(text) == "entry.submit" {
            // The first one is `init`'s.
            true if count.fetch_add(1, Ordering::SeqCst) == 2 => rejection(text),
            _ => Fate::Pass,
        };
        let (f, front) = small(|f| behind(f, rejects));
        let (key, target) = device(0x92);
        let grants = granted(&f, key, 1..6);
        let before = f.backup();
        let told = restored(&f, &front, &target, "cut-gone", || f.restore(&before));
        assert_eq!((told.exit, told.code()), (1, "RevocationLost"), "{told:?}");
        assert_eq!(told.settled.len(), 2);
        let state = &told.settled[1]["receipt"]["state"];
        assert_eq!(state["rejected"]["code"], "Malformed{size}");
        let result = &told.last["result"];
        let back: Vec<_> = grants[..2].iter().map(id).collect();
        assert_eq!(result["live_again"], json!(back));
        assert_eq!(batches(&told), pairs(&grants[..2], &["committed"]));
        let _host = f.start();
        assert_eq!(live(&f, key).await, grants);
    });
}

/// A terminal rejection of the signed entry in this call, as a host would answer.
fn rejection(text: &str) -> Fate {
    let call: Value = serde_json::from_str(text).unwrap();
    let bytes = |name: &str| common::writes::node(&call["params"][name]).0;
    let request_id = call["params"]["request_id"].as_str().unwrap();
    let byte = |n: usize| u8::from_str_radix(&request_id[2 * n..2 * n + 2], 16).unwrap();
    let receipt = Receipt {
        repo: RepoId(bytes("repo")),
        creating_key: SignerKey(bytes("creating_key")),
        request_id: std::array::from_fn(byte),
        digest: bytes("digest"),
        state: ReceiptState::Rejected(Rejection {
            code: Code::MalformedSize,
            failing: None,
        }),
        op_count: 0,
        detail_tag: 0,
        detail_bytes: 0,
        fingerprint: [0; 32],
        ops: Vec::new(),
        detail: Some(Bytes(Vec::new())),
    };
    let answer = WriteAnswer {
        outcome: WriteOutcome::Receipt(Box::new(receipt)),
        next_base: None,
    };
    Fate::Say(format!(
        r#"{{"jsonrpc":"2.0","id":{},"result":{}}}"#,
        call["id"],
        answer.to_json()
    ))
}

/// `cli_revoke_cut_mismatch`: a cut file that was changed, and another reason, revoke
/// nothing. The answer names the file that ends the action.
#[test]
fn cli_revoke_cut_mismatch() {
    with_cli_within(LONG, async {
        let (f, front) = founded();
        let (key, target) = device(0x89);
        let grants = granted(&f, key, 1..4);
        let host = f.start();
        let args = [&target[..], "--batch"];
        let step = killed_signing(
            &front,
            &["revoke", "device"],
            &args,
            "SyncGone(Some(Committed))",
        );
        assert!(step.is_ok());
        let left = grants[2..].to_vec();
        assert_eq!(live(&f, key).await, left);
        let (cut, there) = (cut_file(&front), records(&front));
        let good = fs::read(&cut).unwrap();
        let record = cut.with_file_name(&there[0]);
        assert!(there[0].ends_with(".cut-1"), "{there:?}");
        let first = fs::read(&record).unwrap();
        let names_it = |told: Told, code: &str| {
            assert_eq!((told.exit, told.code()), (1, code), "{told:?}");
            assert!(told.settled.is_empty());
            let message = told.last["error"]["message"].as_str().unwrap().to_owned();
            assert!(message.contains(cut.to_str().unwrap()), "{message}");
        };

        names_it(
            revoke(&front, &target, &["--reason", "lease_expired"]),
            "JournalCorrupt",
        );
        for (path, bytes) in [(&cut, &good), (&record, &first)] {
            let mut changed = bytes.clone();
            changed[40] ^= 1;
            fs::write(path, &changed).unwrap();
            names_it(revoke(&front, &target, &[]), "JournalCorrupt");
            fs::write(path, bytes).unwrap();
        }
        assert_eq!(records(&front), there, "nothing was changed or removed");
        assert_eq!(live(&f, key).await, left, "nothing was revoked");

        // Whoever removes the file by hand ends the action.
        fs::remove_file(&cut).unwrap();
        let told = revoke(&front, &target, &["--reason", "lease_expired"]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert_eq!(batches(&told), pairs(&left, &["committed"]));
        assert!(files(&front, "journal").is_empty());
        drop(host);
    });
}

/// What no run can go on with is said, with the file that ends the action.
#[test]
fn a_recorded_revocation_that_is_stuck() {
    with_cli_within(LONG, async {
        let (mut f, mut front) = founded();
        let before = f.backup();
        let (key, target) = device(0x8a);
        granted(&f, key, 1..4);
        let host = f.start();
        let args = [&target[..], "--batch"];
        killed_signing(
            &front,
            &["revoke", "device"],
            &args,
            "SyncGone(Some(Committed))",
        )
        .unwrap();
        drop(host);
        let cut = cut_file(&front);
        let there = records(&front);
        let stuck = |f: &Fixture, code: &str| {
            let told = revoke(f, &target, &[]);
            assert_eq!((told.exit, told.code()), (1, code), "{told:?}");
            let message = told.last["error"]["message"].as_str().unwrap();
            assert!(message.contains(cut.to_str().unwrap()), "{message}");
            assert_eq!(records(f), there);
        };

        let other = f.base.path().join("other");
        DeviceKey::open_or_create(&other).unwrap();
        let own = std::mem::replace(&mut f.device, other.clone());
        front.device = other;
        common::relay::relay(&front, &f.run, |_| Fate::Pass);
        let host = f.start();
        stuck(&front, "JournalKeyUnavailable");
        drop(host);
        f.device = own.clone();
        front.device = own;
        let now = f.backup();
        f.restore(&before);
        let host = f.start();
        stuck(&front, "UnknownBase");
        drop(host);

        // Its ledger is back.
        f.restore(&now);
        let host = f.start();
        let told = revoke(&front, &target, &[]);
        assert_eq!(told.exit, 0, "{told:?}");
        assert!(live(&f, key).await.is_empty());
        drop(host);
    });
}

/// The store is restored to before the first batch. The recorded batch settles again, once,
/// under its own ID.
#[test]
fn a_batch_that_a_restore_took_back() {
    with_cli_within(LONG, async {
        let (f, front) = founded();
        let (key, target) = device(0x8b);
        let grants = granted(&f, key, 1..4);
        let before = f.backup();
        let host = f.start();
        let args = [&target[..], "--batch"];
        killed_signing(
            &front,
            &["revoke", "device"],
            &args,
            "SyncGone(Some(Committed))",
        )
        .unwrap();
        let first = rights(&f, key).await;
        drop(host);
        f.restore(&before);
        let host = f.start();
        assert_eq!(live(&f, key).await, grants);
        let told = revoke(&front, &target, &[]);
        assert_eq!((told.exit, told.settled.len()), (0, 2), "{told:?}");
        let now = rights(&f, key).await;
        for grant in &grants[..2] {
            assert_eq!(now[grant], first[grant], "the same revocation");
        }
        drop(host);
        is_one_chain(&f, &grants, RevocationReason::Revoked);
    });
}

/// A recorded batch that never had an entry is prepared again from its record.
#[test]
fn a_batch_that_was_only_recorded() {
    with_cli_within(LONG, async {
        let (f, front) = founded();
        let (key, target) = device(0x8c);
        let grants = granted(&f, key, 1..4);
        let host = f.start();
        let args = [&target[..], "--batch"];
        killed_signing(&front, &["revoke", "device"], &args, "batch-synced").unwrap();
        assert!(waiting(&front).is_empty());
        let there = records(&front);
        assert_eq!(there.len(), 2);
        let bytes = fs::read(root(&front).join("journal").join(&there[0])).unwrap();
        let told = revoke(&front, &target, &[]);
        assert_eq!((told.exit, told.settled.len()), (0, 2), "{told:?}");
        // Version and number, and then the request ID and the digest.
        let request = &told.settled[0]["request"];
        let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        assert_eq!(request["request_id"], hex(&bytes[6..22]));
        assert_eq!(request["digest"], hex(&bytes[22..54]));
        assert!(live(&f, key).await.is_empty());
        drop(host);
        is_one_chain(&f, &grants, RevocationReason::Revoked);
    });
}

/// The first batch is lost with a restore, and the second was not sent before it. The second
/// waits for the first, so that one is sent first. If the second was given up while it
/// waited, nobody can send it again.
#[test]
fn a_batch_that_waits_for_the_one_before_it() {
    with_cli_within(LONG, async {
        for given_up in [false, true] {
            let (f, front) = founded();
            let (key, target) = device(0x8d);
            let grants = granted(&f, key, 1..4);
            let before = f.backup();
            let host = f.start();
            let args = [&target[..], "--batch"];
            let step = killed_signing(&front, &["revoke", "device"], &args, SECOND);
            assert_eq!(step.as_deref(), Ok("Sync"));
            drop(host);
            f.restore(&before);
            let host = f.start();
            let [entry] = &waiting(&front)[..] else {
                panic!()
            };
            if given_up {
                let resent = tell(&front, &["request", "resend"], &[entry]);
                assert_eq!(resent.exit, 3, "{resent:?}");
                assert_eq!(resent.last["result"]["entries"][0]["state"], "waiting");
                assert_eq!(tell(&front, &["request", "abandon"], &[entry]).exit, 0);
            }
            let told = revoke(&front, &target, &[]);
            if given_up {
                assert_eq!((told.exit, told.code()), (1, "RequestWaiting"), "{told:?}");
                assert_eq!(batches(&told), pairs(&grants, &["committed", "pending"]));
                let message = told.last["error"]["message"].as_str().unwrap();
                let cut = cut_file(&front);
                assert!(message.contains(cut.to_str().unwrap()), "{message}");
                fs::remove_file(cut).unwrap();
                let told = revoke(&front, &target, &[]);
                assert_eq!(told.exit, 0, "{told:?}");
                assert_eq!(batches(&told), pairs(&grants[2..], &["committed"]));
            } else {
                assert_eq!((told.exit, told.settled.len()), (0, 2), "{told:?}");
                assert_eq!(told.settled[1]["request"]["request_id"], entry[65..]);
                assert_eq!(batches(&told), pairs(&grants, &COMMITTED[..2]));
            }
            assert!(live(&f, key).await.is_empty());
            assert!(files(&front, "journal").is_empty());
            drop(host);
            if !given_up {
                is_one_chain(&f, &grants, RevocationReason::Revoked);
            }
        }
    });
}
