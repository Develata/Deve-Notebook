use super::*;
use crate::identity_store::{CutError, Direct, Opener, SeamCut, SeamError, SubmitError};
use crate::init::{CardRefused, OldRecord};
use crate::root_file::InitRootError;
use crate::root_payload::PayloadError;
use crate::test_support::{self, Process};
use deve_ledger::store::{StoreError, identity::AuthorRead};
use redb::{
    Database, ReadableDatabase, ReadableTable, TableDefinition, TableHandle, TypeName, Value,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    os::unix::fs::{MetadataExt, symlink},
};

#[derive(Default)]
struct Trace {
    config: PathBuf,
    shown: bool,
    synced: bool,
    sends: Vec<Vec<u8>>,
    card_calls: usize,
}
thread_local! {static TRACE:RefCell<Option<Trace>>=const{RefCell::new(None)};}
pub(crate) fn observe(stage: &str) {
    TRACE.with_borrow_mut(|trace| {
        if let Some(t) = trace {
            match stage {
                "card-returned" => t.shown = true,
                "directory-synced" if t.shown => t.synced = true,
                _ => {}
            }
        }
    });
    if matches!(stage, "linked" | "temp-created")
        && let Some((base, slot)) = test_support::worker()
        && slot.starts_with("p4b")
    {
        let p = worker_paths(&base, &slot);
        let name = if stage == "temp-created" {
            if p.dev.join("device.key").is_file() && !p.root.exists() {
                "root-temp"
            } else {
                return;
            }
        } else if p.config.join("init.request").is_file() {
            "record-linked"
        } else if p.root.is_file() {
            "root-linked"
        } else {
            "device-linked"
        };
        test_support::checkpoint(name);
    }
}

pub(super) struct Recording {
    pub(super) store: Store,
    pub(super) sends: usize,
}

impl Recording {
    pub(super) fn new(store: Store) -> Self {
        Self { store, sends: 0 }
    }
}

thread_local! {pub(super) static BATCH_HANDOFF:RefCell<Option<Entry>>=const{RefCell::new(None)};}
/// Opens as the product's direct opener does, and records what is sent.
struct RecordingOpener<'a>(Direct<'a>);

impl Opener for RecordingOpener<'_> {
    type Store = Recording;
    fn create(self, p: &Path, d: &Descriptor, r: RepoId) -> Result<Recording, SeamError> {
        self.0.create(p, d, r).map(Recording::new)
    }
    fn open(self, p: &Path, r: RepoId) -> Result<Recording, SeamError> {
        self.0.open(p, r).map(Recording::new)
    }
}

impl IdentityStore for Recording {
    fn close(self) -> Result<(), SeamError> {
        IdentityStore::close(self.store)
    }
    fn repo(&self) -> RepoId {
        self.store.repo()
    }
    fn empty(&self) -> Result<bool, SeamError> {
        IdentityStore::empty(&self.store)
    }
    fn author(&self, k: SignerKey) -> Result<AuthorRead, SeamError> {
        self.store.author(k)
    }
    fn grant_admitted(&self, grant: OpId) -> Result<bool, SeamError> {
        self.store.grant_admitted(grant)
    }
    fn cut(&self, c: &Cut, g: Grants) -> Result<SeamCut, CutError> {
        self.store.cut(c, g)
    }
    fn status(&self, k: RequestKey, d: [u8; 32]) -> Result<RequestStatus, SeamError> {
        self.store.status(k, d)
    }
    fn settle(&mut self, entry: &Entry, clock: Clock<'_>) -> Result<Settlement, SubmitError> {
        self.sends += 1;
        if let Some(published) = BATCH_HANDOFF.take() {
            assert_eq!(&published, entry);
            return self.store.settle(entry, clock);
        }
        TRACE.with_borrow_mut(|t| {
            let t = t.as_mut().unwrap();
            assert!(
                t.shown && t.synced,
                "first send must follow presentation and actual directory fsync"
            );
            let record = fs::read(t.config.join("init.request")).unwrap();
            let raw = entry.encode();
            assert_eq!(
                &record[record.len() - 32 - raw.len()..record.len() - 32],
                raw
            );
            t.sends.push(raw.clone());
            if let Some((base, slot)) = test_support::worker() {
                fs::write(base.join(format!("{slot}.bytes")), raw).unwrap();
            }
        });
        let result = self.store.settle(entry, &|| {
            test_support::checkpoint("trial-before-commit");
            clock()
        })?;
        test_support::checkpoint("commit-before-reply");
        Ok(result)
    }
}
fn trace_create(
    p: &Paths,
    verified: bool,
    refuse: bool,
) -> (Result<Initialized, InitError>, Trace, usize) {
    TRACE.set(Some(Trace {
        config: p.config.clone(),
        ..Trace::default()
    }));
    let before = signatures();
    let mut present = |_card| {
        TRACE.with_borrow_mut(|t| t.as_mut().unwrap().card_calls += 1);
        test_support::checkpoint("in-presenter");
        if refuse {
            return Err(CardRefused);
        }
        if verified {
            let input = super::recovery::public_card_input();
            let root = root(1);
            Ok(Presented::Verified(
                crate::drill::drill(input, root.repo_id(), descriptor(&root)).unwrap(),
            ))
        } else {
            Ok(Presented::Shown)
        }
    };
    let options = Options {
        entropy: |buffer| {
            if buffer.len() == 16 {
                test_support::checkpoint("inside-store-create");
            }
            getrandom::getrandom(buffer).map_err(std::io::Error::other)
        },
        ..Options::default()
    };
    let out = crate::init::run(
        RecordingOpener(Direct {
            options,
            clock: NOW,
        }),
        &p.places(),
        Mode::Create {
            person: None,
            device: None,
            presenter: &mut present,
        },
        &mut asked,
        UnlockOptions::STANDARD,
        NOW,
        &Progress::default(),
    );
    (out, TRACE.take().unwrap(), signatures() - before)
}

#[test]
fn publication_and_init_checkpoints() {
    test_support::forget_synced();
    fixtures(2, 1);
    let dir = TempDir::new().unwrap();
    let p = Paths::new(dir.path());
    let publication = test_support::traced(|| {
        crate::device::DeviceKey::open_or_create(&dir.path().join("other")).unwrap();
    });
    let init = test_support::traced(|| {
        created(p.create().unwrap());
    });
    assert_eq!(publication, ["temp-created", "linked", "directory-synced"]);
    assert_eq!(
        init,
        [
            "config-directory",
            "parent-synced",
            "init-lock",
            "temp-created",
            "linked",
            "directory-synced",
            "device-published",
            "directory-synced",
            "temp-created",
            "generating",
            "parent-synced",
            "deriving",
            "linked",
            "directory-synced",
            "root-published",
            "temp-created",
            "linked",
            "directory-synced",
            "pin-published",
            "temp-created",
            "linked",
            "directory-synced",
            "store-directory",
            "parent-synced",
            "store-open",
            "root-signature",
            "temp-created",
            "linked",
            "directory-synced",
            "record-published",
            "card-returned",
            "directory-synced",
            "record-synced",
            "settled"
        ]
    );
    let other = dir.path().join("other");
    assert!(test_support::is_durable(
        &other,
        &other.join("device.key"),
        true
    ));
}

