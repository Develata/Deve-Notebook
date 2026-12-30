//! Store transaction and retention tests.

use super::disk::{Tab, WriteRows};
use super::*;
use crate::{State, encode, encode_frame, public_key, repo_id, sign_op};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, Op, Payload,
    ProposalScope, Target,
};
use redb::{BackendError, Builder, StorageBackend, backends::FileBackend};
use std::fs::{self, OpenOptions};
use std::ops::Bound;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

#[derive(Debug)]
struct FailSync {
    file: FileBackend,
    fail: Arc<AtomicBool>,
}

impl StorageBackend for FailSync {
    fn len(&self) -> std::result::Result<u64, BackendError> {
        self.file.len()
    }
    fn read(&self, offset: u64, out: &mut [u8]) -> std::result::Result<(), BackendError> {
        self.file.read(offset, out)
    }
    fn set_len(&self, len: u64) -> std::result::Result<(), BackendError> {
        self.file.set_len(len)
    }
    fn write(&self, offset: u64, src: &[u8]) -> std::result::Result<(), BackendError> {
        self.file.write(offset, src)
    }
    fn sync_data(&self) -> std::result::Result<(), BackendError> {
        if self.fail.load(Ordering::Relaxed) {
            return Err(io::Error::other("injected commit sync error").into());
        }
        self.file.sync_data()
    }
    fn try_lock_range(
        &self,
        start: Bound<u64>,
        end: Bound<u64>,
    ) -> std::result::Result<bool, BackendError> {
        self.file.try_lock_range(start, end)
    }
    fn unlock_range(
        &self,
        start: Bound<u64>,
        end: Bound<u64>,
    ) -> std::result::Result<(), BackendError> {
        self.file.unlock_range(start, end)
    }
    fn close(&self) -> std::result::Result<(), BackendError> {
        self.file.close()
    }
}

pub(super) struct Directory(pub(super) PathBuf);

impl Directory {
    pub(super) fn new() -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "deve-ledger-store-unit-{}-{}",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed),
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("create test directory: {e}"),
            }
        }
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn delivery_commit_error_latches_the_store() {
    let directory = Directory::new();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(directory.0.join("ledger.redb"))
        .unwrap();
    let fail = Arc::new(AtomicBool::new(false));
    let db = Builder::new()
        .set_cache_size(2 * 1024 * 1024)
        .create_with_backend(FailSync {
            file: FileBackend::new(file),
            fail: fail.clone(),
        })
        .unwrap();
    let options = Options::default();
    let txn = immediate(&db).unwrap();
    {
        let mut tables = WriteRows::write(&txn).unwrap();
        commits::reset(&mut tables, None, options.entropy).unwrap();
        reach::reset(&mut tables).unwrap();
        tables
            .put(Tab::Meta, b"limits", &options.limits.encode())
            .unwrap();
    }
    txn.commit().unwrap();
    let secret = [1; 32];
    let root_key = public_key(&secret);
    let repo = repo_id(&root_key, &[0; 16]);
    let mut store = Store {
        db: super::reader::DatabaseOwner::new(db),
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        io: Default::default(),
        repo,
        root_key,
        versions: lifecycle::Versions::new(options).unwrap(),
        limits: options.limits,
        budget: options.delivery,
        cache_bytes: options.cache_bytes,
        retained_delivery_bytes: 0,
        pool: Default::default(),
        rights: None,
        entropy: options.entropy,
        tree: MoveTree::default(),
        held: BTreeSet::new(),
        stopped: Default::default(),
        hot: super::hot::Hot::new(options.replica_budget),
        command_reads: Default::default(),
        anchor_timer: None,
        #[cfg(feature = "testkit")]
        settlement_fault: Default::default(),
        #[cfg(feature = "testkit")]
        observations: Default::default(),
        #[cfg(feature = "testkit")]
        rebuild_fault: None,
    };
    let body = grant_body(repo, root_key, 1);
    let frame = encode_frame(&body, &sign_op(&secret, &body));
    fail.store(true, Ordering::Relaxed);
    assert!(matches!(
        store.deliver(&frame, &|| None),
        Err(StoreError::Commit(_))
    ));
    assert_eq!(store.retained_delivery_bytes, 0);
    assert!(matches!(
        store.deliver(&frame, &|| None),
        Err(StoreError::StoreStopped)
    ));
    assert!(matches!(
        store.state(&crate::op_id(&body)),
        Err(StoreError::StoreStopped)
    ));
}

#[test]
fn cache_budget_is_local_to_an_open() {
    let directory = Directory::new();
    let root_key = public_key(&[1; 32]);
    let descriptor = Descriptor {
        root_key,
        nonce: [0; 16],
    };
    let repo = repo_id(&root_key, &descriptor.nonce);
    let mut options = Options::default();
    assert_eq!(options.cache_bytes, 64 << 20);
    let body = grant_body(repo, root_key, 1);
    let frame = encode_frame(&body, &sign_op(&[1; 32], &body));
    for cache_bytes in [16 << 20, 64 << 20, 512 << 20] {
        options.cache_bytes = cache_bytes;
        let mut store = Store::create(&directory.0, &descriptor, repo, options, &|| None).unwrap();
        if cache_bytes == 16 << 20 {
            store.deliver(&frame, &|| None).unwrap();
        }
        assert_eq!(
            store.state(&crate::op_id(&body)).unwrap(),
            Some(State::Admitted)
        );
        store.close().unwrap();
    }
}

