//! `init` through a real host (P6, "init and the identity commands"; O4).
#![cfg(all(unix, feature = "owner"))]

#[allow(dead_code)]
mod common;
use common::{
    Fixture, Running, deve,
    host::run,
    owner::{forged_record, frozen_entry, grant_rows},
    private,
    spawned::Spawner,
    until,
};
use deve_app::{
    device::{DeviceKey, KeyStore},
    identity_ipc::HostError,
    init::{
        self, CardRefused, InitError, Initialized, Launch, Locations, Mode, OldRecord, Presented,
        Progress,
    },
    root_file::{self, InitRootError, RootFileError, UnlockOptions},
    root_payload::RootPayload,
};
use deve_ledger::store::{Options, Store, identity::AuthorRead};
use deve_model::{ActorId, OpId, RepoId, wire::*};
use deve_protocol::client::Response;
use std::{
    fs,
    io::{Read, Write},
    net::Shutdown,
    os::unix::{
        net::{UnixListener, UnixStream},
        process::ExitStatusExt,
    },
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

/// One machine's configuration around a repository's store. Hosts are ended
/// before the directories go.
struct Machine {
    spawner: Spawner,
    f: Fixture,
    device: PathBuf,
    config: PathBuf,
    root: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let f = Fixture::empty();
        Self {
            spawner: Spawner::new(f.base.path()),
            device: f.device.clone(),
            config: f.base.path().join("config"),
            root: f.base.path().join("root.age"),
            f,
        }
    }

    /// The root file of the fixture's own repository, so that its hosts serve
    /// the store `init` makes.
    fn seal_root(&self) {
        let payload = RootPayload::from_seed(&[9; 32], [2; 16]);
        let passphrase = "public-ipc-init-test".to_owned().into();
        root_file::seal(&self.root, &payload.encode(), passphrase).unwrap();
    }

    fn init_within(&self, mode: Mode<'_>, time: Duration) -> Result<Initialized, InitError> {
        let places = Locations {
            device: &self.device,
            config: &self.config,
            root: &self.root,
            store: &self.f.store,
        };
        let launch = Launch {
            exe: &self.spawner.exe,
            runtime_dir: Some(&self.f.run),
        };
        let options = UnlockOptions {
            until: Some(Instant::now() + time),
            ..UnlockOptions::STANDARD
        };
        let mut ask = |_| Some("public-ipc-init-test".to_owned().into());
        init::init(
            &places,
            mode,
            &mut ask,
            options,
            launch,
            &Progress::default(),
        )
    }

    fn init(&self, mode: Mode<'_>) -> Result<Initialized, InitError> {
        self.init_within(mode, Duration::from_secs(30))
    }

    fn create(&self) -> Result<Initialized, InitError> {
        self.init(Mode::Create {
            person: None,
            device: None,
            presenter: &mut |_| Ok(Presented::Shown),
        })
    }

    /// The first request is frozen and never sent.
    fn create_refusing_the_card(&self) {
        let out = self.init(Mode::Create {
            person: None,
            device: None,
            presenter: &mut |_| Err(CardRefused),
        });
        assert!(matches!(out, Err(InitError::Card(_))), "{out:?}");
    }

    fn pin(&self) -> RepoId {
        RepoId(
            fs::read(self.config.join("repo.pin"))
                .unwrap()
                .try_into()
                .unwrap(),
        )
    }
}

fn created(out: Result<Initialized, InitError>) -> (ActorId, OpId) {
    let Ok(Initialized::Created { actor, grant, .. }) = out else {
        panic!("{out:?}")
    };
    (actor, grant)
}

/// The identifiers of the frozen record, as a changed machine learns them.
fn changed(out: Result<Initialized, InitError>) -> (ActorId, OpId, Option<bool>) {
    let Err(InitError::InitDeviceChanged(info)) = out else {
        panic!("{out:?}")
    };
    (info.actor, info.grant, info.admitted)
}

fn adopted(out: Result<Initialized, InitError>) -> (AuthorRead, OldRecord) {
    let Ok(Initialized::Adopted {
        author, old_record, ..
    }) = out
    else {
        panic!("{out:?}")
    };
    (author, old_record)
}