#[test]
fn durable_record_card_and_identical_retry() {
    fixtures(2, 1);
    let dir = TempDir::new().unwrap();
    let p = Paths::new(dir.path());
    let (declined, t, n) = trace_create(&p, false, true);
    assert!(matches!(declined, Err(InitError::Card(_))));
    assert_eq!((t.sends.len(), t.card_calls, n), (0, 1, 1));
    let before = p.record();
    let (_, g1, r1) = {
        let (out, t, n) = trace_create(&p, true, false);
        assert_eq!((t.sends.len(), t.card_calls, n), (1, 1, 0));
        created(out.unwrap())
    };
    let files = ["repo.pin", "repo.descriptor", "init.request", ".init.lock"]
        .map(|name| fs::metadata(p.config.join(name)).unwrap().ino());
    let (again, t, n) = trace_create(&p, false, false);
    let (_, g2, r2) = created(again.unwrap());
    assert_eq!((t.sends.len(), t.card_calls, n), (0, 0, 0));
    assert_eq!((g1, r1), (g2, r2));
    assert_eq!(p.record(), before);
    assert_eq!(
        files,
        ["repo.pin", "repo.descriptor", "init.request", ".init.lock"].map(|name| fs::metadata(
            p.config.join(name)
        )
        .unwrap()
        .ino())
    );
    assert_eq!(open(&p.store, &root(1)).ops().unwrap().len(), 1);
}

#[test]
fn synced_genesis_alone_refuses_init_and_raw_resend() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let p = Paths::new(tmp.path());
    let root = root(1);
    fs::create_dir(&p.store).unwrap();
    let mut store = db(&p.store, &root);
    let genesis = first(&root, 2, 1);
    // Peer delivery admits the frame without making a request record or claim.
    assert_eq!(
        store.deliver(&genesis, NOW).unwrap(),
        Response::New(State::Admitted)
    );
    let ops = [(id(&genesis), State::Admitted)];
    assert_eq!(store.ops().unwrap(), ops);
    assert!(!store.identity_empty().unwrap());
    store.close().unwrap();

    let (out, trace, signed) = trace_create(&p, false, false);
    assert!(matches!(out, Err(InitError::InitLedgerNotEmpty)));
    assert_eq!((trace.sends.len(), trace.card_calls, signed), (0, 0, 0));
    assert!(!p.config.join("init.request").exists());

    let other = first(&root, 5, 2);
    assert_ne!(id(&other), ops[0].0);
    let entry = Entry::new(root.repo_id(), key(5, 2), vec![other]).unwrap();
    let mut store = open(&p.store, &root);
    assert!(matches!(
        store.settle(&entry, NOW),
        Err(SubmitError::InitLedgerNotEmpty)
    ));
    assert_eq!(store.ops().unwrap(), ops);
    assert_eq!(
        store.status(entry.key(), entry.digest()).unwrap(),
        RequestStatus::Unknown
    );
}

struct StoreSnapshot {
    files: BTreeMap<OsString, Option<Vec<u8>>>,
    tables: BTreeMap<String, TableSnapshot>,
}

#[derive(Debug, PartialEq, Eq)]
struct TableSnapshot {
    key_type: TypeName,
    value_type: TypeName,
    rows: Vec<(Vec<u8>, Vec<u8>)>,
}

fn store_snapshot(directory: &Path) -> StoreSnapshot {
    let files = fs::read_dir(directory)
        .unwrap()
        .map(|file| {
            let file = file.unwrap();
            let name = file.file_name();
            let bytes = (name != "ledger.redb").then(|| fs::read(file.path()).unwrap());
            (name, bytes)
        })
        .collect();

    let copy = TempDir::new().unwrap();
    let db_file = copy.path().join("ledger.redb");
    fs::copy(directory.join("ledger.redb"), &db_file).unwrap();
    let db = Database::builder().open_read_only(&db_file).unwrap();
    let read = db.begin_read().unwrap();
    assert!(
        read.list_multimap_tables().unwrap().next().is_none(),
        "pre-P2b ledger schema has no multimap tables"
    );
    let tables = read
        .list_tables()
        .unwrap()
        .map(|handle| {
            let name = handle.name();
            // redb's untyped handles expose no row iterator. A typed open checks both byte-slice types.
            let table = read
                .open_table(TableDefinition::<&[u8], &[u8]>::new(name))
                .unwrap_or_else(|err| panic!("open {name}: {err}"));
            let rows = table
                .iter()
                .unwrap()
                .map(|row| {
                    let (key, value) = row.unwrap();
                    (key.value().to_vec(), value.value().to_vec())
                })
                .collect();
            (
                name.to_owned(),
                TableSnapshot {
                    key_type: <&[u8]>::type_name(),
                    value_type: <&[u8]>::type_name(),
                    rows,
                },
            )
        })
        .collect();
    StoreSnapshot { files, tables }
}