fn grant_body(repo: RepoId, root_key: SignerKey, intent: u64) -> Vec<u8> {
    encode(&Op {
        rules: 1,
        repo,
        target: Target::Repository,
        branch: BranchId::MAIN,
        signer: root_key,
        author: ActorId::ROOT,
        grant: None,
        intent: IntentId::from_u64(intent),
        parents: Frontier::root(),
        auth_deps: Frontier::root(),
        payload: Payload::Grant(Grant {
            grantee: public_key(&[2; 32]),
            authors: vec![AuthorEntry {
                actor: ActorId([3; 32]),
                kind: ActorKind::Person,
                label: "P".into(),
            }],
            main: true,
            proposals: ProposalScope::None,
            caps: Caps(Caps::TEXT),
            lease_term: 0,
            enrolment: None,
            label: "g".into(),
        }),
    })
}

#[test]
fn retained_delivery_bytes_match_a_scan_after_writes_and_reopen() {
    fn check(store: &Store, commits: &[u64]) {
        let rows = store.table_rows("delivery").unwrap();
        assert_eq!(rows.len(), commits.len());
        for ((key, _), number) in rows.iter().zip(commits) {
            assert_eq!(key, &number.to_be_bytes());
        }
        let scanned: u64 = rows.iter().map(|(_, value)| value.len() as u64).sum();
        assert_eq!(store.retained_delivery_bytes, scanned);
    }

    let directory = Directory::new();
    let secret = [1; 32];
    let root_key = public_key(&secret);
    let descriptor = Descriptor {
        root_key,
        nonce: [0; 16],
    };
    let repo = repo_id(&descriptor.root_key, &descriptor.nonce);
    let options = Options {
        delivery: DeliveryBudget {
            total_bytes: 170,
            max_age_ms: Some(50),
            ..DeliveryBudget::default()
        },
        ..Options::default()
    };
    let deliver = |store: &mut Store, intent, time| {
        let body = grant_body(repo, root_key, intent);
        let wire = encode_frame(&body, &sign_op(&secret, &body));
        assert_eq!(
            store.deliver(&wire, &|| Some(time)).unwrap(),
            Response::New(State::Admitted)
        );
    };
    let mut store = Store::create(&directory.0, &descriptor, repo, options, &|| None).unwrap();
    deliver(&mut store, 1, 10);
    deliver(&mut store, 2, 20);
    check(&store, &[1, 2]);
    deliver(&mut store, 3, 30);
    check(&store, &[2, 3]);
    store.close().unwrap();

    let mut store = Store::open(&directory.0, repo, options, &|| None).unwrap();
    check(&store, &[2, 3]);
    deliver(&mut store, 4, 90);
    check(&store, &[4]);
    store.close().unwrap();

    let tiny = Options {
        delivery: DeliveryBudget {
            row_bytes: 42,
            ..options.delivery
        },
        ..options
    };
    let mut store = Store::open(&directory.0, repo, tiny, &|| None).unwrap();
    deliver(&mut store, 5, 91);
    check(&store, &[5]);
    store.rebuild_derived().unwrap();
    check(&store, &[]);
}

#[cfg(feature = "testkit")]
#[path = "../../tests/common/allocations.rs"]
pub(super) mod allocations;
#[cfg(feature = "testkit")]
pub(super) mod observation;
mod proposal_heads;

#[test]
fn errors_redb_finds_are_classed_as_its_own() {
    use redb::{CommitError, StorageError};
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let failed = || io::Error::other("the disk");
    let found = || StorageError::Corrupted("page".into());
    let corrupt = [
        StoreError::StoreCorrupt("row"),
        found().into(),
        StoreError::Commit(CommitError::Storage(found())),
        redb::Error::TableIsMultimap("aliases".into()).into(),
    ];
    for error in corrupt {
        assert_eq!(error.class(), ErrorClass::Corrupt, "{error:?}");
    }
    let other = [
        StoreError::Io(invalid()),
        StorageError::Io(failed()).into(),
        // Only an open reads this kind as a file that is no database.
        StorageError::Io(invalid()).into(),
        StoreError::Commit(CommitError::Storage(StorageError::Io(invalid()))),
        StoreError::Descriptor(crate::LedgerError::NoDecoder(2)),
        StorageError::PreviousIo.into(),
        StoreError::Commit(CommitError::Storage(StorageError::Io(failed()))),
        StoreError::Commit(CommitError::TransactionPoisoned),
        StoreError::StoreStopped,
    ];
    for error in other {
        assert_eq!(error.class(), ErrorClass::Other, "{error:?}");
    }
    let overflow = StoreError::CounterOverflow.class();
    assert_eq!(overflow, ErrorClass::CounterOverflow);
}

