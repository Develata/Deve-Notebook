//! P7 part 6: `grant` and `revoke` through the real CLI. Every root key here is a public one
//! of the tests.
#![cfg(all(unix, feature = "owner"))]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    cli::{Untouched, at_terminal, done, refused_as, root, said},
    host::grant::signed,
    owner::{
        LONG, PASS, asks, converse, device, founded, grouped, holding, id, initialize,
        killed_signing, ledger, live, owner, rights, root_path, script, seal_root, signs, waiting,
        with_passphrase,
    },
    relay::{Fate, behind, method},
    writes::{
        Lossy, Told, commits, created, end_host, entries, files, inside, inside_to, names, tell,
        told, with_cli_within,
    },
};
use deve_app::{
    device::{DeviceKey, KeyStore},
    root_file,
    root_payload::RootPayload,
    steps,
};
use deve_ledger::parse_frame;
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Caps, Grant, OpId, Payload, ProposalScope,
    Revocation, RevocationReason, SignerKey, Target, wire::Call,
};
use serde_json::{Value, json};
use std::{
    fs,
    os::{fd::IntoRawFd, unix::fs::PermissionsExt},
    process::Stdio,
    slice::from_ref,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const YES: &str = "to go on: ";

#[test]
fn cli_child() {
    common::killed::child();
}

fn op(value: &Value) -> OpId {
    OpId(common::writes::node(value).0)
}

/// The result of a command whose own request committed.
fn committed(told: &Told) -> &Value {
    assert_eq!(told.exit, 0, "{told:?}");
    assert_eq!(told.own()["receipt"]["state"], "committed", "{told:?}");
    &told.last["result"]
}

/// The arguments of a plain grant.
fn plain<'a>(device: &'a str, author: &'a str) -> [&'a str; 8] {
    let [caps, label] = [["--caps", "text,tree"], ["--label", "laptop"]];
    let [d, a] = [["--device", device], ["--author", author]];
    [d[0], d[1], a[0], a[1], caps[0], caps[1], label[0], label[1]]
}

fn grants(f: &Fixture, device: &str, author: &str) -> OpId {
    let told = signs(f, &["grant"], &plain(device, author));
    op(&committed(&told)["op"])
}

/// A grant whose author nobody else has.
fn grants_somebody(f: &Fixture, device: &str) -> OpId {
    grants(f, device, "new:person:P")
}

/// `cli_grant_revoke`: a grant lets a device write, and its revocation does not.
#[test]
fn cli_grant_revoke() {
    with_cli_within(LONG, async {
        let (mut f, first) = founded().await;
        let other = f.base.path().join("other");
        let key = DeviceKey::open_or_create(&other).unwrap().public_key();
        let (person, target) = (first["person"].as_str().unwrap(), id(key));
        let author = format!("{person}:person:P");
        let args = [
            &plain(&target, &author)[..],
            &["--author", "new:external_editor"],
        ]
        .concat();
        let told = signs(&f, &["grant"], &args);
        let grant = op(&committed(&told)["op"]);
        assert_eq!(told.last["result"], json!({"op": id(grant)}));
        assert_eq!(told.own()["method"], "grant");
        let request = &told.last["request"];
        assert_eq!(request["creating_key"], first["device"]);
        assert_eq!(request["intent"].as_str().unwrap().len(), 32);
        assert!(entries(&f).is_empty());

        // The other device, at the same store.
        end_host(&f).await;
        let own = std::mem::replace(&mut f.device, other);
        let made = commits(&f, &["doc", "create"], &["--path", "/a"]);
        let told = signs(&f, &["revoke", "grant"], &[&id(grant)]);
        let revocation = op(&committed(&told)["op"]);
        assert_eq!(told.own()["method"], "revoke grant");
        let refused = tell(&f, &["doc", "create"], &["--path", "/b"]);
        assert_eq!((refused.exit, refused.code()), (1, "AuthorNotBound"));
        end_host(&f).await;
        f.device = own;
        commits(&f, &["doc", "create"], &["--path", "/b"]);
        assert_eq!(rights(&f, key).await, [(grant, vec![revocation])].into());
        end_host(&f).await;

        let ops = ledger(&f);
        let create = &ops[&OpId(created(&made).0)];
        assert_eq!(create.signer, key);
        assert_eq!(id(create.author), person);
        assert_eq!(id(ops[&grant].intent), request["intent"].as_str().unwrap());
        let reason = RevocationReason::Revoked;
        assert_eq!(
            ops[&revocation].payload,
            Payload::Revocation(Revocation { grant, reason })
        );
    });
}

/// `cli_grant_revoke`: a revocation takes the grants of its version, and tells of the later
/// ones.
#[test]
fn later_grants_of_a_revoked_device_are_told_of() {
    with_cli_within(LONG, async {
        let (f, _) = founded().await;
        let (key, device) = device(0x51);
        let revoke = |args: &[&str]| {
            let args = [&[&device[..]], args].concat();
            signs(&f, &["revoke", "device"], &args)
        };
        let nothing = json!([]);
        let none = revoke(&[]);
        assert_eq!((none.exit, none.settled.len()), (0, 0), "{none:?}");
        assert_eq!(none.last["result"]["batches"], nothing);
        assert!(none.last.get("request").is_none());

        let [a, b, c] = [(); 3].map(|()| grants_somebody(&f, &device));
        let at = format!("heads:{}", id(b));
        let result = committed(&revoke(&["--at", &at])).clone();
        let mut covered = [a, b].map(id);
        covered.sort();
        let expected = json!({
            "cut": [id(b)],
            "batches": [{"grants": covered, "state": "committed"}],
            "outside": [id(c)],
            "journal": [],
        });
        assert_eq!(result, expected);
        assert_eq!(live(&f, key).await, [c]);

        committed(&revoke(&["--reason", "lease_expired"]));
        assert_eq!(live(&f, key).await, []);

        // What people are told.
        let (_, device) = common::owner::device(0x50);
        let [x, y] = [(); 2].map(|()| grants_somebody(&f, &device));
        let at = format!("heads:{}", id(x));
        let mut command = owner(&f, &["revoke", "device"], &[&device, "--at", &at]);
        with_passphrase(&mut command);
        let people = done(command);
        assert!(people.contains("1 of 1 grants of the device are revoked"));
        let way = format!("`deve revoke grant {}`", id(y));
        assert!(
            people.contains("warning") && people.contains(&way),
            "{people}"
        );
        for said in ["1 of 1 grants of the device are", "had no grant to revoke"] {
            let mut command = owner(&f, &["revoke", "device"], &[&device]);
            with_passphrase(&mut command);
            let people = done(command);
            assert!(people.contains(said), "{people}");
            assert!(!people.contains("warning"), "{people}");
        }
        end_host(&f).await;

        let ops = ledger(&f);
        let mut revocations: Vec<_> = ops
            .iter()
            .filter_map(|(id, op)| match &op.payload {
                Payload::Revocation(signed) if ![x, y].contains(&signed.grant) => {
                    Some((signed.grant, signed.reason, op, *id))
                }
                _ => None,
            })
            .collect();
        revocations.sort_by_key(|(grant, ..)| *grant);
        assert_eq!(revocations.len(), 3);
        for (grant, reason, ..) in &revocations {
            let of_c = *grant == c;
            assert_eq!(*reason == RevocationReason::LeaseExpired, of_c);
        }
        // The two of one entry are a chain on its cut, with one intent.
        let two: Vec<_> = revocations.iter().filter(|r| r.0 != c).collect();
        assert_eq!(two[0].2.intent, two[1].2.intent);
        assert_eq!(two[0].2.parents, [b].into());
        assert_eq!(two[1].2.parents, [two[0].3].into());
    });
}