const NO_GRANT: AuthorRead = AuthorRead {
    has_grant: false,
    author: None,
};

#[test]
fn init_creates_and_resumes_through_one_host() {
    run(async {
        let m = Machine::new();
        let first = created(m.create());
        assert_eq!(m.spawner.pids().len(), 1);
        // The record's request has its receipt, so nothing is sent again.
        assert_eq!(created(m.create()), first);
        assert_eq!(m.spawner.pids().len(), 1);
    });
}

#[test]
fn a_changed_device_is_told_what_a_host_can_tell() {
    run(async {
        let mut m = Machine::new();
        let (actor, grant) = created(m.create());
        // A second device may not use the first device’s open store.
        m.device = m.f.base.path().join("device-b");
        DeviceKey::open_or_create(&m.device).unwrap();
        assert_eq!(changed(m.create()), (actor, grant, None));
        assert_eq!(m.spawner.pids().len(), 2);
        // On a fresh open under the other key it can read the grant.
        m.spawner.end();
        assert_eq!(changed(m.create()), (actor, grant, Some(true)));
        assert_eq!(m.spawner.pids().len(), 1);

        // No key: no host is started, and none is asked.
        m.spawner.end();
        m.device = m.f.base.path().join("device-none");
        assert_eq!(changed(m.create()), (actor, grant, None));
        assert!(m.spawner.pids().is_empty());
        assert!(!m.device.exists());

        // Another store path than the record names is refused before any host,
        // with another key and with none.
        let stay = std::mem::replace(&mut m.f.store, m.f.base.path().join("elsewhere"));
        fs::create_dir(&m.f.store).unwrap();
        for device in ["device-b", "device-none"] {
            m.device = m.f.base.path().join(device);
            let out = m.create();
            assert!(
                matches!(out, Err(InitError::InitInstanceMismatch)),
                "{out:?}"
            );
        }
        assert_eq!(fs::read_dir(&m.f.store).unwrap().count(), 0);
        assert!(m.spawner.pids().is_empty());
        m.f.store = stay;

        // A record that fails its check names nothing, whatever the key.
        let record = m.config.join("init.request");
        let good = fs::read(&record).unwrap();
        fs::write(&record, forged_record(&m.f.store, m.pin(), |_| {})).unwrap();
        for device in ["device-b", "device-none"] {
            m.device = m.f.base.path().join(device);
            let out = m.create();
            assert!(matches!(out, Err(InitError::InitRecordCorrupt)), "{out:?}");
        }
        assert!(m.spawner.pids().is_empty());
        fs::write(&record, good).unwrap();
        m.device = m.f.base.path().join("device-b");

        // The store is held, so no host can run. A person's root files are opened one at a time,
        // and that queue takes from the same limit. If it took everything, no host was asked.
        let held = Store::open(&m.f.store, m.pin(), Options::default(), &|| Some(2)).unwrap();
        let mut limit = Duration::from_secs(3);
        let out = loop {
            let mode = Mode::Create {
                person: None,
                device: None,
                presenter: &mut |_| Ok(Presented::Shown),
            };
            match m.init_within(mode, limit) {
                Err(InitError::Root(InitRootError::File(RootFileError::Deadline)))
                    if limit < Duration::from_secs(60) =>
                {
                    limit *= 2;
                }
                out => break out,
            }
        };
        assert_eq!(changed(out), (actor, grant, None));
        held.close().unwrap();
        m.spawner.end();

        // A lost ledger is the answer before the host's: none is made.
        fs::rename(
            m.f.store.join("ledger.redb"),
            m.f.base.path().join("ledger-away"),
        )
        .unwrap();
        let out = m.create();
        assert!(matches!(out, Err(InitError::LedgerLost)), "{out:?}");
        m.device = m.f.device.clone();
        let out = m.create();
        assert!(matches!(out, Err(InitError::LedgerLost)), "{out:?}");
        assert!(!m.f.store.join("ledger.redb").exists());

        // Without a key nothing opens the store, so the loss is not seen and
        // the identifiers are still told.
        let started = m.spawner.pids().len();
        m.device = m.f.base.path().join("device-none");
        assert_eq!(changed(m.create()), (actor, grant, None));
        assert_eq!(m.spawner.pids().len(), started);
    });
}