#[test]
fn pre_p2b_store_is_refused_and_left_logically_untouched() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let p = Paths::new(tmp.path());
    assert!(matches!(
        trace_create(&p, false, true).0,
        Err(InitError::Card(_))
    ));
    let record = p.record();
    let file = p.store.join("ledger.redb");
    let sums = p.store.join("ledger.sums");
    let legacy = include_bytes!("../../tests/fixtures/pre-p2b.bin");

    // Replacing only the database leaves a table for a different store.
    // D119 refuses this pair before checking the schema and leaves it intact.
    fs::write(&file, legacy).unwrap();
    let original = fs::read(&sums).unwrap();
    let (out, trace, signed) = trace_create(&p, false, false);
    assert!(matches!(
        out,
        Err(InitError::Store(StoreError::StoreCorrupt(_)))
    ));
    assert_eq!((trace.sends.len(), trace.card_calls, signed), (0, 0, 0));
    assert_eq!(p.record(), record);
    assert!(fs::read(&file).unwrap() == *legacy);
    assert_eq!(fs::read(&sums).unwrap(), original);

    let install_fixture = || {
        // The actual pre-P2b store predates the checksum table.
        fs::remove_file(&sums).unwrap();
        fs::write(&file, legacy).unwrap();
    };
    // Compare logical contents: redb 5.0.0 rewrites the header on open (S1 §1 erratum; page_manager.rs:1479) and commits allocator state on close (db.rs:2170).
    let snapshot = || store_snapshot(&p.store);
    let check_refusal = |mode, out, before: StoreSnapshot| {
        // The fixture also lacks P5's admission tables, which open checks first
        // (P5-2: a missing admission table refuses with `DerivedMissing`).
        assert!(
            matches!(out, Err(InitError::Store(StoreError::DerivedMissing))),
            "{out:?}"
        );
        // redb opened soundly before the schema check refused this store.
        // Its close writes one new derived file. Compare every other file.
        let mut after = snapshot();
        let table = after
            .files
            .remove(OsStr::new("ledger.sums"))
            .flatten()
            .unwrap();
        assert!(!table.is_empty());
        assert_eq!(after.files, before.files, "{mode}: store files changed");
        assert!(
            after.tables.keys().all(|name| !name.starts_with("reach_")),
            "{mode}: reachability tables appeared"
        );
        assert!(
            after.tables.keys().eq(before.tables.keys()),
            "{mode}: table names changed"
        );
        for (name, expected) in before.tables {
            assert_eq!(
                after.tables[&name], expected,
                "{mode}: table {name} changed"
            );
        }
    };

    install_fixture();
    let before = snapshot();
    let (out, trace, signed) = trace_create(&p, false, false);
    check_refusal("create with record", out, before);
    assert_eq!((trace.sends.len(), trace.card_calls, signed), (0, 0, 0));
    assert_eq!(p.record(), record);

    let record_path = p.config.join("init.request");
    fs::remove_file(&record_path).unwrap();
    install_fixture();
    let before = snapshot();
    let (out, trace, signed) = trace_create(&p, false, false);
    check_refusal("create without record", out, before);
    assert_eq!((trace.sends.len(), trace.card_calls, signed), (0, 0, 0));
    assert!(!record_path.exists());

    install_fixture();
    let before = snapshot();
    let signed = signatures();
    TRACE.set(Some(Trace::default()));
    let out = crate::init::run(
        RecordingOpener(Direct {
            options: Options::default(),
            clock: NOW,
        }),
        &p.places(),
        Mode::Adopt(p.pin()),
        &mut asked,
        UnlockOptions::STANDARD,
        NOW,
        &Progress::default(),
    );
    let trace = TRACE.take().unwrap();
    check_refusal("adopt", out, before);
    assert_eq!(signatures(), signed);
    assert!(trace.sends.is_empty());
    assert!(!record_path.exists());
}

fn worker_paths(base: &Path, slot: &str) -> Paths {
    let mut p = Paths::new(base);
    if slot == "p4b-sync" {
        p.config = base.join("parent/config");
    }
    if slot.contains("othercfg") {
        p.config = base.join("other-config");
    }
    if slot.contains("otherrepo") {
        p.root = base.join("other.age");
        p.store = base.join("other-store");
        p.config = base.join("other-config");
    }
    p
}
fn worker_result(base: &Path, slot: &str) -> String {
    fs::read_to_string(base.join(format!("{slot}.result"))).unwrap()
}
const WORKER: &str = "identity_tests::initialization::process_worker";
#[test]
fn process_worker() {
    let Some((base, slot)) = test_support::worker() else {
        // Exercise this helper in its standalone test invocation as well.
        fixtures(2, 1);
        let dir = TempDir::new().unwrap();
        created(
            trace_create(&Paths::new(dir.path()), false, false)
                .0
                .unwrap(),
        );
        return;
    };
    fixtures(
        if slot.contains("contender") || slot.contains("otherrepo") {
            5
        } else {
            2
        },
        if slot.contains("contender") || slot.contains("otherrepo") {
            3
        } else {
            1
        },
    );
    let p = worker_paths(&base, &slot);
    let (out, t, sigs) = trace_create(&p, false, false);
    let state = match out {
        Ok(Initialized::Created { .. }) => "committed".to_string(),
        Err(e) => e.to_string(),
        other => panic!("{other:?}"),
    };
    fs::write(
        base.join(format!("{slot}.result")),
        format!("{state} {sigs} {} {}", t.sends.len(), t.card_calls),
    )
    .unwrap();
}
fn launch(base: &Path, slot: &str, stage: &str) -> Process {
    Process::spawn(WORKER, base, slot, stage, "")
}
fn wait(base: &Path, slot: &str, stage: &str) {
    test_support::wait_until(|| base.join(format!("{slot}.{stage}")).is_file());
}
fn resume(base: &Path, slot: &str) {
    fs::write(base.join(format!("{slot}.continue")), []).unwrap();
}

#[test]
fn killed_processes_recover_at_publication_and_transaction_boundaries() {
    let stages = [
        "config-directory",
        "init-lock",
        "temp-created",
        "device-linked",
        "device-published",
        "root-temp",
        "root-linked",
        "root-published",
        "pin-published",
        "store-directory",
        "inside-store-create",
        "store-open",
        "record-linked",
        "record-published",
        "in-presenter",
        "card-returned",
        "record-synced",
        "trial-before-commit",
        "commit-before-reply",
        "settled",
    ];
    let mut random = [0u8; 4];
    getrandom::getrandom(&mut random).unwrap();
    for stage in stages
        .into_iter()
        .chain(random.map(|i| stages[usize::from(i) % stages.len()]))
    {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path();
        let p = Paths::new(base);
        let mut proc = launch(base, "p4b-killed", stage);
        wait(base, "p4b-killed", stage);
        assert!(!proc.kill().success());
        let frozen = fs::read(p.config.join("init.request")).ok();
        let key_before = fs::read(p.config.join("repo.pin")).ok();
        let mut retry = launch(base, "p4b-retry", "");
        retry.wait_success();
        let result = worker_result(base, "p4b-retry");
        let committed_before = matches!(stage, "commit-before-reply" | "settled");
        assert_eq!(
            result,
            if committed_before {
                "committed 0 0 0"
            } else if frozen.is_some() {
                "committed 0 1 1"
            } else {
                "committed 1 1 1"
            },
            "{stage}"
        );
        if let Some(frozen) = frozen {
            assert_eq!(p.record(), frozen, "{stage}");
            if !committed_before {
                let bytes = fs::read(base.join("p4b-retry.bytes")).unwrap();
                assert_eq!(
                    bytes,
                    frozen[frozen.len() - 32 - bytes.len()..frozen.len() - 32]
                );
            }
        }
        if let Some(pin) = key_before {
            assert_eq!(p.pin().0.as_slice(), pin);
        }
        let s = open(&p.store, &root(1));
        assert_eq!(s.ops().unwrap().len(), 1, "{stage}");
        let g = s.ops().unwrap()[0].0;
        assert_eq!(
            id(&super::recovery::record_entry(&p.record()).frames()[0]),
            g
        );
    }
}

