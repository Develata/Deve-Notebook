//! Hosts with a fault on the engine thread, and what a client and the store
//! find afterwards.
use super::{
    Fixture,
    host::Host,
    reads::Peer,
    streams::{Follower, HeldText, Scene, splice_call},
};
use deve_ledger::store::{
    CrashCut, CrashEvent, RequestStatus, SettlementFault, StoreError, codec::RequestKey,
    with_commit_failure, with_crash_observer,
};
use deve_model::{NodeId, OpId, wire::*};
use redb::ReadableTable;

/// Flip one bit of every occurrence of a stored request digest, without
/// a redb transaction. Only undo this bit, never restore a whole snapshot
/// that could hide a spurious commit.
pub fn damage_receipt(f: &Fixture, digest: Digest) -> impl FnOnce() + use<> {
    use std::{fs, os::unix::fs::FileExt};
    let ledger = f.store.join("ledger.redb");
    let bytes = fs::read(&ledger).unwrap();
    let offsets: Vec<_> = bytes
        .windows(digest.len())
        .enumerate()
        .filter_map(|(i, b)| (b == digest).then_some(i as u64))
        .collect();
    assert!(!offsets.is_empty());
    let set = move |byte| {
        let file = fs::File::options().write(true).open(&ledger).unwrap();
        for offset in &offsets {
            file.write_all_at(&[byte], *offset).unwrap();
        }
        file.sync_all().unwrap();
    };
    set(digest[0] ^ 1);
    move || set(digest[0])
}

/// A store with one document that holds `base`, and what a subscriber had
/// installed of it before a fault.
pub struct Prepared {
    pub doc: NodeId,
    pub head: OpId,
    pub held: HeldText,
    pub cursor: Token,
    pub fingerprint: Digest,
}

pub async fn prepare(f: &Fixture) -> Prepared {
    let host = f.start();
    let mut scene = Scene::new(f, peer(&host).await).await;
    scene.prepend("base").await;
    let follower = Follower::open(peer(&host).await, scene.scope()).await;
    Prepared {
        doc: scene.doc,
        head: scene.head,
        held: follower.held,
        cursor: follower.cursor,
        fingerprint: follower.fingerprint,
    }
}

impl Prepared {
    pub fn scope(&self) -> Scope {
        Scope::Doc(self.doc)
    }

    /// The command that writes `text` in front of the prepared text.
    pub fn write(&self, f: &Fixture, text: &str) -> Call<'static> {
        splice_call(f, 200, self.doc, self.head, &[(0, 0, text)])
    }
}

pub async fn peer(host: &Host<'_>) -> Peer {
    host.client().await.0
}

pub fn request(call: &Call<'_>) -> (RequestId, Digest) {
    match call {
        Call::Command(c) => (c.request_id, c.digest),
        Call::EntrySubmit(c) => (c.request_id, c.digest),
        other => panic!("not a write: {other:?}"),
    }
}

/// A host whose engine thread runs inside `scope`.
pub fn faulted<'f>(
    f: &'f Fixture,
    scope: impl FnOnce(&mut dyn FnMut()) + Send + 'static,
) -> Host<'f> {
    f.start_with(|_, env| env.engine_scope = Some(Box::new(scope)))
}

/// The ways a commit call reports an error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommitError {
    /// Before the transaction is durable.
    Refused,
    /// After it: the sync that publishes it reports the error.
    Published,
    /// After it: the store is told of an error once the call has returned, and
    /// still closes its header as clean.
    Returned,
}

pub const COMMIT_ERRORS: [CommitError; 3] = [
    CommitError::Refused,
    CommitError::Published,
    CommitError::Returned,
];

/// A host whose next commit reports `error`.
pub fn commit_failing(f: &Fixture, error: CommitError) -> Host<'_> {
    match error {
        CommitError::Refused => faulted(f, |run| with_commit_failure(run)),
        CommitError::Published => settlement_fault(f, SettlementFault::PublishedCommit),
        CommitError::Returned => settlement_fault(f, SettlementFault::AfterCommit),
    }
}

fn settlement_fault(f: &Fixture, fault: SettlementFault) -> Host<'_> {
    f.start_with(|_, env| {
        env.tune_engine = Some(Box::new(move |engine| engine.fail_settlement_at(fault)));
    })
}

/// Where in a write's commit a test stops the engine thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cut {
    /// The request record is written, and the commit call not yet made.
    BeforeCommit,
    /// Inside the commit call, before what it publishes is synced.
    DuringCommit,
    /// The transaction is durable, and no answer exists yet.
    Published,
}

impl Cut {
    fn is(self, event: CrashEvent) -> bool {
        let CrashEvent::Barrier {
            site, phase, cut, ..
        } = event
        else {
            return false;
        };
        match self {
            // A read reaches barriers too, so one that only a write reaches.
            Self::BeforeCommit => (site, phase) == ("record", "after"),
            Self::DuringCommit => cut == CrashCut::DuringCommit,
            Self::Published => cut == CrashCut::Published,
        }
    }
}

/// Run the engine thread and call `reached` at every barrier of `cut`.
pub fn observe(cut: Cut, reached: impl Fn() + 'static, run: &mut dyn FnMut()) {
    let observer = move |event| {
        if cut.is(event) {
            reached();
        }
    };
    with_crash_observer(observer, false, run)
}

/// Obtain the first cause before stopping the still-live host.
pub fn stopped_by(host: Host<'_>) -> StoreError {
    host.failed_instance()
}

/// What the store keeps of the write, once no host holds it.
pub fn recorded(f: &Fixture, call: &Call<'_>) -> RequestStatus {
    let (request_id, digest) = request(call);
    let store = f.open();
    let key = RequestKey {
        creating_key: f.key(),
        request_id,
    };
    let status = store.request_status(key, digest).unwrap();
    store.close().unwrap();
    status
}

/// The number of ops in the store, once no host holds it.
pub fn op_count(f: &Fixture) -> usize {
    let store = f.open();
    let count = store.test_read().unwrap().ops().unwrap().len();
    store.close().unwrap();
    count
}

/// The fatal answer of a settling call: its outcome is not said.
pub fn unknown() -> FatalDetail {
    FatalDetail {
        outcome: Some(FatalOutcome::Unknown),
    }
}

/// Flip one bit of `op` in the delivery row that admits it.
pub fn damage_delivery(f: &Fixture, op: OpId) {
    // This edit models what a writer could commit through redb alone.
    std::fs::remove_file(f.store.join("ledger.sums")).unwrap();
    let db = redb::Database::open(f.store.join("ledger.redb")).unwrap();
    let delivery = redb::TableDefinition::<&[u8], &[u8]>::new("delivery");
    let txn = db.begin_write().unwrap();
    {
        let mut rows = txn.open_table(delivery).unwrap();
        let (key, mut value, at) = rows
            .iter()
            .unwrap()
            .find_map(|row| {
                let (key, value) = row.unwrap();
                let value = value.value().to_vec();
                let at = value.windows(32).position(|w| w == op.0)?;
                Some((key.value().to_vec(), value, at))
            })
            .expect("the row of the commit");
        value[at] ^= 1;
        rows.insert(key.as_slice(), value.as_slice()).unwrap();
    }
    txn.commit().unwrap();
}