#[test]
fn a_grant_that_was_never_sent_is_reported_as_not_admitted() {
    run(async {
        let mut m = Machine::new();
        m.create_refusing_the_card();
        m.spawner.end();
        m.device = m.f.base.path().join("device-b");
        DeviceKey::open_or_create(&m.device).unwrap();
        assert_eq!(changed(m.create()).2, Some(false));
        let (author, old) = adopted(m.init(Mode::Adopt(m.pin())));
        assert_eq!(author, NO_GRANT);
        assert!(
            matches!(
                old,
                OldRecord::Verified {
                    admitted: false,
                    ..
                }
            ),
            "{old:?}"
        );
    });
}

#[test]
fn adopt_reports_the_old_record_only_as_far_as_it_can_be_read() {
    run(async {
        let mut m = Machine::new();
        let (actor, grant) = created(m.create());
        let pin = m.pin();
        let admitted = OldRecord::Verified {
            actor,
            grant,
            admitted: true,
        };
        // The machine that created it: its own author comes back.
        let own = AuthorRead {
            has_grant: true,
            author: Some(actor),
        };
        assert_eq!(adopted(m.init(Mode::Adopt(pin))), (own, admitted));
        // Release the store before restoring it on a second device.
        m.spawner.end();
        m.device = m.f.base.path().join("device-b");
        assert_eq!(adopted(m.init(Mode::Adopt(pin))), (NO_GRANT, admitted));
        assert!(m.device.join("device.key").exists());

        let record = m.config.join("init.request");
        fs::write(&record, forged_record(&m.f.store, pin, |_| {})).unwrap();
        assert_eq!(
            adopted(m.init(Mode::Adopt(pin))),
            (NO_GRANT, OldRecord::Unreadable)
        );
        fs::remove_file(&record).unwrap();
        assert_eq!(
            adopted(m.init(Mode::Adopt(pin))),
            (NO_GRANT, OldRecord::Absent)
        );
        assert!(!record.exists());
    });
}

#[test]
fn create_against_a_running_host_commits_the_first_grant_once() {
    run(async {
        let m = Machine::new();
        m.f.create(Options::default());
        m.seal_root();
        let host = m.f.start();
        let (actor, grant) = created(m.create());
        assert!(m.spawner.pids().is_empty(), "the running host served it");
        assert_eq!(created(m.create()), (actor, grant));
        let (mut c, hello) = host.client().await;
        assert_eq!(hello.author, Some(actor));
        assert_eq!(grant_rows(&mut c).await, [grant]);
    });
}

/// Stands at the repository's socket in front of the host at `upstream`, and
/// kills that host at its first answer that holds `mark`: after passing the
/// answer on, or instead of it.
fn killing_proxy(socket: &Path, upstream: PathBuf, host: u32, mark: &'static str, pass: bool) {
    let listener = UnixListener::bind(socket).unwrap();
    let socket = socket.to_owned();
    thread::spawn(move || {
        // Ends at the marked answer: nothing is left accepting.
        'clients: for client in listener.incoming() {
            let mut client = client.unwrap();
            let mut server = UnixStream::connect(&upstream).unwrap();
            let mut calls = client.try_clone().unwrap();
            let mut requests = server.try_clone().unwrap();
            thread::spawn(move || std::io::copy(&mut calls, &mut requests));
            let mut chunk = [0; 1 << 16];
            // The end of what came before, for a mark that two reads share.
            let mut seen = Vec::new();
            loop {
                let read = server.read(&mut chunk).unwrap_or(0);
                seen.extend_from_slice(&chunk[..read]);
                let marked = seen.windows(mark.len()).any(|w| w == mark.as_bytes());
                seen.drain(..seen.len().saturating_sub(mark.len() - 1));
                if marked {
                    // SAFETY: the test's own child, not yet reaped.
                    #[allow(unsafe_code)]
                    unsafe {
                        libc::kill(host.try_into().unwrap(), libc::SIGKILL);
                    }
                    fs::remove_file(&socket).unwrap();
                }
                let passed =
                    read > 0 && !(marked && !pass) && client.write_all(&chunk[..read]).is_ok();
                if marked {
                    let _ = client.shutdown(Shutdown::Both);
                    break 'clients;
                }
                if !passed {
                    break;
                }
            }
            let _ = client.shutdown(Shutdown::Both);
        }
    });
}

