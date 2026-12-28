//! Two real Unix connections can queue a change of authority and a command
//! against the same writer. The change must take effect at that cut.

use super::*;
use std::sync::mpsc as sync;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
};

const BOT: ActorId = ActorId([6; 32]);

fn named(f: &Fixture) -> (PathBuf, DeviceKey) {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_deve"))
        .args(["agent", "create", "bot", "--device-dir"])
        .arg(&f.device)
        .output()
        .unwrap();
    assert!(result.status.success());
    let dir = f.device.join("agents/bot");
    let key = DeviceKey::open(&dir).unwrap();
    (dir, key)
}

fn rights(f: &Fixture, device: SignerKey, n: u8, kind: ActorKind) -> Vec<u8> {
    let mut op = grant_op(f.repo, device, n, [f.genesis()].into());
    let Payload::Grant(g) = &mut op.payload else {
        unreachable!()
    };
    g.authors[0].actor = BOT;
    g.authors[0].kind = kind;
    signed(&op)
}

fn note(f: &Fixture, device: SignerKey) -> CommandCall<'static> {
    let mut cmd = command_as(f, 10, BOT, create(f).command.into_command());
    cmd.creating_key = device;
    cmd
}

#[test]
fn only_the_matching_private_key_in_a_named_directory_can_sign() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut owner, _) = host.client().await;
        let (dir, device) = named(&f);
        let key = KeyStore::public_key(&device);
        let grant = rights(&f, key, 5, ActorKind::Agent);
        committed(&mut owner, &Call::EntrySubmit(f.entry(5, &grant))).await;
        let (mut agent, hello) = host.client().await;
        assert_eq!(hello.author, Some(AUTHOR));
        bind(&mut agent, &device, Some(BOT)).await;
        assert_eq!(agent.author(), Some(BOT));
        let write = note(&f, key);
        let call = Call::Command(write.clone());
        let file = dir.join("device.key");
        let agents = f.device.join("agents");
        // A proof continues to identify the key after it is taken away.
        // No grant or matching key may be inferred from another directory.
        let other = f.base.path().join("other");
        fs::rename(&dir, &other).unwrap();
        symlink(&other, &dir).unwrap();
        refused(&mut agent, &call, Error::AuthorNotBound(Empty {})).await;
        let (mut unheld, _) = host.client().await;
        bind(&mut unheld, &device, None).await;
        assert_eq!(unheld.author(), None);
        refused(&mut unheld, &call, Error::CommandNeedsHostSession(Empty {})).await;
        fs::remove_file(&dir).unwrap();
        let invalid = agents.join("not_a_name");
        fs::rename(&other, &invalid).unwrap();
        // The only well-named key is a different one.
        let _different = DeviceKey::open_or_create(&agents.join("second")).unwrap();
        refused(&mut agent, &call, Error::AuthorNotBound(Empty {})).await;
        fs::rename(&invalid, &dir).unwrap();
        for (path, mode) in [(&agents, 0o700), (&dir, 0o700), (&file, 0o600)] {
            fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o004)).unwrap();
            refused(&mut agent, &call, Error::AuthorNotBound(Empty {})).await;
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }
        assert_eq!(
            lookup(&mut agent, write.request_id, write.digest).await,
            StatusOutcome::Unknown
        );
        let r = committed(&mut agent, &call).await;
        // The same request ID under the owner's key still has no record.
        assert_eq!(
            lookup(&mut owner, write.request_id, write.digest).await,
            StatusOutcome::Unknown
        );
        fs::rename(&dir, &other).unwrap();
        assert_eq!(committed(&mut agent, &call).await, r);
        drop((agent, owner, unheld));
        drop(host);
        let store = f.open();
        let made = store.op(&r.ops[0].op).unwrap().unwrap();
        assert_eq!(
            (made.author, made.signer, made.grant),
            (BOT, key, Some(op_id(&grant)))
        );
        store.close().unwrap();
    })
}