#[test]
fn process_races_and_interleaved_raw_resend() {
    for contender in ["p4b-contender", "p4b-othercfg", "p4b-otherrepo"] {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path();
        let (stage, watch) = match contender {
            "p4b-otherrepo" => ("temp-created", ".device.key.lock"),
            "p4b-contender" => ("init-lock", ".init.lock"),
            _ => ("store-open", ""),
        };
        let mut a = launch(base, "p4b-first", stage);
        wait(base, "p4b-first", stage);
        let mut b = Process::spawn(WORKER, base, contender, "", watch);
        if !watch.is_empty() {
            wait(base, contender, "blocked");
        }
        if contender == "p4b-othercfg" {
            b.wait_success();
            assert_eq!(worker_result(base, contender), "StoreLocked 0 0 0");
        }
        resume(base, "p4b-first");
        a.wait_success();
        b.wait_success();
        let p = Paths::new(base);
        assert_eq!(worker_result(base, "p4b-first"), "committed 1 1 1");
        match contender {
            "p4b-contender" => assert_eq!(worker_result(base, contender), "committed 0 0 0"),
            "p4b-othercfg" => {
                let mut again = launch(base, "p4b-othercfg-later", "");
                again.wait_success();
                assert_eq!(
                    worker_result(base, "p4b-othercfg-later"),
                    "InitLedgerNotEmpty 0 0 0"
                );
            }
            _ => {
                assert_eq!(worker_result(base, contender), "committed 1 1 1");
                let d = DeviceKey::open(&p.dev).unwrap().public_key();
                for (name, seed) in [("store", 1), ("other-store", 3)] {
                    assert!(
                        open(&base.join(name), &root(seed))
                            .identity_author(d)
                            .unwrap()
                            .has_grant
                    );
                }
            }
        }
    }
    let tmp = TempDir::new().unwrap();
    let base = tmp.path();
    let p = Paths::new(base);
    let mut a = launch(base, "p4b-A", "record-published");
    wait(base, "p4b-A", "record-published");
    a.kill();
    let frozen = p.record();
    let mut b = launch(base, "p4b-othercfg-B", "");
    b.wait_success();
    let mut a = launch(base, "p4b-return", "");
    a.wait_success();
    assert_eq!(
        worker_result(base, "p4b-return"),
        "InitLedgerNotEmpty 0 0 1"
    );
    assert_eq!(p.record(), frozen);
    let mut s = open(&p.store, &root(1));
    let raw = super::recovery::record_entry(&frozen);
    assert!(matches!(
        s.settle(&raw, NOW),
        Err(SubmitError::InitLedgerNotEmpty)
    ));
    assert_eq!(
        s.status(raw.key(), raw.digest()).unwrap(),
        RequestStatus::Unknown
    );
    assert_eq!(s.ops().unwrap().len(), 1);
}

#[test]
fn moved_or_replaced_ledger_and_failed_parent_fsync() {
    fixtures(2, 1);
    for link in [false, true] {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path();
        let p = Paths::new(base);
        let (out, _, _) = trace_create(&p, false, true);
        assert!(out.is_err());
        let original = base.join("original");
        let other = base.join("other");
        fs::create_dir(&other).unwrap();
        db(&other, &root(1)).close().unwrap();
        let mut proc = launch(base, "p4b-move", "instance-checked");
        wait(base, "p4b-move", "instance-checked");
        fs::rename(&p.store, &original).unwrap();
        if link {
            symlink(&other, &p.store).unwrap();
        }
        resume(base, "p4b-move");
        proc.wait_success();
        assert_eq!(
            worker_result(base, "p4b-move"),
            if link {
                "InitInstanceMismatch 0 0 0"
            } else {
                "LedgerLost 0 0 0"
            }
        );
        assert!(open(&original, &root(1)).identity_empty().unwrap());
        assert!(open(&other, &root(1)).identity_empty().unwrap());
        if !link {
            assert!(!p.store.exists());
        }
    }
    // Rename the configuration's parent after mkdir, before the real fsync.
    let tmp = TempDir::new().unwrap();
    let base = tmp.path();
    let parent = base.join("parent");
    fs::create_dir(&parent).unwrap();
    let mut proc = launch(base, "p4b-sync", "config-directory");
    wait(base, "p4b-sync", "config-directory");
    fs::rename(&parent, base.join("moved-parent")).unwrap();
    resume(base, "p4b-sync");
    proc.wait_success();
    let error = worker_result(base, "p4b-sync");
    assert!(
        error.contains("No such file") && error.ends_with(" 0 0 0"),
        "{error}"
    );
    assert!(!base.join("store").exists());
}