/// What a grant says is what is signed, and nothing else.
#[test]
fn a_grant_is_signed_as_it_was_said() {
    with_cli_within(LONG, async {
        let (f, first) = founded().await;
        let (key, device) = device(0x52);
        let actor = |n: u8| ActorId([n; 32]);
        let entry = |actor, kind, label: &str| AuthorEntry {
            actor,
            kind,
            label: label.to_owned(),
        };
        let [one, two] = [1, 2].map(|n| id(BranchId([n; 16])));
        let branches = format!("{two},{one}");
        let (low, high) = (id(actor(4)), id(actor(9)));
        let everyone = [
            format!("{high}:person:P:q"),
            format!("{low}:external_editor"),
            "new:plugin:X".to_owned(),
        ];
        let everyone: Vec<_> = everyone
            .iter()
            .flat_map(|author| ["--author", author])
            .collect();
        let person = ["--author", &format!("{high}:person:P")[..]].map(str::to_owned);
        let person: Vec<_> = person.iter().map(String::as_str).collect();
        let grant = |caps, label: &str| Grant {
            grantee: key,
            authors: vec![entry(actor(9), ActorKind::Person, "P")],
            main: true,
            proposals: ProposalScope::Any,
            caps: Caps(caps),
            lease_term: 0,
            enrolment: None,
            label: label.to_owned(),
        };
        let lists = ProposalScope::List([1, 2].map(|n| BranchId([n; 16])).into());
        let all = "text,tree,undo_own,undo_any,anchor";
        let cases = [
            (
                [&person[..], &["--caps", "text", "--label", "L"]].concat(),
                grant(Caps::TEXT, "L"),
            ),
            (
                [&person[..], &["--caps", all, "--label", "é", "--no-main"]].concat(),
                Grant {
                    main: false,
                    ..grant(Caps::ALL_V1, "é")
                },
            ),
            (
                [
                    &everyone[..],
                    &["--caps", "undo_own,anchor", "--label", "M"],
                    &["--proposals", &branches, "--lease", "86400"],
                ]
                .concat(),
                Grant {
                    authors: vec![
                        entry(actor(4), ActorKind::ExternalEditor, "M"),
                        entry(actor(9), ActorKind::Person, "P:q"),
                    ],
                    proposals: lists,
                    lease_term: 86400,
                    ..grant(Caps::UNDO_OWN | Caps::ANCHOR, "M")
                },
            ),
        ];
        let mut signed = Vec::new();
        let began = now();
        for (args, expected) in cases {
            let args = [&["--device", &device][..], &args].concat();
            let told = signs(&f, &["grant"], &args);
            signed.push((op(&committed(&told)["op"]), expected));
        }
        end_host(&f).await;
        let ops = ledger(&f);
        assert_eq!(ops.len(), 1 + signed.len());
        let mut before = op(&first["grant"]);
        for (n, (grant, expected)) in signed.into_iter().enumerate() {
            let op = &ops[&grant];
            let Payload::Grant(mut found) = op.payload.clone() else {
                panic!()
            };
            if n == 2 {
                assert!(found.authors.is_sorted_by_key(|author| author.actor));
                let drawn = |author: &AuthorEntry| author.kind == ActorKind::Plugin;
                let drawn: Vec<_> = found.authors.extract_if(.., |a| drawn(a)).collect();
                assert_eq!((drawn.len(), &drawn[0].label[..]), (1, "X"));
                assert!(!expected.authors.iter().any(|a| a.actor == drawn[0].actor));
                assert_ne!(drawn[0].actor, ActorId::ROOT);
                // The moment at which it ends (D46).
                let lease = began + expected.lease_term..=now() + expected.lease_term;
                assert!(lease.contains(&found.lease_term), "{found:?}");
                found.lease_term = expected.lease_term;
            }
            assert_eq!(found, expected);
            assert_eq!((op.author, op.target), (ActorId::ROOT, Target::Repository));
            assert_eq!(op.parents, [before].into(), "on the newest grant");
            before = grant;
        }
    });
}

/// The clock as a grant names a moment.
fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap().as_secs()
}

/// D46: a lease is given as a duration, and holds from now on until it is over. A command
/// that is run again after a kill finds its entry, though the lease would end later now.
#[test]
fn a_lease_holds_until_it_is_over() {
    with_cli_within(LONG, async {
        let (mut f, _) = founded().await;
        let other = f.base.path().join("other");
        let key = DeviceKey::open_or_create(&other).unwrap().public_key();
        let target = id(key);
        let leased = |seconds: &'static str| {
            let args = plain(&target, "new:person:P");
            [&args[..], &["--lease", seconds]].concat()
        };
        committed(&signs(&f, &["grant"], &leased("10")));
        let given = Instant::now();
        end_host(&f).await;
        let own = std::mem::replace(&mut f.device, other);
        commits(&f, &["doc", "create"], &["--path", "/a"]);
        std::thread::sleep(Duration::from_secs(11).saturating_sub(given.elapsed()));
        let late = tell(&f, &["doc", "create"], &["--path", "/b"]);
        assert_eq!(late.exit, 1, "{late:?}");
        assert!(late.last.to_string().contains("LeaseExpired"), "{late:?}");
        end_host(&f).await;
        f.device = own;

        // People see the end, and one that no number has is refused.
        let long = leased("86400");
        let command = owner(&f, &["grant"], &long);
        let ((exit, ..), shown) = converse(command, script([(YES, "no".to_owned())]));
        assert_eq!(exit, 1);
        let mut lines = shown.lines();
        let end = lines.find_map(|line| line.trim().strip_prefix("Until "));
        let (end, rest) = end.expect(&shown).split_once(' ').unwrap();
        assert!(end.starts_with("20") && end.ends_with('Z'), "{shown}");
        assert_eq!(rest, "by the clock of the host, or until it is revoked");
        let told = signs(&f, &["grant"], &leased("18446744073709551615"));
        assert_eq!((told.exit, told.code()), (2, "Usage"), "{told:?}");
        assert_eq!(rights(&f, key).await.len(), 1);

        for step in ["Sync", "Give(Committed)"] {
            let before = rights(&f, key).await.len();
            let killed = killed_signing(&f, &["grant"], &long, step);
            assert_eq!(killed.as_deref(), Ok(step));
            let second = now();
            while now() == second {
                std::thread::sleep(Duration::from_millis(20));
            }
            let again = signs(&f, &["grant"], &long);
            assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
            assert_eq!(rights(&f, key).await.len(), before + 1, "{step}");
            assert!(entries(&f).is_empty());
        }
        end_host(&f).await;
    });
}