struct Pause {
    events: mpsc::Sender<Point>,
    resume: Mutex<sync::Receiver<()>>,
}
impl Hooks for Pause {
    fn reached(&self, point: Point) {
        if matches!(point, Point::Status | Point::Queued) {
            self.events.try_send(point).unwrap();
            if point == Point::Status {
                self.resume.lock().unwrap().recv_timeout(WAIT).unwrap();
            }
        }
    }
}

#[test]
fn revocation_or_a_person_grant_beats_a_queued_write() {
    run(async {
        for revoke in [true, false] {
            let f = Fixture::initialized();
            let (_, device) = named(&f);
            let key = KeyStore::public_key(&device);
            let grant = rights(&f, key, 5, ActorKind::Agent);
            let mut store = f.open();
            assert_eq!(
                store.deliver(&grant, &|| Some(2)).unwrap(),
                deve_ledger::Response::New(State::Admitted)
            );
            store.close().unwrap();
            let (events, mut seen) = mpsc::channel(16);
            let (go, resume) = sync::sync_channel(1);
            let host = f.start_with(|_, env| {
                env.hooks = Arc::new(Pause {
                    events,
                    resume: Mutex::new(resume),
                })
            });
            let (mut owner, _) = host.client().await;
            let (mut agent, _) = host.client().await;
            let (mut block, _) = host.connected().await;
            bind(&mut agent, &device, Some(BOT)).await;
            let other = if revoke {
                let id = op_id(&grant);
                let mut op = grant_op(f.repo, f.key(), 6, [id].into());
                op.payload = Payload::Revocation(Revocation {
                    grant: id,
                    reason: RevocationReason::Revoked,
                });
                signed(&op)
            } else {
                rights(&f, f.key(), 6, ActorKind::Person)
            };
            let change = Call::EntrySubmit(f.entry(6, &other));
            let write = note(&f, key);
            let cmd = Call::Command(write.clone());
            block.call("hold", &Call::RepoStatus(Empty {})).await;
            // Three opens, one bind and one status queued. The writer can
            // reach status before the IO thread reports queuing it.
            let mut queued = 0;
            for _ in 0..6 {
                if seen.recv().await == Some(Point::Queued) {
                    queued += 1;
                }
            }
            assert_eq!(queued, 5);
            let first = tokio::spawn(async move { committed(&mut owner, &change).await });
            assert_eq!(seen.recv().await, Some(Point::Queued));
            let second = tokio::spawn(async move {
                refused(&mut agent, &cmd, Error::AuthorNotBound(Empty {})).await;
                agent
            });
            assert_eq!(seen.recv().await, Some(Point::Queued));
            go.send(()).unwrap();
            block.text().await;
            assert_eq!(first.await.unwrap().ops[0].op, op_id(&other));
            let mut agent = second.await.unwrap();
            assert_eq!(
                lookup(&mut agent, write.request_id, write.digest).await,
                StatusOutcome::Unknown
            );
            let (mut fresh, _) = host.client().await;
            bind(&mut fresh, &device, None).await;
        }
    })
}

// The owner can identify the directory entry without putting its name,
// the device path or any bytes from the key file into the host log.
fn fault(name: &[u8], reason: &str) -> String {
    use sha2::{Digest, Sha256};
    let id = format!("{:x}", Sha256::digest(name));
    format!("agent_key_failed entry={} cause={reason}", &id[..32])
}

fn faults(f: &Fixture, mut expected: Vec<String>) {
    let log = f.log();
    let mut lines: Vec<_> = log
        .lines()
        .filter(|line| line.starts_with("agent_key_failed "))
        .collect();
    lines.sort_unstable();
    expected.sort_unstable();
    assert_eq!(lines, expected);
    for forbidden in [
        "PRIVATE KEY",
        "damaged-material",
        "bot",
        "neighbour",
        "forged",
        "device.key",
    ] {
        assert!(!log.contains(forbidden));
    }
    assert!(!log.contains(f.device.to_str().unwrap()));
}