#[test]
fn revocation_never_regrants_with_or_without_a_record() {
    for revoke in [false, true] {
        fixtures(2, 1);
        let tmp = TempDir::new().unwrap();
        let p = Paths::new(tmp.path());
        let (_, g, receipt) = created(p.create().unwrap());
        let mut s = open(&p.store, &root(1));
        if revoke {
            let payload = root(1);
            let entry = crate::entries::revoke_grant(
                &s,
                &RootSigner::new(&payload),
                key(2, 2),
                &Cut::Tip,
                IntentId::from_u64(2),
                Revocation {
                    grant: g,
                    reason: RevocationReason::Revoked,
                },
            )
            .unwrap();
            committed(s.settle(&entry, NOW).unwrap());
            s.close().unwrap();
            let (result, t, n) = trace_create(&p, false, false);
            assert_eq!(created(result.unwrap()).2, receipt);
            assert_eq!((t.card_calls, t.sends.len(), n), (0, 0, 0));
        } else {
            s.close().unwrap();
        }
        fs::remove_file(p.config.join("init.request")).unwrap();
        let (out, t, n) = trace_create(&p, false, false);
        assert!(matches!(out, Err(InitError::InitLedgerNotEmpty)));
        assert_eq!((n, t.sends.len()), (0, 0));
        assert!(!p.config.join("init.request").exists());
        let s = open(&p.store, &root(1));
        assert_eq!(
            s.identity_cut(&Cut::Tip, Grants::Key(who(2)))
                .unwrap()
                .grants
                .len(),
            1
        );
        assert_eq!(s.identity_author(who(2)).unwrap().has_grant, !revoke);
    }
}
/// The record's full check runs before any store is reached, in both modes.
/// Create stops on a record that fails it, so that failure outranks a lost
/// ledger; adopt never does, with the ledger healthy or lost (P6, "init and
/// the identity commands"; P4b step 6).
#[test]
fn failed_record_check_stops_create_and_never_adopt() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let mut p = Paths::new(tmp.path());
    created(p.create().unwrap());
    let record_path = p.config.join("init.request");
    let entry = super::recovery::record_entry(&p.record());
    let mut op = deve_ledger::decode_frame(&entry.frames()[0]).unwrap().0.op;
    let Payload::Grant(grant) = &mut op.payload else {
        unreachable!()
    };
    grant.lease_term = 123;
    let damaged = Entry::new(p.pin(), entry.key(), vec![frame(&op, 1)]).unwrap();
    let bytes = record_bytes(&p.store, &damaged, None);
    fs::write(&record_path, &bytes).unwrap();
    // With the ledger present the damaged record is the answer already.
    assert!(matches!(p.create(), Err(InitError::InitRecordCorrupt)));
    // It also outranks a wrong instance, and nothing is made there.
    let stay = p.store.clone();
    p.store = tmp.path().join("alternative");
    fs::create_dir(&p.store).unwrap();
    assert!(matches!(p.create(), Err(InitError::InitRecordCorrupt)));
    assert_eq!(fs::read_dir(&p.store).unwrap().count(), 0);
    p.store = stay;
    fs::rename(p.store.join("ledger.redb"), tmp.path().join("ledger-away")).unwrap();
    assert!(matches!(p.create(), Err(InitError::InitRecordCorrupt)));
    // Adopt reads the store by the pin alone: a lost ledger is the old
    // `LedgerLost`, and no ledger is made.
    assert!(matches!(
        p.run(Mode::Adopt(p.pin())),
        Err(InitError::LedgerLost)
    ));
    assert_eq!(p.record(), bytes);
    assert!(!p.store.join("ledger.redb").exists());
    // With the ledger back, adopt goes on although the record fails its full
    // check, and returns the device's author read as it always did.
    fs::rename(tmp.path().join("ledger-away"), p.store.join("ledger.redb")).unwrap();
    let Initialized::Adopted {
        author, old_record, ..
    } = p.run(Mode::Adopt(p.pin())).unwrap()
    else {
        panic!("adopt")
    };
    assert_eq!(old_record, OldRecord::Unreadable);
    assert!(author.has_grant);
    assert!(author.author.is_some());
    assert_eq!(p.record(), bytes);
    // A record that is not even structurally sound still stops both modes.
    let mut broken = bytes.clone();
    let last = broken.len() - 1;
    broken[last] ^= 1;
    fs::write(&record_path, &broken).unwrap();
    assert!(matches!(p.create(), Err(InitError::InitRecordCorrupt)));
    assert!(matches!(
        p.run(Mode::Adopt(p.pin())),
        Err(InitError::InitRecordCorrupt)
    ));
}

#[test]
fn record_requires_original_ledger_and_verified_device() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let mut p = Paths::new(tmp.path());
    let (a, g, r) = created(p.create().unwrap());
    let stay = p.store.clone();
    p.store = tmp.path().join("alternative");
    fs::create_dir(&p.store).unwrap();
    assert!(matches!(p.create(), Err(InitError::InitInstanceMismatch)));
    assert_eq!(fs::read_dir(&p.store).unwrap().count(), 0);
    p.store = stay;
    let saved = tmp.path().join("ledger-backup");
    fs::rename(p.store.join("ledger.redb"), &saved).unwrap();
    assert!(matches!(p.create(), Err(InitError::LedgerLost)));
    assert!(!p.store.join("ledger.redb").exists());
    fs::rename(&p.store, tmp.path().join("store-away")).unwrap();
    assert!(matches!(p.create(), Err(InitError::LedgerLost)));
    assert!(!p.store.exists());
    fs::rename(tmp.path().join("store-away"), &p.store).unwrap();
    fs::rename(saved, p.store.join("ledger.redb")).unwrap();
    fs::remove_file(p.dev.join("device.key")).unwrap();
    for missing in [true, false] {
        if !missing {
            fixtures(5, 1);
            DeviceKey::open_or_create(&p.dev).unwrap();
        }
        let (out, t, n) = trace_create(&p, false, false);
        let Err(InitError::InitDeviceChanged(info)) = out else {
            panic!("changed device {out:?}")
        };
        // Another key's host tells that the grant is in; no key starts none.
        assert_eq!(
            (info.actor, info.grant, info.admitted),
            (a, g, (!missing).then_some(true))
        );
        assert_eq!((n, t.sends.len()), (0, 0));
        assert_eq!(p.dev.join("device.key").exists(), !missing);
    }
    let out = p.run(Mode::Adopt(r.repo)).unwrap();
    assert!(matches!(
        out,
        Initialized::Adopted {
            author: AuthorRead {
                has_grant: false,
                ..
            },
            ..
        }
    ));
    fs::remove_file(p.config.join("repo.pin")).unwrap();
    fs::remove_file(p.config.join("repo.descriptor")).unwrap();
    fs::rename(&p.root, tmp.path().join("original.age")).unwrap();
    fixtures(2, 3);
    crate::root_file::seal(&p.root, &root(3).encode(), pass()).unwrap();
    assert!(matches!(p.create(), Err(InitError::RepoConfigCorrupt)));
    assert!(!p.config.join("repo.pin").exists());
}

pub(super) fn record_bytes(
    instance: &Path,
    entry: &Entry,
    request_repo: Option<RepoId>,
) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    use std::os::unix::ffi::OsStrExt;
    let mut b = Vec::new();
    b.extend(1u16.to_be_bytes());
    b.extend(entry.repo().0);
    let path = fs::canonicalize(instance).unwrap();
    let name = path.as_os_str().as_bytes();
    b.extend((name.len() as u32).to_be_bytes());
    b.extend(name);
    b.extend(entry.key().creating_key.0);
    b.extend(entry.key().request_id);
    let mut request = entry.encode();
    if let Some(repo) = request_repo {
        request[2..34].copy_from_slice(&repo.0);
    }
    b.extend(
        Sha256::new()
            .chain_update(deve_model::request::TAG_REQUEST_DIGEST)
            .chain_update(&request)
            .finalize(),
    );
    b.extend((request.len() as u32).to_be_bytes());
    b.extend(request);
    b.extend(Sha256::digest(&b));
    b
}