#[cfg(feature = "testkit")]
#[test]
fn late_disk_failure_does_not_advance_delivery() {
    use super::guard::Failure;
    use deve_model::{NodeId, NodeKind, NodeRef, TreeMove};

    for fault in [
        Failure::from(io::Error::other("snapshot I/O")),
        Failure::Corrupt("snapshot corruption"),
        Failure::Changed("snapshot mismatch"),
        Failure::Unread(Arc::new(io::Error::from_raw_os_error(5))),
        Failure::from(io::Error::from_raw_os_error(5)),
    ] {
        let dir = Directory::new();
        let root_key = public_key(&[1; 32]);
        let descriptor = Descriptor {
            root_key,
            nonce: [0; 16],
        };
        let repo = repo_id(&root_key, &descriptor.nonce);
        let clock = || Some(42);
        let mut store =
            Store::create(&dir.0, &descriptor, repo, Options::default(), &clock).unwrap();
        let mut grant = crate::decode_body(&grant_body(repo, root_key, 1))
            .unwrap()
            .op;
        let Payload::Grant(g) = &mut grant.payload else {
            unreachable!()
        };
        g.caps = Caps(Caps::TREE);
        let deliver = |store: &mut Store, op: &Op, seed| {
            let body = encode(op);
            let frame = encode_frame(&body, &sign_op(&[seed; 32], &body));
            assert_eq!(
                store.deliver(&frame, &clock).unwrap(),
                Response::New(State::Admitted)
            );
            crate::op_id(&body)
        };
        let id = deliver(&mut store, &grant, 1);
        let reader = store.reader();
        let groups = [
            (Target::Tree, BranchId::MAIN),
            (Target::Repository, BranchId::MAIN),
            (Target::Tree, BranchId([7; 16])),
            (Target::Tree, BranchId::MAIN),
        ];
        let mut heads = reader.delivery_tip_heads(&groups).unwrap();
        let at = heads.position();
        let before = heads.heads().to_vec();
        let create = Op {
            rules: 1,
            repo,
            target: Target::Tree,
            branch: BranchId::MAIN,
            signer: public_key(&[2; 32]),
            author: ActorId([3; 32]),
            grant: Some(id),
            intent: IntentId::from_u64(2),
            parents: Frontier::root(),
            auth_deps: [id].into(),
            payload: Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: "new".into(),
            }),
        };
        let added = deliver(&mut store, &create, 2);
        // A successful control warms precisely the pages for this step.
        let mut control = reader.delivery_heads(at, &groups).unwrap().unwrap();
        let step = reader
            .advance_delivery(&mut control)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(step.admissions, [added]);
        assert_eq!(
            step.before,
            [
                (0, Frontier::root()),
                (2, Frontier::root()),
                (3, Frontier::root())
            ]
        );
        assert_eq!(step.position.number, at.number + 1);
        assert_eq!(control.position(), step.position);
        let new = Frontier::from([added]);
        assert_eq!(
            control.heads(),
            &[new.clone(), Frontier::root(), new.clone(), new]
        );

        // Model a concurrent failure recorded after admission. A cached read
        // can succeed all the way to Stop::read_result.
        let discarded = &store.stopped.discarded_read;
        assert!(!discarded.load(Ordering::Relaxed));
        let shared = store.stopped.clone();
        let injected = fault.clone();
        let (result, decoded) = with_point_observer(
            move |p, _| {
                if p == Point::ReaderSnapshot {
                    shared.disk.set(injected.clone()).unwrap();
                }
            },
            || HookCounts::with_op_ids(|| reader.advance_delivery(&mut heads)),
        );
        assert!(
            discarded.load(Ordering::Relaxed),
            "the snapshot must succeed before the final disk check fails"
        );
        // An empty step or invalid cut would also be an outer read success.
        assert_eq!(decoded, [added], "the step must read its tree admission");
        let kept = matches!(fault, Failure::Changed(_) | Failure::Unread(_));
        match (fault, result) {
            (
                Failure::Corrupt(msg) | Failure::Changed(msg),
                Err(StoreError::StoreCorrupt(actual)),
            ) => {
                assert_eq!(actual, msg)
            }
            (Failure::Unread(err) | Failure::File(err), Err(StoreError::Io(actual))) => {
                assert_eq!(actual.kind(), err.kind());
                assert_eq!(actual.raw_os_error(), err.raw_os_error());
                assert_eq!(actual.to_string(), err.to_string());
            }
            pair => panic!("unexpected result {pair:?}"),
        }
        assert!(matches!(
            reader.initialized(),
            Err(StoreError::StoreStopped)
        ));
        assert_eq!((heads.position(), heads.heads()), (at, before.as_slice()));
        // D138. The table is left only after a fault that changed no checksum.
        drop(reader);
        assert!(store.close().is_err());
        assert_eq!(dir.0.join("ledger.sums").exists(), kept);
    }
}