/// D147 (4): a program is told of a grant after which its device has no default author, and
/// of no other one.
#[test]
fn a_program_is_told_what_a_grant_takes_away() {
    with_cli_within(LONG, async {
        let (f, _) = founded().await;
        let _host = f.start();
        let (_, target) = device(0x55);
        for (author, takes) in [
            ("new:person:Q", false),
            ("new:external_editor", false),
            ("new:agent:R", true),
            // It has none any more.
            ("new:person:S", false),
        ] {
            let told = signs(&f, &["grant"], &plain(&target, author));
            let result = committed(&told);
            let grant = &result["op"];
            let expected = match takes {
                true => json!({"takes_default_author": true, "op": grant}),
                false => json!({"op": grant}),
            };
            assert_eq!(result, &expected, "{author}");
        }
    });
}

/// The same of a grant that an earlier command left: it is judged by what was signed then,
/// whether the host has it already, and also after its lease.
#[test]
fn a_recovered_grant_says_what_it_takes_away() {
    with_cli_within(LONG, async {
        let (f, _) = founded().await;
        let _host = f.start();
        for (n, step) in [(0x5c, "Sync"), (0x5d, "Give(Committed)")] {
            let (key, target) = device(n);
            committed(&signs(&f, &["grant"], &plain(&target, "new:person:P")));
            for (author, takes) in [("new:external_editor", false), ("new:agent:R", true)] {
                let args = [&plain(&target, author)[..], &["--lease", "1"]].concat();
                let killed = killed_signing(&f, &["grant"], &args, step);
                assert_eq!(killed.as_deref(), Ok(step));
                std::thread::sleep(Duration::from_millis(2100));
                let again = signs(&f, &["grant"], &args);
                assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
                let said = again.earlier().get("takes_default_author");
                assert_eq!(said, takes.then_some(&json!(true)), "{step} {author}");
                assert_eq!(again.earlier()["revoked"], false);
            }
            assert_eq!(rights(&f, key).await.len(), 3);
        }

        // People get a line of it.
        let (_, target) = device(0x5e);
        committed(&signs(&f, &["grant"], &plain(&target, "new:person:P")));
        let args = plain(&target, "new:agent:R");
        killed_signing(&f, &["grant"], &args, "Sync").unwrap();
        let mut command = owner(&f, &["grant"], &args);
        with_passphrase(&mut command);
        let ((exit, out, err), _) = converse(command, script([]));
        assert_eq!(exit, 1);
        let line = "The device has no author of its own after this grant";
        assert!(format!("{out}{err}").contains(line), "{out}{err}");
    });
}

/// Another grant for the device commits after the user said yes. The question was answered
/// for a grant that took nothing away, so it is asked again.
#[test]
fn a_yes_holds_for_what_it_was_shown() {
    with_cli_within(LONG, async {
        for (word, n) in [("yes", 0x59), ("no", 0x5a)] {
            let (f, _) = founded().await;
            let f = Arc::new(f);
            let _host = f.start();
            let (key, target) = device(n);
            let command = owner(&f, &["grant"], &plain(&target, "new:person:P"));
            let mut answers = script([
                (YES, "yes".to_owned()),
                (asks::OLD, PASS.to_owned()),
                (YES, word.to_owned()),
            ]);
            let (there, to) = (f.clone(), target.clone());
            let ((exit, out, err), shown) = converse(command, move |shown| {
                let answer = answers(shown)?;
                if answer.starts_with(PASS) {
                    grants_somebody(&there, &to);
                }
                Some(answer)
            });
            assert_eq!(exit, i32::from(word == "no"), "{shown}{out}{err}");
            const WARNING: &str = "The device has no author of its own after this grant";
            let (first, second) = shown.split_once(asks::OLD).unwrap();
            assert!(!first.contains(WARNING), "{shown}");
            assert!(second.contains(WARNING), "{shown}");
            let count = rights(&f, key).await.len();
            assert_eq!(count, 1 + usize::from(word == "yes"));
            assert!(entries(&f).is_empty());
        }
    });
}

/// S2 §6.2, "The final check", for a revocation whose reply was lost: the next run gives its
/// result and stops, and looks for what the device has left all the same.
#[test]
fn a_recovered_revocation_has_its_final_check() {
    with_cli_within(LONG, async {
        let (f, _) = founded().await;
        let host = f.start();
        let (key, target) = device(0x5b);
        for (later, batch) in [(false, false), (true, false), (false, true), (true, true)] {
            grants_somebody(&f, &target);
            let words = ["revoke", "device"];
            killed_signing(&f, &words, &[&target], "Give(Committed)").unwrap();
            assert!(live(&f, key).await.is_empty());
            let after = later.then(|| grants_somebody(&f, &target));
            // `--batch` finds it too, since there is no cut to go on with.
            let mut args = vec![&target[..]];
            args.extend(batch.then_some("--batch"));
            let again = signs(&f, &words, &args);
            assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
            assert_eq!(again.settled[0]["recovered"], true);
            assert!(again.last.get("request").is_none(), "nothing new was sent");
            let left: Vec<_> = after.into_iter().collect();
            let expected =
                json!({"outside": left.iter().map(id).collect::<Vec<_>>(), "journal": []});
            assert_eq!(again.last["result"], expected);
            assert_eq!(live(&f, key).await, left);
        }

        // People get the same, and so they do of a check that could not be made.
        killed_signing(&f, &["revoke", "device"], &[&target], "Give(Committed)").unwrap();
        let after = grants_somebody(&f, &target);
        let mut command = owner(&f, &["revoke", "device"], &[&target]);
        with_passphrase(&mut command);
        let ended = command.output().unwrap();
        let said = String::from_utf8([ended.stdout, ended.stderr].concat()).unwrap();
        assert!(said.contains("RecoveredPending"), "{said}");
        assert!(said.contains(&format!("`deve revoke grant {}`", id(after))));
        drop(host);
    });
}

/// S2 §6.2, "The final check": the store goes back to before the revocation once that has
/// its receipt. The grant is live then, so nobody may take the command for a success.
#[test]
fn a_revocation_that_the_store_lost_is_told_of() {
    with_cli_within(LONG, async {
        for (n, (batch, json, step)) in [
            (false, true, "SyncGone(Some(Committed))"),
            (true, true, "cut-gone"),
            (false, false, "SyncGone(Some(Committed))"),
        ]
        .into_iter()
        .enumerate()
        {
            let (f, _) = founded().await;
            let f = Arc::new(f);
            let (key, target) = device(0x78 + n as u8);
            let grant = grants_somebody(&f, &target);
            end_host(&f).await;
            let before = f.backup();
            let mut args = vec![&target[..]];
            args.extend(batch.then_some("--batch"));
            let passphrase = holding(PASS).into_raw_fd().to_string();
            let mut line = owner(&f, &["revoke", "device"], &args);
            line.args(["--passphrase-fd", &passphrase]);
            line.args(json.then_some("--json"));
            let there = f.clone();
            let made = inside(&line, move |at| {
                if at == step {
                    // The command's own thread runs its client.
                    let host = there.clone();
                    let ended = std::thread::spawn(move || {
                        let mut runtime = tokio::runtime::Builder::new_current_thread();
                        let runtime = runtime.enable_all().build().unwrap();
                        runtime.block_on(end_host(&host));
                    });
                    ended.join().unwrap();
                    there.restore(&before);
                }
            });
            let (exit, out) = made.join().unwrap();
            assert_eq!(exit, 1, "{out}");
            assert_eq!(live(&f, key).await, [grant]);
            if json {
                let told = common::writes::heard(exit, &out);
                assert_eq!(told.code(), "RevocationLost", "{told:?}");
                assert_eq!(told.own()["receipt"]["state"], "committed");
                let result = &told.last["result"];
                assert_eq!(result["live_again"], json!([id(grant)]));
                assert_eq!(result["outside"], json!([]));
            } else {
                assert!(out.contains("0 of 1 grants of the device are revoked"));
                let said = format!("the grant {} is live again", id(grant));
                assert!(out.contains(&said), "{out}");
            }
            let again = signs(&f, &["revoke", "device"], &args);
            assert!(committed(&again).get("live_again").is_none(), "{again:?}");
            assert!(live(&f, key).await.is_empty());
            end_host(&f).await;
        }
    });
}