#[test]
fn rechecks_every_public_field_before_reporting_a_changed_device() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let p = Paths::new(tmp.path());
    created(p.create().unwrap());
    let original = p.record();
    let record_path = p.config.join("init.request");
    let original_entry = super::recovery::record_entry(&original);
    let base = deve_ledger::decode_frame(&original_entry.frames()[0])
        .unwrap()
        .0
        .op;
    fs::remove_file(p.dev.join("device.key")).unwrap();
    let author = |grant: &Grant, kind| {
        let of = |author: &&AuthorEntry| author.kind == kind;
        grant.authors.iter().find(of).unwrap().clone()
    };
    for fault in 0..21 {
        let mut op = base.clone();
        let mut k = original_entry.key();
        let mut request_repo = None;
        let Payload::Grant(grant) = &mut op.payload else {
            unreachable!()
        };
        match fault {
            0 => op.repo = root(3).repo_id(),
            1 => request_repo = Some(root(3).repo_id()),
            2 | 17 | 18 => grant.authors.push(AuthorEntry {
                actor: ActorId::from_u64(99),
                kind: match fault {
                    2 => ActorKind::Person,
                    17 => ActorKind::ExternalEditor,
                    _ => ActorKind::Agent,
                },
                label: "one too many".into(),
            }),
            19 => grant.authors = vec![author(grant, ActorKind::ExternalEditor)],
            20 => {
                let mut editor = author(grant, ActorKind::ExternalEditor);
                editor.actor = ActorId::ROOT;
                grant.authors = vec![author(grant, ActorKind::Person), editor];
            }
            3 => k.creating_key = who(5),
            4 => op.parents = [OpId::from_u64(7)].into(),
            5 => op.auth_deps = [OpId::from_u64(7)].into(),
            6 | 7 => {
                grant.authors = vec![author(grant, ActorKind::Person)];
                match fault {
                    6 => grant.authors[0].kind = ActorKind::Agent,
                    _ => grant.authors[0].actor = ActorId::ROOT,
                }
            }
            8 => grant.main = false,
            9 => grant.proposals = ProposalScope::None,
            10 => grant.caps = Caps(Caps::TEXT),
            11 => grant.lease_term = 123,
            12 => grant.enrolment = Some([1; 32]),
            13 => grant.label = "x".repeat(129),
            14 => op.signer = who(5),
            _ => {}
        }
        if let Payload::Grant(grant) = &mut op.payload {
            grant.authors.sort_by_key(|a| a.actor);
        }
        let mut f = frame(&op, if fault == 14 { 5 } else { 1 });
        if matches!(fault, 2 | 17..=19) {
            assert!(deve_ledger::decode_frame(&f).is_ok());
        }
        if fault == 15 {
            let idx = f.len() - 1;
            f[idx] ^= 1;
        }
        let fs = if fault == 16 {
            fixtures(5, 1);
            DeviceKey::open_or_create(&p.dev).unwrap();
            vec![f.clone(), f]
        } else {
            vec![f]
        };
        let entry = Entry::new(p.pin(), k, fs).unwrap();
        let corrupt = record_bytes(&p.store, &entry, request_repo);
        fs::write(&record_path, &corrupt).unwrap();
        let (out, t, n) = trace_create(&p, false, false);
        assert!(
            matches!(out, Err(InitError::InitRecordCorrupt)),
            "fault {fault}: {out:?}"
        );
        assert_eq!((n, t.sends.len(), t.card_calls), (0, 0, 0));
        assert_eq!(p.record(), corrupt);
        assert_eq!(p.dev.join("device.key").exists(), fault >= 16);
    }
    for fault in 0..5 {
        let mut bytes = original.clone();
        match fault {
            0 => bytes[0] = 9,
            1 => bytes[34..38].fill(255),
            2 => {
                bytes.pop();
            }
            3 => bytes.push(7),
            _ => bytes[90] ^= 1,
        }
        fs::write(&record_path, &bytes).unwrap();
        assert!(matches!(p.create(), Err(InitError::InitRecordCorrupt)));
        assert_eq!(p.record(), bytes);
    }
    // A checksum-valid prefix at the read limit must not hide a trailing
    // byte from adopt mode, which performs the structural check on its own.
    let path_bytes = u32::from_be_bytes(original[34..38].try_into().unwrap()) as usize;
    let limit = crate::init::RECORD_READ_LIMIT as usize;
    let padded_path = path_bytes + limit + 1 - original.len();
    let mut padded = original[..34].to_vec();
    padded.extend_from_slice(&(padded_path as u32).to_be_bytes());
    padded.resize(38 + padded_path, b'x');
    padded.extend_from_slice(&original[38 + path_bytes..original.len() - 32]);
    padded.extend_from_slice(&deve_model::request::record_checksum(&padded));
    assert_eq!(padded.len(), limit + 1);
    padded.push(0);
    fs::write(&record_path, padded).unwrap();
    assert!(matches!(
        p.run(Mode::Adopt(p.pin())),
        Err(InitError::InitRecordCorrupt)
    ));
    fs::write(&record_path, original).unwrap();
    for (name, corrupt) in [
        ("repo.pin", vec![0; 31]),
        ("repo.descriptor", vec![0; 48]),
        ("repo.descriptor", vec![1; 49]),
    ] {
        let path = p.config.join(name);
        let good = fs::read(&path).unwrap();
        fs::write(&path, &corrupt).unwrap();
        assert!(matches!(p.create(), Err(InitError::RepoConfigCorrupt)));
        assert_eq!(fs::read(&path).unwrap(), corrupt);
        fs::write(&path, good).unwrap();
    }
    let pin = p.config.join("repo.pin");
    let saved = p.config.join("saved");
    fs::rename(&pin, &saved).unwrap();
    symlink("missing-target", &pin).unwrap();
    assert!(p.create().is_err());
    assert!(fs::symlink_metadata(&pin).unwrap().is_symlink());
    fs::remove_file(&pin).unwrap();
    fs::rename(saved, &pin).unwrap();
}

#[test]
fn adopt_checks_the_independent_pin_and_never_creates_a_ledger_or_root() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let p = Paths::new(tmp.path());
    let (person, grant, _) = created(p.create().unwrap());
    // With its own record, which passes the full check, adopt reports it.
    let Initialized::Adopted { old_record, .. } = p.run(Mode::Adopt(p.pin())).unwrap() else {
        panic!("adopt")
    };
    assert_eq!(
        old_record,
        OldRecord::Verified {
            actor: person,
            grant,
            admitted: true
        }
    );
    let mut another = Paths::new(tmp.path());
    another.config = tmp.path().join("recovered-config");
    let before = signatures();
    let Initialized::Adopted {
        author, old_record, ..
    } = another.run(Mode::Adopt(p.pin())).unwrap()
    else {
        panic!("adopt")
    };
    assert_eq!(old_record, OldRecord::Absent);
    assert!(author.has_grant);
    assert!(author.author.is_some());
    assert_eq!(before, signatures());
    assert!(!another.config.join("init.request").exists());
    assert_eq!(p.pin(), another.pin());
    assert!(matches!(
        another.run(Mode::Adopt(root(3).repo_id())),
        Err(InitError::IdentityConflict)
    ));
    fs::rename(&p.root, tmp.path().join("offline.age")).unwrap();
    assert!(matches!(
        another.run(Mode::Adopt(p.pin())),
        Err(InitError::Root(
            crate::root_file::InitRootError::IdentityNeedsRestore
        ))
    ));
    assert!(!p.root.exists());
}