#[test]
fn a_host_killed_during_the_first_request_leaves_it_to_settle_once() {
    run(async {
        // Killed with the request durable and its answer lost, and killed
        // once it has said it knows of none, so that none arrives.
        for (mark, pass) in [("\"committed\"", false), ("\"unknown\"", true)] {
            let m = Machine::new();
            m.f.create(Options::default());
            m.seal_root();
            let upstream = m.f.base.path().join("upstream");
            private(&upstream);
            let mut command = Command::new(deve());
            command
                .arg("host")
                .arg("--store")
                .arg(&m.f.store)
                .arg("--repo")
                .arg(m.f.pin())
                .arg("--device-dir")
                .arg(&m.device)
                .arg("--runtime-dir")
                .arg(&upstream);
            // Killed and reaped however this case ends.
            let mut host = Running::spawn(command);
            let listening = upstream.join(m.f.socket().file_name().unwrap());
            until(Instant::now() + Duration::from_secs(30), || {
                let gone = host.child().try_wait().unwrap();
                assert_eq!(gone, None, "{mark}: the host ended");
                UnixStream::connect(&listening).is_ok()
            });
            killing_proxy(&m.f.socket(), listening, host.child().id(), mark, pass);
            let out = m.create();
            assert!(
                matches!(out, Err(InitError::Host(HostError::Connection(_)))),
                "{mark}: {out:?}"
            );
            assert_eq!(host.child().wait().unwrap().signal(), Some(libc::SIGKILL));
            assert!(m.spawner.pids().is_empty(), "{mark}: no second host yet");
            // Durable exactly when the answer was the one withheld.
            let key = KeyStore::public_key(&DeviceKey::open(&m.device).unwrap());
            let store = m.f.open();
            assert_eq!(
                store.identity_author(key).unwrap().has_grant,
                !pass,
                "{mark}"
            );
            store.close().unwrap();
            let frozen = fs::read(m.config.join("init.request")).unwrap();

            let (actor, grant) = created(m.create());
            assert_eq!(m.spawner.pids().len(), 1, "a new host");
            // The frozen request, unsigned a second time.
            assert_eq!(fs::read(m.config.join("init.request")).unwrap(), frozen);
            m.spawner.end();
            let host = m.f.start();
            let (mut c, hello) = host.client().await;
            assert_eq!(hello.author, Some(actor));
            assert_eq!(grant_rows(&mut c).await, [grant]);
        }
    });
}

#[test]
fn a_frozen_entry_sent_after_another_configuration_initialized_settles_nothing() {
    run(async {
        let mut m = Machine::new();
        m.seal_root();
        // A freezes its request and never sends it.
        m.create_refusing_the_card();
        let frozen = frozen_entry(&fs::read(m.config.join("init.request")).unwrap());
        let first = m.device.clone();
        m.spawner.end();
        // B initializes the store.
        m.config = m.f.base.path().join("config-b");
        m.device = m.f.base.path().join("device-b");
        let (_, grant) = created(m.create());
        m.spawner.end();
        // A's entry is under A's key: a host of A's takes it as its own.
        let host = m.f.start_with(|config, _| config.device_dir = first);
        let (mut c, _) = host.client().await;
        let status = Call::RequestStatus(RequestStatus {
            request_id: frozen.request_id,
            digest: frozen.digest,
        });
        match c.call(&Call::EntrySubmit(frozen)).await.unwrap() {
            Response::Error(error) => assert_eq!(error, Error::InitLedgerNotEmpty(Empty {})),
            other => panic!("expected a refusal, got {other:?}"),
        }
        match c.call(&status).await.unwrap() {
            Response::Result(Reply::RequestStatus(answer)) => {
                assert_eq!(answer.outcome, StatusOutcome::Unknown);
            }
            other => panic!("expected a status, got {other:?}"),
        }
        assert_eq!(grant_rows(&mut c).await, [grant]);
    });
}