#[test]
fn a_damaged_key_reports_each_reason_once_without_changing_the_reply() {
    run(async {
        let f = Fixture::initialized();
        let (dir, device) = named(&f);
        let key = KeyStore::public_key(&device);
        let host = f.start();
        let (mut owner, _) = host.client().await;
        committed(
            &mut owner,
            &Call::EntrySubmit(f.entry(5, &rights(&f, key, 5, ActorKind::Agent))),
        )
        .await;
        let (mut bound, _) = host.client().await;
        bind(&mut bound, &device, Some(BOT)).await;
        let file = dir.join("device.key");
        fs::write(&file, b"-----BEGIN PRIVATE KEY-----\ndamaged-material\n").unwrap();
        let call = Call::Command(note(&f, key));
        for mode in [0o600, 0o600, 0o644, 0o600] {
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            refused(&mut bound, &call, Error::AuthorNotBound(Empty {})).await;
        }
        let (mut fresh, _) = host.client().await;
        bind(&mut fresh, &device, None).await;
        refused(&mut fresh, &call, Error::CommandNeedsHostSession(Empty {})).await;
        fs::remove_file(&file).unwrap();
        for _ in 0..2 {
            refused(&mut bound, &call, Error::AuthorNotBound(Empty {})).await;
        }
        faults(
            &f,
            vec![
                fault(b"bot", "DeviceKeyInvalid"),
                fault(b"bot", "DeviceKeyInsecureFile"),
                fault(b"bot", "KeyFileIo io=NotFound"),
            ],
        );
    })
}

#[test]
fn the_host_reports_a_bad_agents_directory_once() {
    run(async {
        let f = Fixture::initialized();
        let (_, device) = named(&f);
        let host = f.start();
        let path = f.device.join("agents");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        for _ in 0..3 {
            let (mut client, _) = host.client().await;
            bind(&mut client, &device, None).await;
            let call = Call::Command(note(&f, KeyStore::public_key(&device)));
            refused(&mut client, &call, Error::CommandNeedsHostSession(Empty {})).await;
        }
        faults(
            &f,
            vec!["agent_key_failed entry=directory cause=DeviceKeyInsecureDirectory".into()],
        );
    })
}

#[test]
fn bad_entries_do_not_hide_an_available_agent() {
    run(async {
        let f = Fixture::initialized();
        let agents = f.device.join("agents");
        let (_, device) = named(&f);
        for name in ["neighbour", "broken"] {
            let dir = agents.join(name);
            DeviceKey::open_or_create(&dir).unwrap();
            fs::write(dir.join("device.key"), b"damaged-material").unwrap();
        }
        fs::write(agents.join("bad\nforged"), []).unwrap();
        let missing = DeviceKey::open_or_create(&f.base.path().join("outside")).unwrap();
        let key = KeyStore::public_key(&device);
        let host = f.start();
        let (mut owner, _) = host.client().await;
        committed(
            &mut owner,
            &Call::EntrySubmit(f.entry(5, &rights(&f, key, 5, ActorKind::Agent))),
        )
        .await;
        // A lookup with no match must visit every entry, whatever order
        // the filesystem chose. The good key still signs its own command.
        for _ in 0..2 {
            let (mut other, _) = host.client().await;
            bind(&mut other, &missing, None).await;
        }
        let (mut good, _) = host.client().await;
        bind(&mut good, &device, Some(BOT)).await;
        committed(&mut good, &Call::Command(note(&f, key))).await;
        faults(
            &f,
            vec![
                fault(b"neighbour", "DeviceKeyInvalid"),
                fault(b"broken", "DeviceKeyInvalid"),
                fault(b"bad\nforged", "InvalidAgentName"),
            ],
        );
    })
}