#[test]
fn terminal_refusal_keeps_the_frozen_request_and_replacement_keys_are_refused() {
    for conflict in [false, true] {
        fixtures(2, 1);
        let tmp = TempDir::new().unwrap();
        let p = Paths::new(tmp.path());
        assert!(matches!(
            trace_create(&p, false, true).0,
            Err(InitError::Card(_))
        ));
        let bytes = p.record();
        let e = super::recovery::record_entry(&bytes);
        let mut s = open(&p.store, &root(1));
        let mut digest = e.digest();
        if conflict {
            digest[0] ^= 1;
        }
        let rejected = s
            .settle_signed_entry(e.key(), s.repo(), digest, &[b"bad frame"], NOW)
            .unwrap();
        assert!(matches!(
            &rejected,
            Settlement::Receipt(r) if matches!(r.state, ReceiptState::Rejected { .. })
        ));
        s.close().unwrap();
        let (out, t, n) = trace_create(&p, false, false);
        let Err(InitError::Settlement(result)) = out else {
            panic!("{out:?}")
        };
        assert_eq!(
            *result,
            if conflict {
                Settlement::RequestConflict
            } else {
                rejected
            }
        );
        assert_eq!(
            (t.sends.len(), t.card_calls, n),
            (0, 0, 0),
            "conflict={conflict}"
        );
        assert_eq!(p.record(), bytes);
        if !conflict {
            let s = open(&p.store, &root(1));
            assert!(s.empty().unwrap());
            assert!(!s.identity_empty().unwrap());
            s.close().unwrap();
            let mut other = Paths::new(tmp.path());
            other.config = tmp.path().join("other-config");
            other.dev = tmp.path().join("other-device");
            fixtures(5, 1);
            let (_, grant, _) = created(other.create().unwrap());
            let s = open(&p.store, &root(1));
            assert_eq!(s.state(&grant).unwrap(), Some(State::Admitted));
            assert_eq!(p.record(), bytes);
        }
    }

    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let p = Paths::new(tmp.path());
    created(p.create().unwrap());
    for path in [
        &p.dev.join("device.key"),
        &p.root,
        &p.store.join("ledger.redb"),
    ] {
        let original = fs::read(path).unwrap();
        fs::write(path, []).unwrap();
        let (out, t, n) = trace_create(&p, false, false);
        assert!(out.is_err());
        assert_eq!((n, t.sends.len()), (0, 0));
        assert_eq!(fs::metadata(path).unwrap().len(), 0);
        fs::write(path, original).unwrap();
    }
}

#[test]
fn verified_init_record_with_waiting_status_reports_settlement() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let p = Paths::new(tmp.path());
    assert!(matches!(
        trace_create(&p, false, true).0,
        Err(InitError::Card(_))
    ));
    let record = p.record();
    let entry = super::recovery::record_entry(&record);
    let root = root(1);
    let mut store = open(&p.store, &root);
    let missing = OpId::from_u64(987);
    let parked = move_frame(root.repo_id(), 2, person(), missing, &[], 1);
    // Supply a different frame under the verified record's digest at the low
    // level to make the otherwise unreachable status without changing the record.
    assert_eq!(
        store
            .settle_signed_entry(entry.key(), entry.repo(), entry.digest(), &[&parked], NOW)
            .unwrap(),
        Settlement::Waiting {
            missing: vec![missing]
        }
    );
    store.close().unwrap();

    let (out, trace, signed) = trace_create(&p, false, false);
    assert!(matches!(
        out,
        Err(InitError::Settlement(answer))
            if matches!(*answer, Settlement::Waiting { ref missing } if missing.is_empty())
    ));
    assert_eq!((trace.sends.len(), trace.card_calls, signed), (0, 0, 0));
    assert_eq!(p.record(), record);
}

#[test]
fn kills_at_random_offsets_during_first_publication() {
    for i in 0..3 {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path();
        let mut process = launch(base, "p4b-random", "generating");
        wait(base, "p4b-random", "generating");
        let mut delay = [0];
        getrandom::getrandom(&mut delay).unwrap();
        resume(base, "p4b-random");
        std::thread::sleep(std::time::Duration::from_millis(
            1 + u64::from(delay[0]) % 35,
        ));
        assert!(!process.kill().success(), "random kill {i}");
        let mut retry = launch(base, "p4b-random-retry", "");
        retry.wait_success();
        assert_eq!(worker_result(base, "p4b-random-retry"), "committed 1 1 1");
        assert_eq!(open(&base.join("store"), &root(1)).ops().unwrap().len(), 1);
    }
}

/// Another configuration that adopted the repository of `p`.
fn adopts(p: &Paths, base: &Path) -> Paths {
    let mut other = Paths::new(base);
    other.config = base.join("adopted");
    let out = other.run(Mode::Adopt(p.pin()));
    assert!(matches!(out, Ok(Initialized::Adopted { .. })), "{out:?}");
    other
}

/// An adopted repository exists, so its configuration never begins one, whatever became of
/// the store: a second ledger under the same ID could never be told from the first.
#[test]
fn an_adopted_configuration_never_begins_a_ledger() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let base = tmp.path();
    let p = Paths::new(base);
    created(p.create().unwrap());
    let q = adopts(&p, base);
    assert_eq!(fs::read(q.config.join("repo.adopted")).unwrap(), p.pin().0);
    // Not one that made its own.
    assert!(!p.config.join("repo.adopted").exists());

    let refused = |expected: &str, what: &str| {
        let (out, trace, signed) = trace_create(&q, false, false);
        assert_eq!(out.unwrap_err().to_string(), expected, "{what}");
        assert_eq!(
            (trace.sends.len(), trace.card_calls, signed),
            (0, 0, 0),
            "{what}"
        );
        assert!(!q.config.join("init.request").exists(), "{what}");
    };
    refused("InitLedgerNotEmpty", "the ledger is there");
    let away = base.join("away");
    fs::rename(q.store.join("ledger.redb"), &away).unwrap();
    refused("LedgerLost", "the ledger is gone");
    assert!(!q.store.join("ledger.redb").exists());
    let stays = base.join("stays");
    fs::rename(&q.store, &stays).unwrap();
    refused("LedgerLost", "the store is gone");
    assert!(!q.store.exists());
    fs::create_dir(&q.store).unwrap();
    db(&q.store, &root(1)).close().unwrap();
    refused("LedgerLost", "an empty ledger is there");
    assert!(open(&q.store, &root(1)).identity_empty().unwrap());

    // A request of its own goes on as before, also after its repository was adopted there.
    fs::remove_dir_all(&q.store).unwrap();
    fs::rename(&stays, &q.store).unwrap();
    fs::rename(&away, q.store.join("ledger.redb")).unwrap();
    p.run(Mode::Adopt(p.pin())).unwrap();
    assert!(p.config.join("repo.adopted").exists());
    let (out, trace, signed) = trace_create(&p, false, false);
    created(out.unwrap());
    assert_eq!((trace.sends.len(), signed), (0, 0));
}