/// `cli_external_editor`: a repository whose first grant names the person alone gets an
/// editor, and stays the person's. A grant that takes the author away says so before.
#[test]
fn a_person_is_shown_what_a_grant_does() {
    with_cli_within(LONG, async {
        let (f, first) = founded().await;
        let host = f.start();
        let own = first["device"].as_str().unwrap();
        let person = format!("{}:person:P", first["person"].as_str().unwrap());
        let (_, other) = device(0x53);
        const WARNING: &str = "The device has no author of its own after this grant";
        let answers = |yes: &str| script([(YES, yes.to_owned()), (asks::OLD, PASS.to_owned())]);
        // Whose grant, for whom, and whether it is warned of.
        for (device, author, warned) in [
            (own, "new:external_editor", false),
            (own, &person, false),
            (&other, "new:person:Q", false),
            (&other, "new:agent:R", true),
            // It has none any more.
            (&other, "new:person:S", false),
            (own, "new:person:T", true),
        ] {
            let command = || owner(&f, &["grant"], &plain(device, author));
            let before = rights(&f, SignerKey(op(&json!(device)).0)).await;
            let ((exit, out, err), shown) = converse(command(), answers("no"));
            assert_eq!((exit, &out[..]), (1, ""), "{shown}");
            assert!(err.contains("NeedsConfirmation"), "{err}");
            assert_eq!(shown.contains(WARNING), warned, "{author}: {shown}");
            assert!(shown.contains(&grouped(device)), "{shown}");
            assert!(shown.contains("\"laptop\"") && shown.contains("text, tree"));
            assert!(!shown.contains("undo_own"), "{shown}");
            let after = rights(&f, SignerKey(op(&json!(device)).0)).await;
            assert_eq!(before, after, "{author}");
            assert!(entries(&f).is_empty());

            let ((exit, out, err), shown) = converse(command(), answers("yes"));
            assert_eq!((exit, &err[..]), (0, ""), "{shown}");
            let grant = out.lines().find_map(|line| line.strip_prefix("op "));
            let grant = op(&json!(grant.unwrap()));
            // The author with its kind, drawn before the question.
            let (kind, label) = author
                .split_once(':')
                .unwrap()
                .1
                .split_once(':')
                .unwrap_or(("external_editor", "laptop"));
            let said = shown
                .lines()
                .find(|line| line.contains(&format!(" {kind} ")));
            let said = said.unwrap_or_else(|| panic!("{shown}")).trim();
            let (actor, rest) = said.split_once(' ').unwrap();
            assert_eq!(rest, format!("{kind} \"{label}\""));
            let rows = common::cli::listed(common::cli::ask(&f, &["identity", "grants"], &[]));
            let rows = rows
                .iter()
                .flat_map(|page| page["rows"].as_array().unwrap());
            let row = rows
                .into_iter()
                .find(|row| row["op_id"] == json!(id(grant)));
            let row = &row.unwrap()["payload"];
            assert!(row.to_string().contains(actor), "{row}");
        }
        // The last one was for the host's own key.
        let lost = tell(&f, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((lost.exit, lost.code()), (1, "AuthorNotBound"));
        drop(host);
    });
}

/// `cli_external_editor`: what `init` made, and what one more editor changes.
#[test]
fn an_editor_leaves_the_commands_to_the_person() {
    with_cli_within(LONG, async {
        for alone in [false, true] {
            let mut f = Fixture::empty();
            let person;
            if alone {
                // The first grant of a repository from before D121.
                f = Fixture::initialized();
                common::cli::configure(&f, &f.store, &f.repo.0);
                seal_root(&f);
                person = id(common::host::grant::AUTHOR);
            } else {
                seal_root(&f);
                let first = initialize(&f, &[]).last["result"].clone();
                person = first["person"].as_str().unwrap().to_owned();
                assert_ne!(first["external_editor"], first["person"]);
            }
            let own = id(f.key());
            grants(&f, &own, "new:external_editor");
            let made = commits(&f, &["doc", "create"], &["--path", "/a"]);
            end_host(&f).await;
            let ops = ledger(&f);
            assert_eq!(id(ops[&OpId(created(&made).0)].author), person);
        }
    });
}

/// Each refusal has its code. Nothing is signed then, and no host is asked for what can be
/// known without one.
#[test]
fn what_cannot_be_signed() {
    with_cli_within(LONG, async {
        let (f, first) = founded().await;
        let first = first["grant"].as_str().unwrap();
        let (_, device) = device(0x54);
        let plain = plain(&device, "new:person:P");
        let before = ledger(&f);

        // Nobody to ask, and a root file where the host can read it.
        let silent = Untouched::new(&f);
        let quiet = |words: &[&str], args: &[&str]| {
            let mut command = owner(&f, words, args);
            at_terminal(&mut command, None);
            command
        };
        let revoke = ["revoke", "device"];
        for (words, args, passphrase, code) in [
            (&["grant"][..], &plain[..], true, "NeedsConfirmation"),
            (&["grant"], &plain, false, "TerminalRequired"),
            (&revoke, &[&device], false, "TerminalRequired"),
        ] {
            let mut command = quiet(words, args);
            if passphrase {
                with_passphrase(&mut command);
            }
            refused_as(command, &words.join(" "), code);
        }
        let mut inside = common::cli::in_places(&f, &root(&f), &revoke, &[&device]);
        inside.arg("--store").arg(&f.store);
        inside.arg("--root").arg(f.store.join("root.age"));
        with_passphrase(&mut inside);
        assert_eq!(told(inside).code(), "KeyPathRefused");
        silent.check();
        drop(silent);
        fs::remove_file(f.socket()).unwrap();

        // What the root file, the version or the store has against it.
        let mut wrong = owner(&f, &["revoke", "grant"], &[first]);
        common::owner::inherits(&mut wrong, 100, holding("another\n"));
        wrong.args(["--passphrase-fd", "100"]);
        assert_eq!(told(wrong).code(), "RootWrongPassphraseOrDamaged");
        let nobody = "ab".repeat(32);
        let unknown = format!("heads:{nobody}");
        let no_ref = format!("ref:{}", "ab".repeat(16));
        for (words, args, code) in [
            (
                &["revoke", "grant"][..],
                &[&nobody[..]][..],
                "NotAGrantAtCut",
            ),
            (
                &["revoke", "grant"],
                &[first, "--at", &unknown],
                "UnknownBase",
            ),
            (&revoke, &[&device, "--at", &unknown], "UnknownBase"),
            (
                &revoke,
                &[&device, "--at", &unknown, "--batch"],
                "UnknownBase",
            ),
            (
                &["grant"],
                &[&plain[..], &["--at", &no_ref]].concat(),
                "FrontierRefExpired",
            ),
        ] {
            let told = signs(&f, words, args);
            assert_eq!((told.exit, told.code()), (1, code), "{args:?}: {told:?}");
            assert!(told.settled.is_empty(), "{told:?}");
        }
        let good = fs::read(root_path(&f)).unwrap();
        fs::remove_file(root_path(&f)).unwrap();
        let another = RootPayload::from_seed(&[8; 32], [2; 16]);
        let pass = PASS.to_owned().into();
        root_file::seal(&root_path(&f), &another.encode(), pass).unwrap();
        let foreign = signs(&f, &["revoke", "grant"], &[first]);
        assert_eq!((foreign.exit, foreign.code()), (1, "RootPinMismatch"));
        fs::write(root_path(&f), good).unwrap();

        assert!(files(&f, "journal").is_empty());
        assert!(files(&f, "drafts").is_empty());
        end_host(&f).await;
        assert_eq!(ledger(&f), before);
        // It was the file: the same command is good with the right one.
        committed(&signs(&f, &["revoke", "grant"], &[first]));
        end_host(&f).await;
    });
}

/// Without `--batch` it is one request or none.
#[test]
fn a_revocation_that_does_not_fit_one_request() {
    with_cli_within(LONG, async {
        let mut f = Fixture::empty();
        f.create(Default::default());
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        seal_root(&front);
        let host = f.start();
        assert_eq!(initialize(&front, &[]).exit, 0);
        let (key, device) = device(0x55);
        for _ in 0..3 {
            grants_somebody(&front, &device);
        }
        seen.limit_requests(39 + 2 * 278);
        let told = signs(&front, &["revoke", "device"], &[&device]);
        assert_eq!((told.exit, told.code()), (1, "RevocationTooLarge"));
        let detail = json!({"bytes": "873", "limit": "595", "grants": "3", "hint": "--batch"});
        assert_eq!(told.last["error"]["detail"], detail, "{told:?}");
        assert!(told.settled.is_empty() && entries(&front).is_empty());
        assert_eq!(live(&f, key).await.len(), 3);
        drop(host);
    });
}

/// `cli_revocation_draft`: at 32,763 governance heads no operation of the root key fits its
/// limit. Nothing is signed or sent, and the inputs are in a draft.
#[test]
#[ignore = "32,763 signed grants: a heavy test, for a release build"]
fn cli_revocation_draft() {
    with_cli_within(LONG, async {
        const HEADS: u32 = 32_763;
        let (f, _) = founded().await;
        let (key, target) = device(0x59);
        let first = *ledger(&f).keys().next().unwrap();
        // One entry holds this many grants, and one takes them all.
        let frames: Vec<_> = (0..HEADS)
            .map(|n| {
                let mut op = common::host::grant::grant_op(f.repo, key, 0, [first].into());
                op.intent.0[..4].copy_from_slice(&n.to_be_bytes());
                signed(&op)
            })
            .collect();
        let grants: Vec<OpId> = frames
            .iter()
            .map(|frame| deve_ledger::op_id(parse_frame(frame).unwrap().body))
            .collect();
        common::owner::commit(
            &f,
            [1; 16],
            &frames.iter().map(Vec::as_slice).collect::<Vec<_>>(),
        );
        let host = f.start();
        let grant = plain(&target, "new:person:P");
        let (one, reason) = (id(grants[0]), ["--reason", "lease_expired"]);
        for (words, args, named) in [
            (&["grant"][..], &grant[..], ("grant", None)),
            (
                &["revoke", "grant"],
                &[&[&one[..]][..], &reason].concat(),
                ("revoke_grant", Some(&one)),
            ),
            (
                &["revoke", "device"],
                &[&[&target[..]][..], &reason].concat(),
                ("revoke_device", Some(&target)),
            ),
            (
                &["revoke", "device"],
                &[&[&target[..], "--batch"][..], &reason].concat(),
                ("revoke_device", Some(&target)),
            ),
        ] {
            let told = signs(&f, words, args);
            assert_eq!((told.exit, told.code()), (1, "BaseNotRepresentable"));
            assert!(told.settled.is_empty() && told.last.get("request").is_none());
            let path = told.last["result"]["draft"].as_str().unwrap();
            let draft: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(draft["cut"].as_array().unwrap().len(), HEADS as usize);
            match named {
                (member, Some(value)) => {
                    assert_eq!(draft[member], **value);
                    assert_eq!(draft["reason"], "lease_expired");
                }
                (member, None) => assert_eq!(draft[member]["grantee"], target),
            }
            assert!(files(&f, "journal").is_empty());
        }
        assert_eq!(files(&f, "drafts").len(), 4);
        drop(host);
        assert_eq!(
            ledger(&f).len(),
            1 + HEADS as usize,
            "nothing was committed"
        );
    });
}

/// Every command of the root key, killed after each of its steps. The next run finishes it,
/// and there is one effect.
#[test]
fn a_killed_signature_takes_effect_once() {
    with_cli_within(LONG, async {
        let (f, _) = founded().await;
        let host = f.start();
        for (n, command) in ["grant", "revoke grant", "revoke device"]
            .into_iter()
            .enumerate()
        {
            let words: Vec<_> = command.split(' ').collect();
            let mut steps = Vec::new();
            for stop in 1.. {
                assert!(stop < 30, "{steps:?}");
                let (key, target) = device(100 + 30 * n as u8 + stop);
                let granted = (command != "grant").then(|| grants_somebody(&f, &target));
                let target = match command {
                    "revoke grant" => id(granted.unwrap()),
                    _ => target,
                };
                let args = match command {
                    "grant" => plain(&target, "new:person:P").to_vec(),
                    _ => vec![&target[..]],
                };
                let killed = killed_signing(&f, &words, &args, stop);
                // How often it has happened.
                let count = async || {
                    let rights = rights(&f, key).await;
                    assert!(rights.len() <= 1, "{rights:?}");
                    let row = rights.values().next().map(Vec::len);
                    match command {
                        "grant" => rights.len(),
                        _ => row.unwrap(),
                    }
                };
                let step = match killed {
                    Ok(step) => step,
                    Err(exit) => {
                        assert_eq!((exit, count().await), (0, 1));
                        break;
                    }
                };
                steps.push(step.clone());
                let there = !waiting(&f).is_empty();
                assert_eq!(
                    count().await,
                    usize::from(steps.len() > 3),
                    "{command} {step}"
                );

                if !there && steps.len() > 1 {
                    // It gave its result first, so the same words are a new action.
                    let out = fs::read_to_string(f.base.path().join("out")).unwrap();
                    assert!(out.contains("\"settled\""), "{command} {step}: {out}");
                    assert!(files(&f, "journal").is_empty(), "{step}");
                    continue;
                }
                let again = signs(&f, &words, &args);
                assert_eq!(count().await, 1, "{command} {step}");
                match (there, command) {
                    (true, _) => {
                        assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
                        let settled = again.earlier();
                        assert_eq!(settled["method"], command);
                        assert_eq!(settled["receipt"]["state"], "committed");
                        // Only a grant that others can have revoked says so.
                        let revoked = settled.get("revoked");
                        assert_eq!(revoked, (command == "grant").then_some(&json!(false)));
                    }
                    (false, _) => assert_eq!(again.exit, 0, "{again:?}"),
                }
                assert!(files(&f, "journal").is_empty(), "{step}");
            }
            let mut expected = vec!["temp-synced", "Link", "Sync", "Send"];
            expected.extend([
                "Give(Committed)",
                "Unlink(Some(Committed))",
                "SyncGone(Some(Committed))",
            ]);
            assert_eq!(steps, expected, "{command}");
        }
        drop(host);
    });
}

/// The disk of the journal fails from one step on. Nothing is sent that a power loss could
/// take away, and the next run finishes what was begun.
#[test]
fn a_disk_that_fails_under_a_grant() {
    with_cli_within(LONG, async {
        let (f, _) = founded().await;
        let host = f.start();
        let journal = root(&f).join("journal");
        for (n, (step, exit, sent)) in [
            // The directory is gone before the entry has its name in it.
            ("temp-synced", 1, false),
            ("Link", 3, false),
            // The result is given, and the entry cannot be removed.
            ("Sync", 3, true),
            ("Send", 3, true),
            ("Give(Committed)", 3, true),
            ("Unlink(Some(Committed))", 0, true),
        ]
        .into_iter()
        .enumerate()
        {
            let (key, target) = device(0x60 + n as u8);
            let args = plain(&target, "new:person:P");
            let passphrase = holding(PASS).into_raw_fd().to_string();
            let mut line = owner(&f, &["grant"], &args);
            line.args(["--json", "--passphrase-fd", &passphrase]);
            let disk = journal.clone();
            let made = inside(&line, move |at| {
                if at == step {
                    steps::break_syncs(&disk);
                }
            });
            let (ended, out) = made.join().unwrap();
            assert_eq!(ended, exit, "{step}: {out}");
            assert_eq!(out.contains("\"settled\""), sent, "{step}: {out}");
            assert_eq!(live(&f, key).await.len(), usize::from(sent), "{step}");
            assert!(out.contains("StateIo"), "{step}: {out}");
            if exit != 0 {
                let there = waiting(&f).len();
                assert_eq!(there, usize::from(exit == 3), "{step}");
                let again = signs(&f, &["grant"], &args);
                assert_eq!(again.exit, there as i32, "{step}: {again:?}");
                assert_eq!(again.settled[0]["recovered"], there == 1, "{step}");
            }
            assert_eq!(live(&f, key).await.len(), 1, "{step}");
            assert!(files(&f, "journal").is_empty(), "{step}");
        }
        drop(host);
    });
}

/// The result cannot be written: the entry stays, and the next run gives it.
#[test]
fn a_grant_whose_result_nobody_gets() {
    with_cli_within(LONG, async {
        let (f, _) = founded().await;
        let (key, target) = device(0x56);
        let args = plain(&target, "new:person:P");
        let passphrase = holding(PASS).into_raw_fd().to_string();
        let mut line = owner(&f, &["grant"], &args);
        line.args(["--json", "--passphrase-fd", &passphrase]);
        let (exit, out) = inside_to(&line, 0, |_| {}).join().unwrap();
        assert_eq!((exit, &out[..]), (3, ""));
        assert_eq!(entries(&f).len(), 1);
        let again = signs(&f, &["grant"], &args);
        assert_eq!(again.code(), "RecoveredPending");
        let [grant] = live(&f, key).await[..] else {
            panic!()
        };
        assert_eq!(again.earlier()["receipt"]["ops"][0]["op"], id(grant));
        end_host(&f).await;
    });
}

/// Two processes at once are two commands. Each has its own request, and each request its one
/// effect. Two revocations leave nothing.
#[test]
fn two_signatures_at_once() {
    with_cli_within(LONG, async {
        let (f, _) = founded().await;
        let host = f.start();
        let (key, target) = device(0x57);
        let both = |words: &[&str], args: &[&str]| {
            let start = || {
                let mut command = owner(&f, words, args);
                with_passphrase(&mut command);
                command.arg("--json").stdout(Stdio::piped());
                command.spawn().unwrap()
            };
            [start(), start()].map(|child| {
                let out = child.wait_with_output().unwrap();
                let out = String::from_utf8(out.stdout).unwrap();
                common::writes::heard(0, &out)
            })
        };
        let grants = both(&["grant"], &plain(&target, "new:person:P"));
        let mut signed = grants.map(|told| op(&committed(&told)["op"]));
        signed.sort();
        assert_eq!(live(&f, key).await, signed);
        assert_ne!(signed[0], signed[1]);

        let revoked = both(&["revoke", "device"], &[&target]);
        for told in &revoked {
            assert_eq!(told.last["result"]["outside"], json!([]), "{told:?}");
            assert_eq!(told.last["result"]["journal"], json!([]), "{told:?}");
        }
        assert!(live(&f, key).await.is_empty());
        let made: usize = revoked.iter().map(|told| told.settled.len()).sum();
        let of_each = rights(&f, key).await;
        assert!(of_each.values().all(|by| by.len() == made), "{of_each:?}");
        assert!(files(&f, "journal").is_empty());
        drop(host);
    });
}

/// No lock is held while the user types, so by then another command can have left an entry of
/// the same action. It is settled, and nothing is signed a second time. That holds for each
/// wait: the one for the key, and the one for a yes that is asked for again after it.
#[test]
fn an_entry_made_while_the_user_is_asked_is_found() {
    with_cli_within(LONG, async {
        for (again, n) in [(false, 0x5f), (true, 0x60)] {
            let (f, _) = founded().await;
            let f = Arc::new(f);
            let _host = f.start();
            let (key, target) = device(n);
            let args = plain(&target, "new:person:P");
            killed_signing(&f, &["grant"], &args, "Sync").unwrap();
            let [entry] = &files(&f, "journal")[..] else {
                panic!("one entry")
            };
            let (path, away) = (
                root(&f).join("journal").join(entry),
                f.base.path().join(entry),
            );
            fs::rename(&path, &away).unwrap();
            let mut answers = script([
                (YES, "yes".to_owned()),
                (asks::OLD, PASS.to_owned()),
                (YES, "yes".to_owned()),
            ]);
            let (there, to, mut given) = (f.clone(), target.clone(), 0);
            let ((exit, out, err), shown) = converse(owner(&f, &["grant"], &args), move |shown| {
                let answer = answers(shown)?;
                given += 1;
                match (given, again) {
                    // Now the grant would take the author away, so it is asked about again.
                    (2, true) => drop(grants_somebody(&there, &to)),
                    (2, false) | (3, true) => fs::rename(&away, &path).unwrap(),
                    _ => {}
                }
                Some(answer)
            });
            assert_eq!(exit, 1, "{shown}{out}{err}");
            assert!(err.contains("RecoveredPending"), "{err}");
            assert_eq!(rights(&f, key).await.len(), 1 + usize::from(again));
            assert!(entries(&f).is_empty());
        }
    });
}

/// `cli_revoke_unsent_grant`: a grant that nobody sent is settled and revoked by one
/// command, and never gives the device its rights back.
#[test]
fn cli_revoke_unsent_grant() {
    with_cli_within(LONG, async {
        let (f, _) = founded().await;
        let host = f.start();
        for batch in [false, true] {
            let (key, target) = device(0x58 + u8::from(batch));
            let args = plain(&target, "new:person:P");
            let step = killed_signing(&f, &["grant"], &args, "Sync");
            assert_eq!(step.as_deref(), Ok("Sync"));
            let left = entries(&f);
            assert_eq!((left.len(), live(&f, key).await.len()), (1, 0));

            let revoke = [&[&target[..]][..], if batch { &["--batch"] } else { &[] }].concat();
            let told = signs(&f, &["revoke", "device"], &revoke);
            assert_eq!((told.exit, told.settled.len()), (0, 2), "{told:?}");
            let [granted, revoked] = &told.settled[..] else {
                panic!()
            };
            assert_eq!(
                (&granted["method"], &granted["recovered"]),
                (&json!("grant"), &json!(true))
            );
            assert_eq!(revoked["request"], told.last["request"]);
            let grant = op(&granted["receipt"]["ops"][0]["op"]);
            let result = &told.last["result"];
            let batches = json!([{"grants": [id(grant)], "state": "committed"}]);
            assert_eq!(result["batches"], batches);
            assert_eq!(
                (&result["outside"], &result["journal"]),
                (&json!([]), &json!([]))
            );
            assert_eq!(rights(&f, key).await[&grant].len(), 1);

            // It stays for its own action, whatever the journal is asked before.
            assert_eq!(entries(&f), left);
            let resent = tell(&f, &["request", "resend"], &["--all"]);
            assert_eq!(resent.exit, 0, "{resent:?}");
            assert_eq!(resent.earlier()["revoked"], true);
            assert!(live(&f, key).await.is_empty());
            let again = signs(&f, &["grant"], &args);
            assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
            assert_eq!(again.earlier()["revoked"], true);
            assert_eq!(rights(&f, key).await.len(), 1, "no second one");
            assert!(entries(&f).is_empty() && live(&f, key).await.is_empty());
        }

        // The same, as people read it.
        let (key, target) = device(0x5a);
        let args = plain(&target, "new:person:P");
        killed_signing(&f, &["grant"], &args, "Sync").unwrap();
        let mut command = owner(&f, &["revoke", "device"], &[&target]);
        with_passphrase(&mut command);
        let (exit, people, _) = said(command);
        assert_eq!(exit, 0, "{people}");
        assert!(people.contains("1 of 1 grants of the device are revoked"));
        let ((exit, out, err), _) = converse(
            owner(&f, &["grant"], &args),
            script([(YES, "yes".to_owned()), (asks::OLD, PASS.to_owned())]),
        );
        assert_eq!(exit, 1, "{out}{err}");
        assert!(err.contains("RecoveredPending"), "{err}");
        assert!(out.contains("the grant is revoked now"), "{out}");
        assert!(live(&f, key).await.is_empty());
        drop(host);
    });
}

/// `cli_revoke_unsent_grant`: a grant that was made before the store moved cannot be settled,
/// so a revocation does not pass it.
#[test]
fn a_grant_from_before_the_store_moved_is_not_passed() {
    with_cli_within(LONG, async {
        let (mut f, _) = founded().await;
        let (key, target) = device(0x5b);
        let args = plain(&target, "new:person:P");
        killed_signing(&f, &["grant"], &args, "Sync").unwrap();
        let left = entries(&f);
        if f.socket().exists() {
            end_host(&f).await;
        }
        let moved = f.base.path().join("moved");
        fs::rename(&f.store, &moved).unwrap();
        f.store = moved;
        let mut adopt = owner(&f, &["init"], &["--adopt", &f.pin()]);
        with_passphrase(&mut adopt);
        assert_eq!(told(adopt).exit, 0);
        for extra in [&[][..], &["--batch"]] {
            let revoke = [&[&target[..]][..], extra].concat();
            let told = signs(&f, &["revoke", "device"], &revoke);
            assert_eq!((told.exit, told.code()), (1, "NeedsConfirmation"));
            let message = told.last["error"]["message"].as_str().unwrap();
            assert!(message.contains(&left[0]), "{message}");
            assert!(told.last.get("result").is_none(), "{told:?}");

            // Whoever goes on is told that it is still there.
            let revoke = [&revoke[..], &["--new-action"]].concat();
            let told = signs(&f, &["revoke", "device"], &revoke);
            assert_eq!(told.exit, 0, "{told:?}");
            assert_eq!(told.last["result"]["journal"], json!(left), "{told:?}");
            assert_eq!(told.last["result"]["outside"], json!([]));
        }
        assert_eq!(entries(&f), left);
        assert!(rights(&f, key).await.is_empty());
        let mut people = owner(&f, &["revoke", "device"], &[&target, "--new-action"]);
        with_passphrase(&mut people);
        let people = done(people);
        assert!(people.contains(&format!("`deve request resend {}`", left[0])));
        end_host(&f).await;
    });
}

/// `cli_journal_rerun_guard`: `revoke grant` and `revoke device` are two actions, though they
/// sign the same for a device with one grant.
#[test]
fn two_ways_to_revoke_one_grant_are_two_actions() {
    with_cli_within(LONG, async {
        let mut f = Fixture::empty();
        f.create(Default::default());
        let lossy = Lossy::new(&mut f, "entry.submit", true);
        lossy.back();
        let front = &lossy.front;
        seal_root(front);
        let _host = f.start();
        assert_eq!(initialize(front, &[]).exit, 0);
        let (key, target) = device(0x5c);
        let grant = grants_somebody(front, &target);

        lossy.arm();
        let one = signs(front, &["revoke", "grant"], &[&id(grant)]);
        assert_eq!((one.exit, one.code()), (3, "RequestUnanswered"), "{one:?}");
        let left = entries(front);
        lossy.back();
        let two = signs(front, &["revoke", "device"], &[&target]);
        committed(&two);
        assert_eq!(two.named(), left);
        assert_eq!(entries(front), left);
        assert_eq!(rights(&f, key).await[&grant].len(), 1);
        let again = signs(front, &["revoke", "grant"], &[&id(grant)]);
        assert_eq!((again.exit, again.code()), (1, "RecoveredPending"));
        assert_eq!(
            names(&again.earlier()["request"]),
            names(&one.last["request"])
        );
        assert_eq!(rights(&f, key).await[&grant].len(), 2);
        assert!(entries(front).is_empty());
    });
}

/// `cli_journal_resend_waiting`: a revocation that waits for its grant is settled by a
/// resend, once, and without the root key.
#[test]
fn cli_journal_resend_waiting() {
    with_cli_within(LONG, async {
        let mut f = Fixture::empty();
        f.create(Default::default());
        let lossy = Lossy::new(&mut f, "entry.submit", true);
        lossy.back();
        let front = &lossy.front;
        seal_root(front);
        let host = f.start();
        assert_eq!(initialize(front, &[]).exit, 0);
        drop(host);
        let before = f.backup();
        let host = f.start();
        let (key, target) = device(0x5d);
        let grant = grants_somebody(front, &target);
        lossy.arm();
        let revoke = |more: &[&str]| {
            signs(
                front,
                &["revoke", "grant"],
                &[&[&id(grant)[..]], more].concat(),
            )
        };
        assert_eq!(revoke(&[]).code(), "RequestUnanswered");
        let [entry] = &entries(front)[..] else {
            panic!()
        };
        drop(host);
        let frame = signed(&ledger(&f)[&grant]);
        assert_eq!(deve_ledger::op_id(parse_frame(&frame).unwrap().body), grant);
        f.restore(&before);
        let host = f.start();
        lossy.back();

        let away = root_path(front).with_extension("away");
        fs::rename(root_path(front), &away).unwrap();
        let resend = || tell(front, &["request", "resend"], &[entry]);
        let waits = json!({"entries": [{"id": entry, "state": "waiting"}]});
        for _ in 0..2 {
            let told = resend();
            assert_eq!((told.exit, &told.last["result"]), (3, &waits), "{told:?}");
            assert!(told.settled.is_empty());
        }
        // The same command does not go past it, and its own run cannot either.
        fs::rename(&away, root_path(front)).unwrap();
        assert_eq!(revoke(&[]).code(), "NeedsConfirmation");
        assert_eq!(revoke(&["--new-action"]).code(), "NotAGrantAtCut");
        fs::rename(root_path(front), &away).unwrap();
        assert_eq!(entries(front), from_ref(entry));

        let mut peer = host.client().await.0;
        let late = Call::EntrySubmit(f.entry(9, &frame));
        common::reads::committed(peer.call(&late).await.unwrap());
        for _ in 0..2 {
            let told = resend();
            assert_eq!(told.exit, 0, "{told:?}");
            let settled = told.earlier();
            assert_eq!(settled["method"], "revoke grant");
            assert_eq!(settled["receipt"]["state"], "committed");
            assert_eq!(rights(&f, key).await[&grant].len(), 1);
        }
    });
}

/// S2 §6.2, "The final check": it starts again on a new connection, three times. Without an
/// answer it is said not to have been made, and no list is shown.
#[test]
fn a_final_check_that_gets_no_answer() {
    with_cli_within(LONG, async {
        let mut f = Fixture::empty();
        f.create(Default::default());
        // How many more questions about grants are cut, once an entry was sent.
        let (cuts, armed) = (Arc::<AtomicUsize>::default(), Arc::<AtomicUsize>::default());
        let (left, next) = (cuts.clone(), armed.clone());
        let (front, _) = behind(&mut f, move |text| {
            match method(text).as_str() {
                "entry.submit" => left.store(next.swap(0, Ordering::SeqCst), Ordering::SeqCst),
                "identity.grants" => {
                    let cut =
                        left.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
                    if cut.is_ok() {
                        return Fate::Cut;
                    }
                }
                _ => {}
            }
            Fate::Pass
        });
        seal_root(&front);
        let _host = f.start();
        assert_eq!(initialize(&front, &[]).exit, 0);
        for (n, (cut, code)) in [
            (3, ""),
            (4, "RequestUnanswered"),
            (usize::MAX, "RequestUnanswered"),
        ]
        .into_iter()
        .enumerate()
        {
            let (key, target) = device(0x70 + n as u8);
            let grant = grants_somebody(&front, &target);
            armed.store(cut, Ordering::SeqCst);
            let told = signs(&front, &["revoke", "device"], &[&target]);
            cuts.store(0, Ordering::SeqCst);
            assert_eq!(told.code(), code, "{told:?}");
            assert_eq!(told.exit, i32::from(!code.is_empty()));
            // Its request is settled all the same, and that is said.
            assert_eq!(told.settled.len(), 1);
            let result = &told.last["result"];
            let batches = json!([{"grants": [id(grant)], "state": "committed"}]);
            assert_eq!(result["batches"], batches, "{told:?}");
            assert!(live(&f, key).await.is_empty() && entries(&front).is_empty());
            for list in ["outside", "journal"] {
                assert_eq!(result.get(list).is_some(), code.is_empty(), "{told:?}");
            }
            if !code.is_empty() {
                let message = told.last["error"]["message"].as_str().unwrap();
                assert!(message.contains("is not known"), "{message}");
                let mut people = owner(&front, &["revoke", "device"], &[&target]);
                with_passphrase(&mut people);
                cuts.store(usize::MAX, Ordering::SeqCst);
                let (exit, out, err) = said(people);
                cuts.store(0, Ordering::SeqCst);
                assert_eq!(exit, 1, "{out}{err}");
                assert!(!out.contains("warning"), "{out}");
            }
        }
    });
}

/// The time is over while the host does not answer: before anything is signed, or at the
/// final check.
#[test]
fn the_time_of_a_revocation_is_bounded() {
    with_cli_within(LONG, async {
        let mut f = Fixture::empty();
        f.create(Default::default());
        let held = Arc::<AtomicUsize>::default();
        let hold = held.clone();
        let (front, _) = behind(&mut f, move |text| match method(text).as_str() {
            "identity.grants" if hold.load(Ordering::SeqCst) == 1 => Fate::Hold,
            "entry.submit" if hold.load(Ordering::SeqCst) == 2 => {
                hold.store(1, Ordering::SeqCst);
                Fate::Pass
            }
            _ => Fate::Pass,
        });
        seal_root(&front);
        let _host = f.start();
        assert_eq!(initialize(&front, &[]).exit, 0);
        let (key, target) = device(0x5e);
        grants_somebody(&front, &target);
        for (state, settled, time) in [(1, 0, "5000"), (2, 1, "20000")] {
            held.store(state, Ordering::SeqCst);
            let args = [&target[..], "--deadline-ms", time];
            let told = signs(&front, &["revoke", "device"], &args);
            assert_eq!(
                (told.exit, told.code()),
                (1, "DeadlineExceeded"),
                "{told:?}"
            );
            assert_eq!(told.settled.len(), settled, "{told:?}");
            held.store(0, Ordering::SeqCst);
            assert_eq!(live(&f, key).await.len(), 1 - settled);
            assert!(entries(&front).is_empty());
            let result = told.last.get("result");
            assert_eq!(result.is_some(), settled == 1, "{told:?}");
            assert!(result.is_none_or(|result| result.get("outside").is_none()));
        }
    });
}

/// A restored root file signs (`cli_root_restore`).
#[test]
fn a_restored_root_file_signs() {
    with_cli_within(LONG, async {
        let (f, _) = founded().await;
        let elsewhere = f.base.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o700)).unwrap();
        let copy = elsewhere.join("copy.age");
        let mut restore = common::cli::in_places(&f, &root(&f), &["root", "restore"], &[]);
        restore
            .arg("--store")
            .arg(&f.store)
            .arg("--root")
            .arg(&copy);
        restore
            .args(["--repo", &f.pin()])
            .arg("--from")
            .arg(root_path(&f));
        restore.args(["--from-passphrase-fd", "100", "--passphrase-fd", "102"]);
        common::owner::inherits(&mut restore, 100, holding(PASS));
        common::owner::inherits(&mut restore, 102, holding("another passphrase"));
        let restored = told(restore);
        assert_eq!(restored.exit, 0, "{restored:?}");
        fs::remove_file(root_path(&f)).unwrap();
        let (key, target) = device(0x5f);
        let mut grant =
            common::cli::in_places(&f, &root(&f), &["grant"], &plain(&target, "new:person:P"));
        grant.arg("--store").arg(&f.store).arg("--root").arg(&copy);
        common::owner::inherits(&mut grant, 100, holding("another passphrase"));
        grant.args(["--passphrase-fd", "100"]);
        let signed = op(&committed(&told(grant))["op"]);
        assert_eq!(live(&f, key).await, [signed]);
        end_host(&f).await;
    });
}