/// The marker is there before the pin, so an adoption that failed or was killed is one too.
/// Without it a pin looks like a creation that was stopped.
#[test]
fn an_adoption_that_was_stopped_begins_no_ledger_either() {
    if let Some((scratch, _)) = test_support::worker() {
        fixtures(2, 1);
        let mut q = Paths::new(&scratch);
        q.config = scratch.join("adopted");
        q.run(Mode::Adopt(root(1).repo_id())).unwrap();
        return;
    }
    for stage in ["adoption-published", "pin-published"] {
        fixtures(2, 1);
        let tmp = TempDir::new().unwrap();
        let base = tmp.path();
        let p = Paths::new(base);
        created(p.create().unwrap());
        let test =
            "identity_tests::initialization::an_adoption_that_was_stopped_begins_no_ledger_either";
        let mut child = Process::spawn(test, base, "adopts", stage, "");
        wait(base, "adopts", stage);
        assert!(!child.kill().success());
        let mut q = Paths::new(base);
        q.config = base.join("adopted");
        let pinned = q.config.join("repo.pin");
        assert_eq!(pinned.exists(), stage == "pin-published");
        fs::remove_dir_all(&q.store).unwrap();
        // It knows its repository, with a pin or without one: no other root is its own, and
        // none is made.
        let mut other = Paths::new(base);
        other.config = q.config.clone();
        other.root = base.join("another.age");
        let out = other.create();
        assert!(
            matches!(
                out,
                Err(InitError::Root(InitRootError::IdentityNeedsRestore))
            ),
            "{stage}: {out:?}"
        );
        assert!(!other.root.exists());
        crate::root_file::seal(&other.root, &root(3).encode(), pass()).unwrap();
        let out = other.create();
        assert!(
            matches!(
                out,
                Err(InitError::Root(InitRootError::Payload(
                    PayloadError::PinMismatch
                )))
            ),
            "{stage}: {out:?}"
        );
        let out = other.run(Mode::Adopt(root(3).repo_id()));
        assert!(
            matches!(out, Err(InitError::IdentityConflict)),
            "{stage}: {out:?}"
        );
        assert_eq!(pinned.exists(), stage == "pin-published");
        let out = q.create();
        assert!(
            matches!(out, Err(InitError::LedgerLost)),
            "{stage}: {out:?}"
        );
        assert!(!q.store.exists());
    }

    // It found no store, and then `init` makes none.
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let q = Paths::new(tmp.path());
    crate::root_file::seal(&q.root, &root(1).encode(), pass()).unwrap();
    for mode in [
        Mode::Adopt(root(1).repo_id()),
        Mode::Adopt(root(1).repo_id()),
    ] {
        let out = q.run(mode);
        assert!(matches!(out, Err(InitError::LedgerLost)), "{out:?}");
    }
    let out = q.create();
    assert!(matches!(out, Err(InitError::LedgerLost)), "{out:?}");
    assert!(!q.store.exists());
}

/// An adoption is killed after its marker has a name and before the fsync. Either mode makes
/// the marker last before it gives the pin a name: after a power loss a pin alone would look
/// like a creation that was stopped.
#[test]
fn a_marker_that_is_found_is_durable_before_the_pin() {
    for adopts_again in [false, true] {
        fixtures(2, 1);
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().to_owned();
        let p = Paths::new(&base);
        created(p.create().unwrap());
        let q = adopts(&p, &base);
        for name in ["repo.pin", "repo.descriptor"] {
            fs::remove_file(q.config.join(name)).unwrap();
        }
        test_support::forget_synced();
        let seen = std::rc::Rc::new(Cell::new(false));
        let (once, config) = (seen.clone(), q.config.clone());
        let check = move |stage: &str| {
            if stage == "linked" && config.join("repo.pin").exists() && !once.replace(true) {
                let marker = config.join("repo.adopted");
                assert!(test_support::is_durable(&config, &marker, false));
            }
        };
        let mode = Mode::Adopt(p.pin());
        test_support::observed(check, || match adopts_again {
            true => drop(q.run(mode).unwrap()),
            false => assert!(matches!(q.create(), Err(InitError::InitLedgerNotEmpty))),
        });
        assert!(seen.get());
    }
}

/// The marker names the repository of its configuration, and no other file does it for it.
#[test]
fn a_marker_that_is_none_stops_both_modes() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let p = Paths::new(tmp.path());
    created(p.create().unwrap());
    let q = adopts(&p, tmp.path());
    let marker = q.config.join("repo.adopted");
    for bytes in [&[][..], &[7; 31], &[7; 33], &root(3).repo_id().0] {
        fs::write(&marker, bytes).unwrap();
        for out in [q.create(), q.run(Mode::Adopt(p.pin()))] {
            assert!(
                matches!(out, Err(InitError::RepoConfigCorrupt)),
                "{bytes:?}: {out:?}"
            );
        }
    }
}

/// D107: the only root lies in a directory that a power loss leaves where it is, before the
/// pin says that there is one. That holds for a file that is found too: who made it may have
/// been killed before.
#[test]
fn the_directory_of_the_root_file_is_durable() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let base = tmp.path().to_owned();
    let mut p = Paths::new(&base);
    p.root = base.join("keys/root.age");
    fs::create_dir(base.join("keys")).unwrap();
    for round in 0..2 {
        test_support::forget_synced();
        let seen = std::rc::Rc::new(Cell::new(0));
        let (count, base, root) = (seen.clone(), base.clone(), p.root.clone());
        let check = move |stage: &str| {
            if stage == "root-published" {
                assert!(test_support::is_durable(&base, &root, round == 0));
                count.set(count.get() + 1);
            }
        };
        created(test_support::observed(check, || p.create()).unwrap());
        assert_eq!(seen.get(), 1);
        // As if the first run had been killed right after it made the root.
        for name in ["init.request", "repo.pin", "repo.descriptor"] {
            fs::remove_file(p.config.join(name)).unwrap();
        }
        fs::remove_dir_all(&p.store).unwrap();
    }
    // A restore makes it too.
    test_support::forget_synced();
    fs::create_dir(base.join("other")).unwrap();
    let restored = base.join("other/root.age");
    let options = UnlockOptions::STANDARD;
    let pin = root(1).repo_id();
    crate::root_file::restore(&p.root, &restored, pin, pass(), pass(), options).unwrap();
    assert!(test_support::is_durable(&base, &restored, true));
}
